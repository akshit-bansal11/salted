//! Where the vault lives and how it is read and written.
//!
//! Two app windows are separate processes sharing one file. Every change is
//! "take the lock, re-read, change, write, release", so neither overwrites
//! the other's change. Writes go to a temporary file that is synced and then
//! renamed over the vault, so a crash leaves either the old vault or the new
//! one, never half of either.

use std::{
    env,
    ffi::OsString,
    fs::{self, File, OpenOptions},
    io::{self, Read, Write},
    path::{Path, PathBuf},
    time::{Duration, SystemTime},
};

use zeroize::Zeroizing;

use crate::{
    Error, Result, crypto,
    error::corrupt,
    format::{MAX_FILE_BYTES, VaultFile},
    lockout,
    notes::MAX_TEXT_BYTES,
};

/// Every file the app writes is named after the vault, so none collides with
/// the `lockout.json` that the 1.x app kept in the same folder.
const VAULT: &str = "vault.salted";
const BACKUP: &str = "vault.salted.bak";
const LOCK: &str = "vault.salted.lock";
/// Flag: the `.bak` opens with a retired recovery key and must go at the next write.
const FORGET_BACKUP: &str = "vault.salted.bak-pending-delete";
/// Flag: a recovery key issued by the format upgrade was never confirmed.
const UNCONFIRMED: &str = "vault.salted.recovery-unconfirmed";
/// Capitalised where folders are shown to people, lower case on Linux.
const DIR: &str = if cfg!(any(windows, target_os = "macos")) {
    "Salted"
} else {
    "salted"
};
const DIR_VAR: &str = "SALTED_DIR";
/// The folder and vault names from before the rename, read once to migrate.
const OLD_DIR: &str = "saltcellar";
const OLD_VAULT: &str = "vault.saltcellar";
const OLD_BACKUP: &str = "vault.saltcellar.bak";
/// Written once the old vault has been copied in, so a vault the user deletes later is
/// never copied in again from the old folder.
const MIGRATED: &str = "migrated-from-saltcellar";

/// `SALTED_DIR`, else `%LOCALAPPDATA%` on Windows (never Roaming, so
/// Windows never syncs the vault), `~/Library/Application Support` on macOS,
/// and the XDG data folder on Linux. `var` reads one environment variable, so
/// tests need not touch the real ones.
fn locate(var: impl Fn(&'static str) -> Option<OsString>) -> Option<PathBuf> {
    match var(DIR_VAR) {
        Some(dir) => Some(PathBuf::from(dir)),
        None => base(var).map(|base| base.join(DIR)),
    }
}

/// `locate`, refusing an empty or relative folder: an empty `HOME` or
/// `SALTED_DIR` would otherwise put the vault wherever the app was started.
fn data_dir(var: impl Fn(&'static str) -> Option<OsString>) -> Result<PathBuf> {
    match locate(var) {
        Some(dir) if dir.is_absolute() => Ok(dir),
        Some(_) => Err(Error::Unsupported(
            "The data folder must be a full path. Set SALTED_DIR (or HOME) to a full path.",
        )),
        None => Err(Error::Unsupported(
            "Cannot find a data folder. Set SALTED_DIR to choose one.",
        )),
    }
}

/// The pre-rename data folder beside the default one. `None` when
/// `SALTED_DIR` chose the folder: there is nothing to migrate from then.
fn locate_old(var: impl Fn(&'static str) -> Option<OsString>) -> Option<PathBuf> {
    match var(DIR_VAR) {
        Some(_) => None,
        None => base(var).map(|base| base.join(OLD_DIR)),
    }
}

fn base(var: impl Fn(&'static str) -> Option<OsString>) -> Option<PathBuf> {
    let home = || var("HOME").map(PathBuf::from);
    if cfg!(windows) {
        var("LOCALAPPDATA").map(PathBuf::from)
    } else if cfg!(target_os = "macos") {
        home().map(|home| home.join("Library/Application Support"))
    } else {
        // The XDG spec says a relative XDG_DATA_HOME is invalid and ignored.
        var("XDG_DATA_HOME")
            .map(PathBuf::from)
            .filter(|dir| dir.is_absolute())
            .or_else(|| home().map(|home| home.join(".local/share")))
    }
}

/// Whether the previous version may survive in `vault.salted.bak`.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum History {
    Keep,
    /// After a deletion or a key change the backup is overwritten too, so a
    /// deleted value, or a copy an old password opens, does not live on in it.
    Forget,
}

#[derive(Clone, Debug)]
pub struct Store {
    dir: PathBuf,
    /// The pre-rename vault this store was copied from when it opened.
    migrated_from: Option<PathBuf>,
}

impl Store {
    /// Opens the default folder, first copying a vault from the pre-rename
    /// folder when this one has none. A failed copy is an error, so the app
    /// never offers to create a new vault over one it could not move.
    pub fn open_default() -> Result<Self> {
        let mut store = Self::at(data_dir(env::var_os)?);
        if let Some(old_dir) = locate_old(env::var_os) {
            store.migrate_from(&old_dir)?;
        }
        Ok(store)
    }

    pub fn at(dir: impl Into<PathBuf>) -> Self {
        Self {
            dir: dir.into(),
            migrated_from: None,
        }
    }

    pub fn dir(&self) -> &Path {
        &self.dir
    }

    /// The old vault copied in when this store opened, if one was. It is
    /// left in place for the person to delete.
    pub fn migrated_from(&self) -> Option<&Path> {
        self.migrated_from.as_deref()
    }

    /// One-time move from the Saltcellar folder: when this folder has no
    /// vault and `old_dir` has `vault.saltcellar`, copies it (and its `.bak`)
    /// in as `vault.salted`. Each copy goes to a temporary file, is synced and
    /// renamed, and the vault lands last, so a crash leaves no half vault.
    /// The old files are only read, never changed or deleted.
    pub fn migrate_from(&mut self, old_dir: &Path) -> Result<()> {
        let old_vault = old_dir.join(OLD_VAULT);
        if !old_vault.is_file() || self.dir.join(MIGRATED).is_file() {
            return Ok(());
        }
        if self.exists() {
            // Copied in by a build without the marker, or the user already has a vault: record
            // it so deleting that vault later never brings the old one back.
            self.mark_migrated();
            return Ok(());
        }
        let copied = self.locked(|store| {
            // Another window may have migrated while this one waited.
            if store.exists() {
                return Ok(false);
            }
            // A `.bak` with no vault beside it may be the only copy of newer
            // secrets than the old vault: kept aside, never copied over.
            store.keep_orphan_backup()?;
            let old_backup = old_dir.join(OLD_BACKUP);
            if old_backup.is_file() {
                copy_atomically(&old_backup, &store.dir.join(BACKUP), &|_| true)?;
            }
            copy_atomically(&old_vault, &store.vault_path(), &|_| true)?;
            Ok(true)
        })?;
        if copied {
            self.mark_migrated();
            self.migrated_from = Some(old_vault);
        }
        Ok(())
    }

    /// Best effort: if the marker cannot be written, the next start writes it, because the
    /// vault then exists.
    fn mark_migrated(&self) {
        let _ = create_private(&self.dir.join(MIGRATED));
    }

    pub fn vault_path(&self) -> PathBuf {
        self.dir.join(VAULT)
    }

    pub fn exists(&self) -> bool {
        self.vault_path().is_file()
    }

    /// Cheap change detection for the app: one metadata call, no read.
    pub fn modified(&self) -> Option<SystemTime> {
        fs::metadata(self.vault_path())
            .and_then(|meta| meta.modified())
            .ok()
    }

    pub fn lockout_remaining(&self) -> Option<Duration> {
        lockout::remaining(&self.dir)
    }

    /// Runs `work` holding an exclusive lock on `vault.salted.lock`. The
    /// lock is a separate file because the vault itself is replaced by rename.
    pub(crate) fn locked<T>(&self, work: impl FnOnce(&Self) -> Result<T>) -> Result<T> {
        if !self.dir.exists() {
            // A folder this app made is its owner's alone (0700 on Unix, set at
            // creation so there is no moment it is open); one the user chose
            // keeps its rights.
            let mut builder = fs::DirBuilder::new();
            builder.recursive(true);
            #[cfg(unix)]
            {
                use std::os::unix::fs::DirBuilderExt;
                builder.mode(0o700);
            }
            builder.create(&self.dir)?;
        }
        let lock = private_options()
            .create(true)
            .truncate(false)
            .open(self.dir.join(LOCK))?;
        lock.lock()?;
        // Every write holds this lock, so a temporary vault file seen now was
        // left by a crash before its rename.
        self.sweep_temp_files();
        // Dropping the handle releases the lock, on every exit path.
        work(self)
    }

    /// Deletes `vault.salted.<16 hex>.tmp` files a crash left behind. Best
    /// effort, and nothing else in the folder is touched.
    fn sweep_temp_files(&self) {
        let Ok(entries) = fs::read_dir(&self.dir) else {
            return;
        };
        for entry in entries.flatten() {
            if entry.file_name().to_str().is_some_and(is_vault_temp) {
                let _ = fs::remove_file(entry.path());
            }
        }
    }

    /// When the vault is gone but its `.bak` is not, the `.bak` may be the
    /// only copy left: it is renamed to `vault.salted.bak.orphan-<unix secs>`,
    /// never deleted, before a new vault is written and saved over it.
    /// Returns the new path. Call holding the lock.
    pub(crate) fn keep_orphan_backup(&self) -> Result<Option<PathBuf>> {
        let backup = self.dir.join(BACKUP);
        if self.exists() || !backup.exists() {
            return Ok(None);
        }
        let stem = format!("{BACKUP}.orphan-{}", lockout::now());
        let mut kept = self.dir.join(&stem);
        let mut n = 1;
        // A rename can replace a file: never onto an earlier orphan.
        while kept.exists() {
            kept = self.dir.join(format!("{stem}-{n}"));
            n += 1;
        }
        fs::rename(&backup, &kept)?;
        let _ = sync_dir(&kept);
        Ok(Some(kept))
    }

    /// Drops the flag files, which describe a vault that is no longer here.
    /// For `create` and `restore`.
    pub(crate) fn clear_flags(&self) -> Result<()> {
        remove_if_present(&self.dir.join(FORGET_BACKUP))?;
        remove_if_present(&self.dir.join(UNCONFIRMED))?;
        Ok(())
    }

    pub(crate) fn read(&self) -> Result<VaultFile> {
        match read_vault_file(&self.vault_path()) {
            Ok(bytes) => VaultFile::parse(&bytes),
            Err(Error::Io(err)) if err.kind() == std::io::ErrorKind::NotFound => {
                Err(Error::NoVault)
            }
            Err(err) => Err(err),
        }
    }

    /// Writes the vault, exactly as it is on disk, to `dest`: as encrypted as
    /// the vault itself. It goes through a synced temporary file beside
    /// `dest` that must read back as a vault file before it is renamed over
    /// `dest`, so a failed export never leaves `dest` half written.
    /// A `dest` inside the data folder is refused: it could replace the
    /// vault, its `.bak` or a lock file, and it would be lost with them.
    pub(crate) fn copy_to(&self, dest: &Path) -> Result<()> {
        if self.holds(dest) {
            return Err(Error::Unsupported(
                "Save the backup outside Salted's data folder: a backup there could replace the vault, and would be lost with it.",
            ));
        }
        copy_atomically(&self.vault_path(), dest, &|bytes| {
            VaultFile::parse(bytes).is_ok()
        })
    }

    /// Writes `bytes`, a note in the clear, to `dest` the way `copy_to`
    /// writes a backup: through a private synced temporary file beside it,
    /// renamed over it once it reads back the same. Refused inside the data
    /// folder, like a backup.
    pub(crate) fn write_outside(&self, dest: &Path, bytes: &[u8]) -> Result<()> {
        if self.holds(dest) {
            return Err(Error::Unsupported(
                "Save the note outside Salted's data folder: a file there could replace the vault, and would be lost with it.",
            ));
        }
        // Named afresh, not after `dest`: `CON.txt.<hex>.tmp` would be a
        // Windows device name, `salted-<hex>.tmp` never is.
        let hex = crate::release::to_hex(&crypto::random::<8>());
        let temp = dest.with_file_name(format!("salted-{hex}.tmp"));
        let written = write_and_rename(&temp, dest, bytes, &|_| true);
        if written.is_err() {
            let _ = fs::remove_file(&temp);
        }
        written
    }

    /// Whether `path` is, or would be created, inside the data folder. The
    /// app refuses to import from there, as backups and exports refuse to
    /// write there.
    pub fn holds(&self, path: &Path) -> bool {
        let Ok(dir) = fs::canonicalize(&self.dir) else {
            return false;
        };
        let folder = match path.parent() {
            Some(parent) if !parent.as_os_str().is_empty() => parent,
            _ => Path::new("."),
        };
        let inside = |p: &Path| fs::canonicalize(p).is_ok_and(|real| real.starts_with(&dir));
        inside(folder) || inside(path)
    }

    /// Overwrites `vault.salted.bak` with the vault as it is now, so the
    /// previous version no longer survives beside it.
    fn forget_backup(&self) -> Result<()> {
        let staged = stage_copy(&self.vault_path())?;
        rename_or_remove(&staged, &self.dir.join(BACKUP))?;
        let _ = sync_dir(&staged);
        Ok(())
    }

    /// Asks that the `.bak` be dropped at the next successful write. The
    /// flag is an empty file, synced so it reaches the disk before the
    /// write it guards.
    fn flag_forget_backup(&self) -> Result<()> {
        let flag = self.dir.join(FORGET_BACKUP);
        let synced = create_private(&flag)?.sync_all();
        if let Err(err) = synced {
            // Not known to be on disk: the write it guards must not go ahead.
            let _ = fs::remove_file(&flag);
            return Err(err.into());
        }
        let _ = sync_dir(&flag);
        Ok(())
    }

    /// Whether a `.bak` that should be gone (it opens with a retired recovery
    /// key) is still waiting to be dropped. The app warns while it is.
    pub fn backup_forget_pending(&self) -> bool {
        self.dir.join(FORGET_BACKUP).is_file()
    }

    /// Marks a newly issued recovery key as not yet confirmed by the person.
    /// Set before the slot is written, so a crash, or an app that locks
    /// before the key is shown, is noticed at the next unlock.
    /// The flag holds `token` (`IssuedKey::token`), naming the key it is for.
    pub(crate) fn mark_recovery_unconfirmed(&self, token: &str) -> Result<()> {
        let mut flag = create_private(&self.dir.join(UNCONFIRMED))?;
        flag.write_all(token.as_bytes())?;
        flag.sync_all()?;
        Ok(())
    }

    /// The token in the flag, when it is set.
    pub(crate) fn unconfirmed_token(&self) -> Option<String> {
        fs::read_to_string(self.dir.join(UNCONFIRMED)).ok()
    }

    /// Drops the flag whichever key it names: the slot it was about is gone.
    pub(crate) fn drop_recovery_flag(&self) -> Result<()> {
        Ok(remove_if_present(&self.dir.join(UNCONFIRMED))?)
    }

    /// Whether a recovery key was issued that nobody confirmed seeing.
    pub fn recovery_unconfirmed(&self) -> bool {
        self.dir.join(UNCONFIRMED).is_file()
    }

    /// The person typed back the recovery key that `token` came with. Clears
    /// the flag only when it names that key: `false`, and the flag stays,
    /// when a newer key was issued since (by another window, say), so a
    /// key nobody saw is never marked seen. `true` when nothing is pending.
    pub fn confirm_recovery(&self, token: &str) -> Result<bool> {
        self.locked(|store| {
            let flag = store.dir.join(UNCONFIRMED);
            match fs::read_to_string(&flag) {
                Err(err) if err.kind() == std::io::ErrorKind::NotFound => Ok(true),
                Err(err) => Err(err.into()),
                Ok(named) if !token.is_empty() && named.trim() == token => {
                    remove_if_present(&flag)?;
                    Ok(true)
                }
                Ok(_) => Ok(false),
            }
        })
    }

    /// Writes the vault through a temporary file. `verify` must accept the
    /// bytes read back from that file before anything else changes: on a
    /// failed check the temporary file is deleted and the vault and its
    /// `.bak` are left exactly as they were.
    ///
    /// With `Forget`, the `.bak` is flagged before the vault changes, so a
    /// crash between the rename and the overwrite of the `.bak` still leaves
    /// it flagged, and the next write overwrites it.
    pub(crate) fn write(
        &self,
        file: &VaultFile,
        history: History,
        verify: &dyn Fn(&[u8]) -> bool,
    ) -> Result<()> {
        let flagged = history == History::Forget && !self.backup_forget_pending();
        if flagged {
            self.flag_forget_backup()?;
        }
        let temp = temp_beside(&self.vault_path());
        let written = replace(
            &temp,
            &self.vault_path(),
            &self.dir.join(BACKUP),
            &file.encode(),
            verify,
        );
        if written.is_err() {
            // Best effort: the temp file holds only ciphertext, but no litter.
            // A crash before this line is swept at the next `locked`.
            let _ = fs::remove_file(&temp);
            if flagged {
                // The vault and its `.bak` are as they were: nothing to forget.
                let _ = fs::remove_file(self.dir.join(FORGET_BACKUP));
            }
        }
        written?;
        // The new vault is on disk from here on: nothing below may fail the
        // write, or a caller would drop a recovery key the vault now needs.
        // A failed overwrite leaves the flag for the next write.
        if self.backup_forget_pending() && self.forget_backup().is_ok() {
            let _ = fs::remove_file(self.dir.join(FORGET_BACKUP));
        }
        Ok(())
    }
}

/// Writes `bytes` to `temp`, checks them, renames a copy of the old vault
/// over `backup`, then `temp` over `vault`. An error means `vault` is
/// unchanged. A `backup` that cannot be replaced keeps an older version and
/// does not fail the write.
fn replace(
    temp: &Path,
    vault: &Path,
    backup: &Path,
    bytes: &[u8],
    verify: &dyn Fn(&[u8]) -> bool,
) -> Result<()> {
    let mut out = create_private(temp)?;
    out.write_all(bytes)?;
    out.sync_all()?;
    drop(out);
    // What reached the disk, not what was meant to: nothing unverified is
    // ever renamed over the vault or copied over the .bak.
    if !verify(&read_vault_file(temp)?) {
        return Err(corrupt(
            "The vault was not saved: the new file did not read back correctly. Nothing was changed.",
        ));
    }
    // The `.bak` is only ever replaced whole, by a rename: never rewritten
    // in place, where a crash could leave it half old, half new. It lands
    // before the vault changes, so no crash leaves the previous version
    // only in a temporary file.
    if vault.is_file() {
        let previous = stage_copy(vault)?;
        let _ = rename_or_remove(&previous, backup);
    }
    fs::rename(temp, vault)?;
    // Best effort: some file systems (FUSE, SMB) refuse to sync a folder, and
    // the rename has already landed. SQLite ignores the same error.
    let _ = sync_dir(vault);
    Ok(())
}

/// Copies the vault at `vault` to a synced temporary file beside it, to be
/// renamed over the `.bak`. Named like the vault's own temporary files, so
/// one a crash leaves behind is swept at the next `locked`.
fn stage_copy(vault: &Path) -> std::io::Result<PathBuf> {
    let temp = temp_beside(vault);
    let copied = copy_durably(vault, &temp);
    if copied.is_err() {
        let _ = fs::remove_file(&temp);
    }
    copied.map(|()| temp)
}

fn rename_or_remove(temp: &Path, to: &Path) -> std::io::Result<()> {
    let renamed = fs::rename(temp, to);
    if renamed.is_err() {
        let _ = fs::remove_file(temp);
    }
    renamed
}

/// `vault.salted.` then the 16 lower-case hex digits of `temp_beside`, then `.tmp`.
fn is_vault_temp(name: &str) -> bool {
    let Some(hex) = name
        .strip_prefix(VAULT)
        .and_then(|rest| rest.strip_prefix('.'))
        .and_then(|rest| rest.strip_suffix(".tmp"))
    else {
        return false;
    };
    hex.len() == 16 && hex.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
}

pub(crate) fn remove_if_present(path: &Path) -> std::io::Result<()> {
    match fs::remove_file(path) {
        Err(err) if err.kind() != std::io::ErrorKind::NotFound => Err(err),
        _ => Ok(()),
    }
}

/// A random temporary name in the same folder as `path`, so a rename onto
/// `path` never crosses file systems.
fn temp_beside(path: &Path) -> PathBuf {
    let suffix: [u8; 8] = crypto::random();
    let hex = crate::release::to_hex(&suffix);
    let mut name = path.as_os_str().to_owned();
    name.push(format!(".{hex}.tmp"));
    PathBuf::from(name)
}

/// Copies `from` to `to` through a synced temporary file and a rename, so
/// `to` is either as it was or complete. What reached the disk must equal
/// `from` and pass `check` before the rename. `from` is only read.
fn copy_atomically(from: &Path, to: &Path, check: &dyn Fn(&[u8]) -> bool) -> Result<()> {
    let bytes = read_vault_file(from)?;
    let temp = temp_beside(to);
    let copied = write_and_rename(&temp, to, &bytes, check);
    if copied.is_err() {
        let _ = fs::remove_file(&temp);
    }
    copied
}

fn write_and_rename(
    temp: &Path,
    to: &Path,
    bytes: &[u8],
    check: &dyn Fn(&[u8]) -> bool,
) -> Result<()> {
    let mut out = create_private(temp)?;
    out.write_all(bytes)?;
    out.sync_all()?;
    drop(out);
    // Zeroed on drop: for a note export this is the text in the clear.
    let back = Zeroizing::new(read_vault_file(temp)?);
    if back.as_slice() != bytes || !check(&back) {
        return Err(corrupt(
            "The copy did not read back correctly, so nothing was replaced.",
        ));
    }
    fs::rename(temp, to)?;
    // Best effort, as in `replace`.
    let _ = sync_dir(to);
    Ok(())
}

fn copy_durably(from: &Path, to: &Path) -> std::io::Result<()> {
    fs::copy(from, to)?;
    OpenOptions::new().write(true).open(to)?.sync_all()
}

/// Reads at most one byte past `cap` from `reader`; the caller refuses a
/// result longer than `cap`. The length read is checked, not any metadata, so
/// a file that grows, a pipe or a device cannot make this read without end.
/// Up to a note's size is reserved at once and the buffer is wiped on drop, so
/// a note read from disk leaves no freed copy while it grows.
pub fn read_capped(reader: impl Read, cap: u64) -> io::Result<Zeroizing<Vec<u8>>> {
    let reserve = usize::try_from(cap).map_or(MAX_TEXT_BYTES, |c| c.min(MAX_TEXT_BYTES)) + 1;
    let mut bytes = Zeroizing::new(Vec::with_capacity(reserve));
    reader.take(cap.saturating_add(1)).read_to_end(&mut bytes)?;
    Ok(bytes)
}

/// Reads a vault or backup file, refusing one too large to be a vault.
pub(crate) fn read_vault_file(path: &Path) -> Result<Vec<u8>> {
    let mut bytes = read_capped(File::open(path)?, MAX_FILE_BYTES)?;
    if bytes.len() as u64 > MAX_FILE_BYTES {
        return Err(Error::TooLarge(format!(
            "{} is larger than {} MiB, too large to be a vault.",
            path.display(),
            MAX_FILE_BYTES / (1024 * 1024)
        )));
    }
    Ok(std::mem::take(&mut *bytes))
}

/// Write access that creates files only their owner can read (0600) on Unix.
/// On Windows the folder under `%LOCALAPPDATA%` is already the user's alone.
fn private_options() -> OpenOptions {
    let mut options = OpenOptions::new();
    options.write(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    options
}

/// A new or emptied file; private when this call creates it.
pub(crate) fn create_private(path: &Path) -> std::io::Result<File> {
    private_options().create(true).truncate(true).open(path)
}

/// On Unix a rename is durable only once its folder is synced as well.
#[cfg(unix)]
fn sync_dir(path: &Path) -> std::io::Result<()> {
    path.parent()
        .map_or(Ok(()), |dir| File::open(dir)?.sync_all())
}

#[cfg(not(unix))]
fn sync_dir(_path: &Path) -> std::io::Result<()> {
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn vars(
        pairs: &'static [(&'static str, &'static str)],
    ) -> impl Fn(&'static str) -> Option<OsString> {
        move |name| {
            pairs
                .iter()
                .find(|(key, _)| *key == name)
                .map(|(_, value)| OsString::from(value))
        }
    }

    #[test]
    fn the_override_wins() {
        let env = vars(&[("SALTED_DIR", "/x"), ("LOCALAPPDATA", "/y")]);

        assert_eq!(locate(&env), Some(PathBuf::from("/x")));
        assert_eq!(locate_old(&env), None);
    }

    #[test]
    fn an_empty_or_relative_data_folder_is_refused() {
        for env in [
            vars(&[("SALTED_DIR", "")]),
            vars(&[("SALTED_DIR", "relative/salted")]),
            vars(&[("HOME", ""), ("LOCALAPPDATA", ""), ("XDG_DATA_HOME", "")]),
        ] {
            assert!(matches!(data_dir(&env), Err(Error::Unsupported(_))));
        }
        let none = vars(&[]);
        assert!(matches!(data_dir(&none), Err(Error::Unsupported(_))));
    }

    #[cfg(windows)]
    #[test]
    fn windows_uses_local_app_data() {
        let env = vars(&[("LOCALAPPDATA", "/local"), ("HOME", "/home/a")]);

        assert_eq!(locate(&env), Some(PathBuf::from("/local/Salted")));
        assert_eq!(locate_old(&env), Some(PathBuf::from("/local/saltcellar")));
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn macos_uses_application_support() {
        let env = vars(&[
            ("HOME", "/Users/a"),
            ("XDG_DATA_HOME", "/xdg"),
            ("LOCALAPPDATA", "/local"),
        ]);

        assert_eq!(
            locate(&env),
            Some(PathBuf::from("/Users/a/Library/Application Support/Salted"))
        );
        assert_eq!(
            locate_old(&env),
            Some(PathBuf::from(
                "/Users/a/Library/Application Support/saltcellar"
            ))
        );
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn linux_uses_xdg_data_home() {
        let env = vars(&[
            ("XDG_DATA_HOME", "/xdg"),
            ("HOME", "/home/a"),
            ("LOCALAPPDATA", "/local"),
        ]);

        assert_eq!(locate(&env), Some(PathBuf::from("/xdg/salted")));
        assert_eq!(locate_old(&env), Some(PathBuf::from("/xdg/saltcellar")));
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn linux_falls_back_to_local_share() {
        let env = vars(&[("XDG_DATA_HOME", "relative/data"), ("HOME", "/home/a")]);

        assert_eq!(
            locate(&env),
            Some(PathBuf::from("/home/a/.local/share/salted"))
        );
        assert_eq!(
            locate_old(&env),
            Some(PathBuf::from("/home/a/.local/share/saltcellar"))
        );
    }

    #[cfg(unix)]
    fn mode(path: &Path) -> u32 {
        use std::os::unix::fs::PermissionsExt;
        fs::metadata(path).unwrap().permissions().mode() & 0o777
    }

    #[cfg(unix)]
    #[test]
    fn unix_files_and_folder_are_private() {
        let (_base, old, mut store) = old_and_new();

        store.migrate_from(&old).unwrap();
        let vault = store.vault_path();
        let backup = store.dir().join(BACKUP);
        replace(&temp_beside(&vault), &vault, &backup, b"new", &|_| true).unwrap();
        crate::lockout::fail(store.dir());

        assert_eq!(mode(store.dir()), 0o700);
        for file in [
            vault,
            backup,
            store.dir().join(LOCK),
            store.dir().join(crate::lockout::FILE),
        ] {
            assert_eq!(mode(&file), 0o600, "{}", file.display());
        }
    }

    /// A pre-rename folder holding `vault.saltcellar` (and its `.bak`), and an
    /// empty new folder beside it.
    fn old_and_new() -> (tempfile::TempDir, PathBuf, Store) {
        let base = tempfile::tempdir().unwrap();
        let old = base.path().join(OLD_DIR);
        fs::create_dir(&old).unwrap();
        fs::write(old.join(OLD_VAULT), b"old vault bytes").unwrap();
        fs::write(old.join(OLD_BACKUP), b"old backup bytes").unwrap();
        let store = Store::at(base.path().join(DIR));
        (base, old, store)
    }

    #[test]
    fn a_deleted_vault_is_not_copied_in_again_from_the_old_folder() {
        let (_base, old, mut store) = old_and_new();
        store.migrate_from(&old).unwrap();
        fs::remove_file(store.vault_path()).unwrap();

        let mut again = Store::at(store.dir().to_path_buf());
        again.migrate_from(&old).unwrap();

        assert!(!again.exists());
        assert_eq!(again.migrated_from(), None);
    }

    #[test]
    fn an_existing_vault_marks_the_migration_done() {
        let (_base, old, mut store) = old_and_new();
        fs::create_dir_all(store.dir()).unwrap();
        fs::write(store.vault_path(), b"current").unwrap();

        store.migrate_from(&old).unwrap();
        fs::remove_file(store.vault_path()).unwrap();
        store.migrate_from(&old).unwrap();

        assert!(!store.exists());
    }

    /// Migrated by a build without the marker, then the vault went but its
    /// `.bak` stayed: migrating again keeps that `.bak` aside, byte for byte.
    #[test]
    fn migrating_keeps_an_orphaned_backup_aside() {
        let (_base, old, mut store) = old_and_new();
        fs::create_dir_all(store.dir()).unwrap();
        fs::write(store.dir().join(BACKUP), b"newer orphaned backup").unwrap();

        store.migrate_from(&old).unwrap();

        let orphans: Vec<_> = fs::read_dir(store.dir())
            .unwrap()
            .map(|entry| entry.unwrap().path())
            .filter(|path| path.to_string_lossy().contains(".bak.orphan-"))
            .collect();
        assert_eq!(orphans.len(), 1);
        assert_eq!(fs::read(&orphans[0]).unwrap(), b"newer orphaned backup");
        assert_eq!(
            fs::read(store.dir().join(BACKUP)).unwrap(),
            b"old backup bytes"
        );
    }

    #[test]
    fn migrates_when_only_the_old_vault_exists() {
        let (_base, old, mut store) = old_and_new();

        store.migrate_from(&old).unwrap();

        assert_eq!(fs::read(store.vault_path()).unwrap(), b"old vault bytes");
        assert_eq!(
            fs::read(store.dir().join(BACKUP)).unwrap(),
            b"old backup bytes"
        );
        assert_eq!(store.migrated_from(), Some(old.join(OLD_VAULT).as_path()));
    }

    #[test]
    fn does_nothing_when_the_new_vault_exists() {
        let (_base, old, mut store) = old_and_new();
        fs::create_dir(store.dir()).unwrap();
        fs::write(store.vault_path(), b"new vault bytes").unwrap();

        store.migrate_from(&old).unwrap();

        assert_eq!(fs::read(store.vault_path()).unwrap(), b"new vault bytes");
        assert!(!store.dir().join(BACKUP).exists());
        assert_eq!(store.migrated_from(), None);
    }

    #[test]
    fn leaves_the_old_files_byte_identical() {
        let (_base, old, mut store) = old_and_new();

        store.migrate_from(&old).unwrap();

        assert_eq!(fs::read(old.join(OLD_VAULT)).unwrap(), b"old vault bytes");
        assert_eq!(fs::read(old.join(OLD_BACKUP)).unwrap(), b"old backup bytes");
        let mut left: Vec<_> = fs::read_dir(&old)
            .unwrap()
            .map(|entry| entry.unwrap().file_name())
            .collect();
        left.sort();
        assert_eq!(left, [OLD_VAULT, OLD_BACKUP].map(OsString::from));
    }

    #[test]
    fn a_missing_old_folder_is_fine() {
        let base = tempfile::tempdir().unwrap();
        let mut store = Store::at(base.path().join(DIR));

        store.migrate_from(&base.path().join(OLD_DIR)).unwrap();

        assert!(!store.exists());
        assert_eq!(store.migrated_from(), None);
    }

    #[test]
    fn no_folder_at_all_is_none() {
        assert_eq!(locate(vars(&[])), None);
    }

    fn a_file_to_write() -> VaultFile {
        use crate::{
            crypto::{KdfParams, SALT_LEN, V2_PARAMS_LEN},
            format::{Slot, SlotKind, Version, WRAPPED_LEN},
        };
        VaultFile {
            version: Version::V2,
            kdf: KdfParams::DEFAULT,
            slots: vec![Slot {
                kind: SlotKind::Password,
                salt: [1; SALT_LEN],
                params: vec![2; V2_PARAMS_LEN],
                wrapped: [3; WRAPPED_LEN],
            }],
            body_params: vec![4; V2_PARAMS_LEN],
            body: vec![5; 32],
        }
    }

    /// A write whose read-back fails (here: a check that refuses whatever
    /// reached the disk, standing in for a corrupting disk) leaves the vault
    /// and its .bak byte for byte as they were, and no temporary file.
    #[test]
    fn a_write_that_does_not_read_back_changes_nothing() {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::at(dir.path());
        fs::write(store.vault_path(), b"current vault").unwrap();
        fs::write(dir.path().join(BACKUP), b"current backup").unwrap();

        for history in [History::Keep, History::Forget] {
            let written = store.write(&a_file_to_write(), history, &|_| false);

            assert!(matches!(written, Err(Error::Corrupt(_))));
            assert_eq!(fs::read(store.vault_path()).unwrap(), b"current vault");
            assert_eq!(
                fs::read(dir.path().join(BACKUP)).unwrap(),
                b"current backup"
            );
            let mut left: Vec<_> = fs::read_dir(dir.path())
                .unwrap()
                .map(|entry| entry.unwrap().file_name())
                .collect();
            left.sort();
            assert_eq!(left, [VAULT, BACKUP].map(OsString::from));
        }
    }

    /// The check sees exactly the bytes that were written, and a passing
    /// check lets the write land.
    #[test]
    fn the_read_back_sees_the_written_bytes() {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::at(dir.path());
        let file = a_file_to_write();
        let expected = file.encode();

        store
            .write(&file, History::Keep, &|bytes| bytes == expected.as_slice())
            .unwrap();

        assert_eq!(fs::read(store.vault_path()).unwrap(), expected);
    }

    #[test]
    fn a_pending_backup_drop_happens_at_the_next_write() {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::at(dir.path());
        fs::write(store.vault_path(), b"old vault").unwrap();
        fs::write(dir.path().join(BACKUP), b"retired backup").unwrap();
        store.flag_forget_backup().unwrap();
        assert!(store.backup_forget_pending());

        store
            .write(&a_file_to_write(), History::Keep, &|_| true)
            .unwrap();

        assert!(!store.backup_forget_pending());
        assert_eq!(
            fs::read(dir.path().join(BACKUP)).unwrap(),
            fs::read(store.vault_path()).unwrap()
        );
    }

    #[test]
    fn the_unconfirmed_recovery_flag_sets_and_clears() {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::at(dir.path());

        assert!(store.confirm_recovery("aa").unwrap());
        store.mark_recovery_unconfirmed("bb").unwrap();
        assert!(store.recovery_unconfirmed());
        assert!(store.confirm_recovery("bb").unwrap());
        assert!(!store.recovery_unconfirmed());
    }

    /// A token for another key, or none, never clears the flag.
    #[test]
    fn only_the_token_of_the_pending_key_confirms_it() {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::at(dir.path());
        store.mark_recovery_unconfirmed("newer").unwrap();

        assert!(!store.confirm_recovery("older").unwrap());
        assert!(!store.confirm_recovery("").unwrap());
        assert!(store.recovery_unconfirmed());
        assert!(store.confirm_recovery("newer").unwrap());
        assert!(!store.recovery_unconfirmed());
    }

    /// A hard link to the old `.bak` still reads the old bytes afterwards:
    /// the `.bak` was replaced by a rename, never rewritten in place.
    #[test]
    fn the_backup_is_replaced_whole_never_rewritten_in_place() {
        for history in [History::Keep, History::Forget] {
            let dir = tempfile::tempdir().unwrap();
            let store = Store::at(dir.path());
            fs::write(store.vault_path(), b"current vault").unwrap();
            fs::write(dir.path().join(BACKUP), b"older backup").unwrap();
            let held = dir.path().join("held");
            fs::hard_link(dir.path().join(BACKUP), &held).unwrap();

            store.write(&a_file_to_write(), history, &|_| true).unwrap();

            let expected = match history {
                History::Keep => b"current vault".to_vec(),
                History::Forget => a_file_to_write().encode(),
            };
            assert_eq!(fs::read(dir.path().join(BACKUP)).unwrap(), expected);
            assert_eq!(fs::read(&held).unwrap(), b"older backup");
            let mut left: Vec<_> = fs::read_dir(dir.path())
                .unwrap()
                .map(|entry| entry.unwrap().file_name())
                .collect();
            left.sort();
            assert_eq!(left, ["held", VAULT, BACKUP].map(OsString::from));
        }
    }

    /// The flag is on disk before anything replaces the vault (the read-back
    /// check runs just before the rename), so a crash between the rename and
    /// the overwrite of the `.bak` leaves the `.bak` flagged.
    #[test]
    fn a_forgetting_write_flags_the_backup_before_the_vault_changes() {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::at(dir.path());
        fs::write(store.vault_path(), b"old vault").unwrap();
        fs::write(dir.path().join(BACKUP), b"retired backup").unwrap();
        let flagged_first = std::cell::Cell::new(false);

        store
            .write(&a_file_to_write(), History::Forget, &|_| {
                flagged_first.set(store.backup_forget_pending());
                true
            })
            .unwrap();

        assert!(flagged_first.get());
        assert!(!store.backup_forget_pending());
        assert_eq!(
            fs::read(dir.path().join(BACKUP)).unwrap(),
            fs::read(store.vault_path()).unwrap()
        );
    }

    /// Once the rename has landed, a `.bak` that cannot be overwritten (here
    /// a folder in its place) does not fail the write: the drop is deferred.
    #[test]
    fn a_failed_forget_after_the_rename_still_reports_the_write() {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::at(dir.path());
        fs::create_dir(dir.path().join(BACKUP)).unwrap();
        let file = a_file_to_write();

        store.write(&file, History::Forget, &|_| true).unwrap();

        assert_eq!(fs::read(store.vault_path()).unwrap(), file.encode());
        assert!(store.backup_forget_pending());
    }

    #[test]
    fn taking_the_lock_sweeps_only_orphan_vault_temp_files() {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::at(dir.path());
        let orphan = dir.path().join("vault.salted.0123456789abcdef.tmp");
        let kept = [
            "vault.salted.bak.0123456789abcdef.tmp",
            "vault.salted.FEDCBA9876543210.tmp", // upper case; different digits, since Windows and macOS file names ignore case
            "vault.salted.0123.tmp",
            "notes.0123456789abcdef.tmp",
        ];
        fs::write(&orphan, b"old ciphertext").unwrap();
        for name in kept {
            fs::write(dir.path().join(name), b"keep").unwrap();
        }

        store.locked(|_| Ok(())).unwrap();

        assert!(!orphan.exists());
        for name in kept {
            assert!(dir.path().join(name).exists(), "{name}");
        }
    }

    #[test]
    fn an_orphan_backup_is_renamed_never_overwritten() {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::at(dir.path());
        fs::write(dir.path().join(BACKUP), b"second").unwrap();
        let earlier = dir
            .path()
            .join(format!("{BACKUP}.orphan-{}", lockout::now()));
        fs::write(&earlier, b"first").unwrap();

        let kept = store.keep_orphan_backup().unwrap().unwrap();

        assert_ne!(kept, earlier);
        assert_eq!(fs::read(&earlier).unwrap(), b"first");
        assert_eq!(fs::read(&kept).unwrap(), b"second");
        assert!(!dir.path().join(BACKUP).exists());
    }

    #[test]
    fn an_export_into_the_data_folder_is_refused() {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::at(dir.path());
        fs::write(store.vault_path(), a_file_to_write().encode()).unwrap();
        fs::write(dir.path().join(BACKUP), b"backup").unwrap();

        for dest in [
            store.vault_path(),
            dir.path().join(BACKUP),
            dir.path().join(LOCK),
            dir.path().join("copy.salted"),
        ] {
            assert!(matches!(store.copy_to(&dest), Err(Error::Unsupported(_))));
        }
        assert_eq!(fs::read(dir.path().join(BACKUP)).unwrap(), b"backup");
    }

    /// An existing destination is replaced whole through a temporary file,
    /// never truncated in place, and no temporary file is left.
    #[test]
    fn an_export_replaces_the_destination_whole() {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::at(dir.path());
        let vault = a_file_to_write().encode();
        fs::write(store.vault_path(), &vault).unwrap();
        let out = tempfile::tempdir().unwrap();
        let dest = out.path().join("backup.salted");
        fs::write(&dest, b"an older, longer backup that must be replaced").unwrap();

        store.copy_to(&dest).unwrap();

        assert_eq!(fs::read(&dest).unwrap(), vault);
        assert_eq!(fs::read_dir(out.path()).unwrap().count(), 1);
    }

    #[test]
    fn an_export_of_a_file_that_is_not_a_vault_leaves_the_destination() {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::at(dir.path());
        fs::write(store.vault_path(), b"not a vault").unwrap();
        let out = tempfile::tempdir().unwrap();
        let dest = out.path().join("backup.salted");
        fs::write(&dest, b"previous backup").unwrap();

        assert!(matches!(store.copy_to(&dest), Err(Error::Corrupt(_))));
        assert_eq!(fs::read(&dest).unwrap(), b"previous backup");
        assert_eq!(fs::read_dir(out.path()).unwrap().count(), 1);
    }

    #[test]
    fn a_file_over_the_cap_is_never_read() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("big");
        let file = File::create(&path).unwrap();
        file.set_len(MAX_FILE_BYTES + 1).unwrap();

        assert!(matches!(read_vault_file(&path), Err(Error::TooLarge(_))));
    }
}
