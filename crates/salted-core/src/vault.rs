//! Vault operations. Everything starts from `Store::create`, `unlock`,
//! `recover` or `restore`, and runs on the returned `Session`.
//!
//! Key hierarchy: Argon2id turns the master password (and, if the owner made
//! one, the recovery key) into a key-encryption key. Each one seals the same
//! random 256-bit data key into its own slot; the data key seals the entries.
//! A password change seals a fresh data key, so an old password together with
//! an old copy of the file opens only that old copy.

use std::{
    fmt, io,
    path::{Path, PathBuf},
};

use icu_normalizer::ComposingNormalizerBorrowed;
use serde::{Deserialize, Serialize};
use zeroize::{Zeroize, ZeroizeOnDrop, Zeroizing};

use crate::{
    Error, Result,
    crypto::{self, KEY_LEN, KdfParams, Key, SALT_LEN},
    error::corrupt,
    format::{MAX_FILE_BYTES, Slot, SlotKind, VaultFile, Version, slot_aad},
    lockout, names,
    notes::{self, Note, NoteInfo},
    password,
    store::{History, Store, read_vault_file},
};

/// A recovery key as the owner writes it down. Shown once, never stored.
pub type RecoveryKey = Zeroizing<String>;

/// Bodies are padded to a multiple of this, so the file size says little
/// about how many entries the vault holds.
const PAD_TO: usize = 4096;

/// HKDF labels: a key derived for one purpose never opens another's seal.
const BODY_INFO: &[u8] = b"salted vault v2 file key";

fn slot_info(kind: SlotKind) -> &'static [u8] {
    match kind {
        SlotKind::Password => b"salted vault v2 password slot key",
        SlotKind::Recovery => b"salted vault v2 recovery slot key",
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ChangeKind {
    Added,
    Replaced,
}

/// The decrypted entries and notes. Zeroed when dropped.
#[derive(Default, Serialize, Deserialize, Zeroize, ZeroizeOnDrop)]
#[serde(deny_unknown_fields)]
pub(crate) struct Body {
    pub entries: Vec<Entry>,
    /// Absent from a vault saved before notes existed, which opens with
    /// none. Left out while empty, so such a vault is written as before.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub notes: Vec<Note>,
}

#[derive(Clone, Serialize, Deserialize, Zeroize, ZeroizeOnDrop)]
#[serde(deny_unknown_fields)]
pub struct Entry {
    pub project: String,
    pub key: String,
    pub value: String,
    /// Unix seconds of the last change.
    pub updated: u64,
}

/// Never prints the value, so an entry can be debug-printed safely.
impl fmt::Debug for Entry {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Entry")
            .field("project", &self.project)
            .field("key", &self.key)
            .field("value", &"<redacted>")
            .field("updated", &self.updated)
            .finish()
    }
}

/// A recovery key just issued: shown once, never stored.
pub struct IssuedKey {
    pub key: RecoveryKey,
    /// Names this key to `Store::confirm_recovery`: the hex of its slot's
    /// salt, which is not secret.
    pub token: String,
}

/// What `Store::create` and `Store::restore` made.
pub struct NewVault {
    /// The vault, already open: no unlock follows, so no lockout left over
    /// from an earlier vault can keep the recovery key from the person.
    pub session: Session,
    /// A new recovery key, marked unconfirmed until `confirm_recovery`.
    pub recovery: Option<IssuedKey>,
    /// A `vault.salted.bak` with no vault beside it may be the only copy of
    /// older secrets, so it was moved here instead of being overwritten.
    /// The app says "An older backup was kept as <file name>".
    pub kept_backup: Option<PathBuf>,
}

impl Store {
    /// Creates a new vault and returns it open. Fails if a vault already
    /// exists. A lockout and flag files left from a vault that is gone are
    /// cleared, and an orphaned `.bak` is kept aside (`NewVault::kept_backup`).
    pub fn create(&self, master: &str, recovery: bool) -> Result<NewVault> {
        check_new_master(master)?;
        let (kek, salt) = password_key(master, KdfParams::DEFAULT)?;
        let body = Body::default();
        let (file, dek, issued) = seal_new(KdfParams::DEFAULT, &kek, salt, &body, recovery)?;
        let kept_backup = self.locked(|store| {
            if store.exists() {
                return Err(Error::VaultExists);
            }
            let kept = store.keep_orphan_backup()?;
            store.clear_flags()?;
            lockout::clear(store.dir())?;
            write_slots(store, &file, History::Keep, &kek, issued.as_ref())?;
            Ok(kept)
        })?;
        Ok(NewVault {
            session: Session {
                store: self.clone(),
                kek,
                dek,
                body,
            },
            recovery: issued,
            kept_backup,
        })
    }

    /// Opens the vault with the master password. A wrong one counts toward
    /// the lockout and carries a `wait` the caller sleeps before answering,
    /// outside the file lock.
    ///
    /// A format v1 vault is upgraded here: re-sealed as v2 under a fresh data
    /// key and a password key at today's cost, and written atomically.
    ///
    /// - Without a recovery slot, the v1 file is kept as `vault.salted.bak`;
    ///   it opens only with the same, unchanged password.
    /// - A v1 recovery slot cannot be re-sealed without its recovery key, so
    ///   the upgrade issues a new one, returned to be shown once. After the
    ///   verified write, the `.bak` is overwritten so no file in the data
    ///   folder opens with the retired key. If that copy fails, unlock still
    ///   succeeds (the new key must reach the person) and the `.bak` is
    ///   dropped at the next successful write; `backup_forget_pending` says
    ///   so meanwhile.
    /// - The new key is marked unconfirmed (a flag file) before the write and
    ///   stays so until `confirm_recovery`; every later change that issues
    ///   a recovery key sets it again. A crash before the person saw the key is then
    ///   noticed at the next unlock (`recovery_unconfirmed`).
    ///
    /// Every write is read back and opened before it replaces anything
    /// (`Store::write`), so a failed upgrade leaves the v1 file and its
    /// `.bak` untouched.
    pub fn unlock(&self, master: &str) -> Result<(Session, Option<IssuedKey>)> {
        self.locked(|store| {
            let file = store.read()?;
            let (mut session, nfc_kek) = store.open_with(&file, master)?;
            if file.version == Version::V2 {
                // Opened by the raw bytes of a password typed before NFC:
                // rewrap under the NFC form. Best effort: the vault opened
                // either way, and a failed write leaves the file as it was,
                // to be tried again at the next unlock.
                if let Some(kek) = nfc_kek
                    && rewrap_password_slot(store, file, &session.dek, &session.body, &kek).is_ok()
                {
                    session.kek = kek;
                }
                return Ok((session, None));
            }
            let recovery = file.slot(SlotKind::Recovery).is_some();
            let (kek, salt) = password_key(master, KdfParams::DEFAULT)?;
            let (fresh, dek, recovery_key) =
                seal_new(KdfParams::DEFAULT, &kek, salt, &session.body, recovery)?;
            // No `.bak` may keep opening with the retired recovery key.
            let history = if recovery {
                History::Forget
            } else {
                History::Keep
            };
            write_slots(store, &fresh, history, &kek, recovery_key.as_ref())?;
            session.kek = kek;
            session.dek = dek;
            Ok((session, recovery_key))
        })
    }

    /// Opens the vault with its recovery key and sets a new master password.
    /// Returns a new recovery key; the one used stops working.
    pub fn recover(&self, recovery_key: &str, new_master: &str) -> Result<(Session, IssuedKey)> {
        check_new_master(new_master)?;
        let secret = crypto::parse_recovery_key(recovery_key).ok_or(Error::BadRecoveryKey)?;
        self.locked(|store| {
            lockout::check(store.dir())?;
            let file = store.read()?;
            let slot = file.slot(SlotKind::Recovery).ok_or(Error::NoRecovery)?;
            let rkek = crypto::derive_key(&secret[..], &slot.salt, file.kdf)?;
            let Some(dek) = unwrap_slot(&file, slot, &rkek)? else {
                return Err(lockout::fail(store.dir()));
            };
            lockout::clear(store.dir())?;
            let body = open_body(&file, &dek)?;

            let (kek, salt) = password_key(new_master, KdfParams::DEFAULT)?;
            let (file, dek, fresh) = seal_new(KdfParams::DEFAULT, &kek, salt, &body, true)?;
            // Checked before the write: once it lands, the key must come back.
            let fresh = fresh.ok_or_else(|| corrupt("No recovery key was made."))?;
            write_slots(store, &file, History::Forget, &kek, Some(&fresh))?;
            let session = Session {
                store: store.clone(),
                kek,
                dek,
                body,
            };
            Ok((session, fresh))
        })
    }

    /// Makes the backup at `backup` this computer's vault, if its master
    /// password opens it, and only when there is no vault here. The restored
    /// vault gets a new data key, and a new recovery key (returned) when the
    /// backup had one: a recovery key replaced since, perhaps because it
    /// leaked, never opens the restored vault. A backup of format v1 or v2 is
    /// accepted; what is written is always v2, at today's cost. As in
    /// `create`, an orphaned `.bak` is kept aside (`NewVault::kept_backup`).
    pub fn restore(&self, backup: &Path, master: &str) -> Result<NewVault> {
        let file = VaultFile::parse(&read_vault_file(backup)?)?;
        self.locked(|store| {
            if store.exists() {
                return Err(Error::VaultExists);
            }
            // Re-sealed under the NFC form below, however it opened.
            let (mut session, _) = store.open_with(&file, master)?;
            let recovery = file.slot(SlotKind::Recovery).is_some();
            let (kek, salt) = password_key(master, KdfParams::DEFAULT)?;
            let (fresh, dek, issued) =
                seal_new(KdfParams::DEFAULT, &kek, salt, &session.body, recovery)?;
            // As in `create`: an orphaned `.bak` is kept aside, and flags
            // about a vault that is gone are dropped.
            let kept_backup = store.keep_orphan_backup()?;
            store.clear_flags()?;
            write_slots(store, &fresh, History::Keep, &kek, issued.as_ref())?;
            session.kek = kek;
            session.dek = dek;
            Ok(NewVault {
                session,
                recovery: issued,
                kept_backup,
            })
        })
    }

    /// `MasterCheck::verify`, under one file lock: the file read is the one
    /// `kek` must open (else `Stale`) and the one the password is checked
    /// against, so a vault swapped in between cannot pass with its own
    /// password. A wrong one counts toward the lockout.
    fn verify_master(&self, kek: &Key, master: &str) -> Result<()> {
        self.locked(|store| {
            let file = store.read()?;
            if file.version != Version::V2 {
                return Err(Error::Stale);
            }
            let slot = file.slot(SlotKind::Password).ok_or(Error::Stale)?;
            if unwrap_slot(&file, slot, kek)?.is_none() {
                return Err(Error::Stale);
            }
            lockout::check(store.dir())?;
            if open_password_slot(&file, slot, master)?.is_none() {
                return Err(lockout::fail(store.dir()));
            }
            lockout::clear(store.dir())
        })
    }

    /// Opens `file` with the master password. The second value is the NFC
    /// form's key when only the raw bytes opened it (a vault made before
    /// normalization), for the caller to rewrap the password slot under.
    fn open_with(&self, file: &VaultFile, master: &str) -> Result<(Session, Option<Key>)> {
        lockout::check(self.dir())?;
        let slot = file
            .slot(SlotKind::Password)
            .ok_or_else(|| corrupt("The vault has no password slot."))?;
        let Some(opened) = open_password_slot(file, slot, master)? else {
            return Err(lockout::fail(self.dir()));
        };
        lockout::clear(self.dir())?;
        let body = open_body(file, &opened.dek)?;
        let session = Session {
            store: self.clone(),
            kek: opened.kek,
            dek: opened.dek,
            body,
        };
        Ok((session, opened.nfc_kek))
    }
}

/// The master password in Unicode NFC, so the same password typed with a
/// composed or decomposed accent derives the same key (NIST SP 800-63B-4
/// §3.1.1.2). Every Argon2 run on a master password goes through this.
fn nfc(master: &str) -> Zeroizing<String> {
    let normalizer = ComposingNormalizerBorrowed::new_nfc();
    Zeroizing::new(normalizer.normalize(master).into_owned())
}

/// Checks a new master password against the policy in the NFC form the key
/// is derived from, so the form's live check and the save agree on its
/// length in characters.
pub fn check_new_master(master: &str) -> Result<()> {
    password::check_new("master", &nfc(master))
}

/// What a master password opened in a password slot.
struct Opened {
    /// The key that opened the slot.
    kek: Key,
    dek: Key,
    /// The NFC form's key, set only when the raw bytes opened the slot.
    nfc_kek: Option<Key>,
}

/// Tries the NFC form, then, only if it differs, the raw bytes a vault made
/// before normalization was keyed with. `None` is one wrong password: the
/// caller counts one failed attempt, however many forms were tried.
fn open_password_slot(file: &VaultFile, slot: &Slot, master: &str) -> Result<Option<Opened>> {
    let normal = nfc(master);
    let kek = crypto::derive_key(normal.as_bytes(), &slot.salt, file.kdf)?;
    if let Some(dek) = unwrap_slot(file, slot, &kek)? {
        return Ok(Some(Opened {
            kek,
            dek,
            nfc_kek: None,
        }));
    }
    if normal.as_str() == master {
        return Ok(None);
    }
    let raw = crypto::derive_key(master.as_bytes(), &slot.salt, file.kdf)?;
    let Some(dek) = unwrap_slot(file, slot, &raw)? else {
        return Ok(None);
    };
    Ok(Some(Opened {
        kek: raw,
        dek,
        nfc_kek: Some(kek),
    }))
}

/// Re-seals the v2 password slot under `kek` (the NFC form's key, same salt
/// and cost), keeps the recovery slot and data key, and writes it through
/// the usual verified save. No extra Argon2 run.
fn rewrap_password_slot(
    store: &Store,
    mut file: VaultFile,
    dek: &Key,
    body: &Body,
    kek: &Key,
) -> Result<()> {
    let kdf = file.kdf;
    for slot in &mut file.slots {
        if slot.kind == SlotKind::Password {
            *slot = wrap(kdf, SlotKind::Password, slot.salt, kek, dek);
        }
    }
    reseal(dek, body, &mut file)?;
    store.write(&file, History::Keep, &opens_with(kek))
}

/// An unlocked vault. Dropping it zeroes both keys and every value.
pub struct Session {
    store: Store,
    /// The master password's key-encryption key; it opens the password slot.
    kek: Key,
    dek: Key,
    body: Body,
}

/// Asks for the master password again, before an action that takes a copy
/// away or cannot be undone. Taken from the session while the caller holds
/// its own state; `verify` then runs Argon2 without it. Holds a copy of the
/// session's key, zeroed when dropped.
pub struct MasterCheck {
    store: Store,
    kek: Key,
}

impl MasterCheck {
    /// `Stale` unless the session's key opens the vault on disk; then the
    /// master password must open that same file.
    pub fn verify(&self, master: &str) -> Result<()> {
        self.store.verify_master(&self.kek, master)
    }
}

impl Session {
    pub fn master_check(&self) -> MasterCheck {
        MasterCheck {
            store: self.store.clone(),
            kek: self.kek.clone(),
        }
    }

    /// Every entry, in the order it was added.
    pub fn entries(&self) -> &[Entry] {
        &self.body.entries
    }

    /// Project names with their entry counts, `default` first, then by name.
    pub fn projects(&self) -> Vec<(String, usize)> {
        let mut projects: Vec<(String, usize)> = Vec::new();
        for entry in &self.body.entries {
            match projects
                .iter_mut()
                .find(|(name, _)| names::same(name, &entry.project))
            {
                Some((_, count)) => *count += 1,
                None => projects.push((entry.project.clone(), 1)),
            }
        }
        projects.sort_by_key(|(name, _)| {
            (
                !names::same(name, names::DEFAULT_PROJECT),
                name.to_lowercase(),
            )
        });
        projects
    }

    pub fn get(&self, project: &str, key: &str) -> Result<&Entry> {
        self.body
            .entries
            .iter()
            .find(|entry| names::same(&entry.project, project) && names::same(&entry.key, key))
            .ok_or_else(|| Error::NotFound {
                project: project.into(),
                key: key.into(),
            })
    }

    /// Every note without its text, most recently changed first.
    pub fn notes(&self) -> Vec<NoteInfo> {
        notes::list(&self.body.notes)
    }

    pub fn note(&self, id: &str) -> Result<&Note> {
        self.body
            .notes
            .iter()
            .find(|note| note.id == id)
            .ok_or(Error::NoteNotFound)
    }

    /// Ids of the notes whose title or text contains `query`, ignoring case,
    /// most recently changed first. An empty query matches every note.
    pub fn search_notes(&self, query: &str) -> Vec<String> {
        notes::search(&self.body.notes, query)
    }

    /// Adds a note and returns its id. The title is stored trimmed.
    pub fn create_note(&mut self, title: &str, text: &str) -> Result<String> {
        let title = notes::check_title(title)?;
        notes::check_text(text)?;
        let id = notes::new_id();
        let now = lockout::now();
        self.transact(History::Keep, |body| {
            body.notes.push(Note {
                id: id.clone(),
                title: title.into(),
                text: text.into(),
                created: now,
                updated: now,
            });
            Ok(())
        })?;
        Ok(id)
    }

    /// Replaces a note's title and text. `expected_updated` is the `updated`
    /// the page last read: when another window saved since, nothing changes
    /// and the answer is `NoteConflict`. The `.bak` keeps the previous version.
    pub fn update_note(
        &mut self,
        id: &str,
        title: &str,
        text: &str,
        expected_updated: u64,
    ) -> Result<()> {
        let title = notes::check_title(title)?;
        notes::check_text(text)?;
        let now = lockout::now();
        self.transact(History::Keep, |body| {
            let note = body
                .notes
                .iter_mut()
                .find(|note| note.id == id)
                .ok_or(Error::NoteNotFound)?;
            if note.updated != expected_updated {
                return Err(Error::NoteConflict);
            }
            note.title.zeroize();
            note.title = title.into();
            note.text.zeroize();
            note.text = text.into();
            note.updated = now.max(note.updated.saturating_add(1));
            Ok(())
        })
    }

    /// Removes a note, from the `.bak` too.
    pub fn delete_note(&mut self, id: &str) -> Result<()> {
        self.transact(History::Forget, |body| {
            let at = body
                .notes
                .iter()
                .position(|note| note.id == id)
                .ok_or(Error::NoteNotFound)?;
            // Zeroed as it drops.
            drop(body.notes.remove(at));
            Ok(())
        })
    }

    /// Writes a note's text, unencrypted, to `dest`: atomically, and never
    /// inside the data folder.
    pub fn export_note(&self, id: &str, dest: &Path) -> Result<()> {
        self.store
            .write_outside(dest, self.note(id)?.text.as_bytes())
    }

    /// Re-reads the file, picking up changes made by another window.
    /// Returns whether the vault has a recovery key, which another window
    /// may have added or removed: read from the same file.
    ///
    /// Takes no file lock, so another window's Argon2 unlock never stalls it.
    /// Every write lands by rename, so one read sees a whole old or a whole
    /// new file, and only the vault file is read: no flag file. Any write
    /// still goes through `transact`, which re-reads under the lock.
    pub fn refresh(&mut self) -> Result<bool> {
        let file = self.store.read()?;
        self.reload(&file)?;
        Ok(file.slot(SlotKind::Recovery).is_some())
    }

    /// Adds or replaces a value.
    pub fn put(&mut self, project: &str, key: &str, value: &str) -> Result<ChangeKind> {
        names::check_name("project", project)?;
        names::check_name("key", key)?;
        names::check_value(value)?;
        let now = lockout::now();
        self.transact(History::Keep, |body| {
            Ok(upsert(&mut body.entries, project, key, value, now))
        })
    }

    pub fn delete_key(&mut self, project: &str, key: &str) -> Result<()> {
        self.transact(History::Forget, |body| {
            let before = body.entries.len();
            body.entries.retain(|entry| {
                !(names::same(&entry.project, project) && names::same(&entry.key, key))
            });
            if body.entries.len() == before {
                return Err(Error::NotFound {
                    project: project.into(),
                    key: key.into(),
                });
            }
            Ok(())
        })
    }

    /// Removes a project and every key in it. Returns how many keys went.
    pub fn delete_project(&mut self, project: &str) -> Result<usize> {
        self.transact(History::Forget, |body| {
            let before = body.entries.len();
            body.entries
                .retain(|entry| !names::same(&entry.project, project));
            match before - body.entries.len() {
                0 => Err(Error::NotFound {
                    project: project.into(),
                    key: "*".into(),
                }),
                removed => Ok(removed),
            }
        })
    }

    /// Removes every key in every project. The vault and its password stay.
    pub fn truncate(&mut self) -> Result<usize> {
        self.transact(History::Forget, |body| {
            let removed = body.entries.len();
            body.entries.clear();
            Ok(removed)
        })
    }

    /// Changes the master password and seals a new data key, at today's
    /// default cost. Other windows go `Stale`. When the vault has a recovery
    /// key, returns its replacement: the old one opens only older copies.
    pub fn change_master(&mut self, new_master: &str) -> Result<Option<IssuedKey>> {
        check_new_master(new_master)?;
        let store = self.store.clone();
        store.locked(|store| {
            let file = store.read()?;
            self.reload(&file)?;
            let recovery = file.slot(SlotKind::Recovery).is_some();
            let (kek, salt) = password_key(new_master, KdfParams::DEFAULT)?;
            let (fresh, dek, recovery_key) =
                seal_new(KdfParams::DEFAULT, &kek, salt, &self.body, recovery)?;
            write_slots(store, &fresh, History::Forget, &kek, recovery_key.as_ref())?;
            self.kek = kek;
            self.dek = dek;
            Ok(recovery_key)
        })
    }

    /// Issues a new recovery key (`on`) or removes it. A new data key is
    /// sealed either way, so a previous recovery key opens nothing saved
    /// from now on.
    pub fn set_recovery(&mut self, on: bool) -> Result<Option<IssuedKey>> {
        let store = self.store.clone();
        store.locked(|store| {
            let file = store.read()?;
            self.reload(&file)?;
            let salt = file
                .slot(SlotKind::Password)
                .map(|slot| slot.salt)
                .ok_or_else(|| corrupt("The vault has no password slot."))?;
            let (fresh, dek, recovery_key) = seal_new(file.kdf, &self.kek, salt, &self.body, on)?;
            write_slots(
                store,
                &fresh,
                History::Forget,
                &self.kek,
                recovery_key.as_ref(),
            )?;
            if !on {
                // The recovery slot is gone: no key is left to confirm.
                let _ = store.drop_recovery_flag();
            }
            self.dek = dek;
            Ok(recovery_key)
        })
    }

    pub fn has_recovery(&self) -> bool {
        self.store
            .locked(Store::read)
            .is_ok_and(|file| file.slot(SlotKind::Recovery).is_some())
    }

    /// Writes a backup to `dest`: the vault file as it is, still encrypted,
    /// opened later by the master password or recovery key current now.
    /// Always format v2: `reload` refuses any other.
    pub fn export(&mut self, dest: &Path) -> Result<()> {
        let store = self.store.clone();
        store.locked(|store| {
            self.reload(&store.read()?)?;
            store.copy_to(dest)
        })
    }

    /// Lock, re-read, apply, write. `apply` sees the freshest body. When
    /// anything fails, the body goes back to what is on disk, so `get`
    /// never serves a value that was not saved.
    fn transact<T>(
        &mut self,
        history: History,
        apply: impl FnOnce(&mut Body) -> Result<T>,
    ) -> Result<T> {
        let store = self.store.clone();
        store.locked(|store| {
            let mut file = store.read()?;
            self.reload(&file)?;
            // Zeroed on drop, like the body it copies.
            let saved = Body {
                entries: self.body.entries.clone(),
                notes: self.body.notes.clone(),
            };
            let applied = apply(&mut self.body).and_then(|out| {
                reseal(&self.dek, &self.body, &mut file)?;
                store.write(&file, history, &opens_with(&self.kek))?;
                Ok(out)
            });
            if applied.is_err() {
                self.body = saved;
            }
            applied
        })
    }

    /// Takes the data key and body from the file. `Stale` when the master
    /// password was changed elsewhere; a new recovery key made elsewhere is
    /// picked up silently. A file that is not v2 (an older copy put back by
    /// hand) is `Stale` too: the next unlock upgrades it, and no v1 file is
    /// ever written or exported.
    fn reload(&mut self, file: &VaultFile) -> Result<()> {
        if file.version != Version::V2 {
            return Err(Error::Stale);
        }
        let slot = file.slot(SlotKind::Password).ok_or(Error::Stale)?;
        let dek = unwrap_slot(file, slot, &self.kek)?.ok_or(Error::Stale)?;
        self.body = open_body(file, &dek)?;
        self.dek = dek;
        Ok(())
    }
}

/// The read-back check every write passes to `Store::write`: the bytes on
/// disk parse, `kek` opens the password slot, and the data key in it opens
/// the body. The body's associated data covers every slot, so a damaged
/// recovery slot fails this too.
fn opens_with(kek: &Key) -> impl Fn(&[u8]) -> bool + '_ {
    move |bytes| {
        VaultFile::parse(bytes).is_ok_and(|file| {
            file.slot(SlotKind::Password)
                .and_then(|slot| unwrap_slot(&file, slot, kek).ok().flatten())
                .is_some_and(|dek| open_body(&file, &dek).is_ok())
        })
    }
}

/// Writes a file whose slots were just sealed under `kek`. With `issued`,
/// the file holds a new recovery key: it is marked unconfirmed before the
/// write, so a key the person never saw (a crash, or an app that locked
/// before showing it) is noticed at the next unlock. Only
/// `confirm_recovery` clears the mark; a failed write puts it back as it was.
fn write_slots(
    store: &Store,
    file: &VaultFile,
    history: History,
    kek: &Key,
    issued: Option<&IssuedKey>,
) -> Result<()> {
    let Some(issued) = issued else {
        return store.write(file, history, &opens_with(kek));
    };
    let previous = store.unconfirmed_token();
    store.mark_recovery_unconfirmed(&issued.token)?;
    let written = store.write(file, history, &opens_with(kek));
    if written.is_err() {
        // The old slots, and the old recovery key, are still current.
        let _ = match previous {
            Some(token) => store.mark_recovery_unconfirmed(&token),
            None => store.drop_recovery_flag(),
        };
    }
    written
}

/// The key for a master password, in NFC, under a fresh salt.
fn password_key(master: &str, kdf: KdfParams) -> Result<(Key, [u8; SALT_LEN])> {
    let salt: [u8; SALT_LEN] = crypto::random();
    Ok((
        crypto::derive_key(nfc(master).as_bytes(), &salt, kdf)?,
        salt,
    ))
}

/// A complete new format v2 file: a fresh data key, sealed under `kek`
/// (whose salt is `salt`) and, with `recovery`, under a fresh recovery key,
/// which is returned.
fn seal_new(
    kdf: KdfParams,
    kek: &Key,
    salt: [u8; SALT_LEN],
    body: &Body,
    recovery: bool,
) -> Result<(VaultFile, Key, Option<IssuedKey>)> {
    let dek = crypto::new_key();
    let mut slots = vec![wrap(kdf, SlotKind::Password, salt, kek, &dek)];
    let mut recovery_key = None;
    if recovery {
        let (secret, text) = crypto::new_recovery_key();
        let rsalt: [u8; SALT_LEN] = crypto::random();
        let rkek = crypto::derive_key(&secret[..], &rsalt, kdf)?;
        slots.push(wrap(kdf, SlotKind::Recovery, rsalt, &rkek, &dek));
        recovery_key = Some(IssuedKey {
            key: text,
            token: crate::release::to_hex(&rsalt),
        });
    }
    let mut file = VaultFile {
        version: Version::V2,
        kdf,
        slots,
        body_params: Vec::new(),
        body: Vec::new(),
    };
    reseal(&dek, body, &mut file)?;
    Ok((file, dek, recovery_key))
}

/// Seals the data key under `kek` for a v2 slot, through a key derived for
/// this one seal and this slot kind (`crypto::seal`).
fn wrap(kdf: KdfParams, kind: SlotKind, salt: [u8; SALT_LEN], kek: &Key, dek: &Key) -> Slot {
    let aad = slot_aad(Version::V2, kdf, kind, &salt);
    let (params, ct) = crypto::seal(kek, slot_info(kind), &dek[..], &aad);
    let mut wrapped = [0u8; crate::format::WRAPPED_LEN];
    wrapped.copy_from_slice(&ct);
    Slot {
        kind,
        salt,
        params,
        wrapped,
    }
}

/// The data key in `slot`, if `kek` opens it, in either format. `None`
/// means a wrong key or an edited header; both are treated as a wrong
/// password.
fn unwrap_slot(file: &VaultFile, slot: &Slot, kek: &Key) -> Result<Option<Key>> {
    let aad = slot_aad(file.version, file.kdf, slot.kind, &slot.salt);
    let Some(plain) = crypto::open(
        file.version,
        kek,
        slot_info(slot.kind),
        &slot.params,
        &slot.wrapped,
        &aad,
    ) else {
        return Ok(None);
    };
    if plain.len() != KEY_LEN {
        return Err(corrupt("The vault's data key has the wrong length."));
    }
    let mut dek = Zeroizing::new([0u8; KEY_LEN]);
    dek.copy_from_slice(&plain);
    Ok(Some(dek))
}

/// Seals `body` into the v2 `file` under `dek`, bound to every byte before it.
fn reseal(dek: &Key, body: &Body, file: &mut VaultFile) -> Result<()> {
    let plain = pack(body)?;
    let (params, ct) = crypto::seal(dek, BODY_INFO, &plain, &file.prefix());
    file.body_params = params;
    file.body = ct;
    // Over the cap, the file would no longer read back as a vault.
    if file.encode().len() as u64 > MAX_FILE_BYTES {
        return Err(Error::TooLarge(format!(
            "The vault would be larger than {} MiB, so this was not saved. Shorten or delete some notes first.",
            MAX_FILE_BYTES / (1024 * 1024)
        )));
    }
    Ok(())
}

/// A slot opened but the body did not: the file was edited after it was written.
fn open_body(file: &VaultFile, dek: &Key) -> Result<Body> {
    let plain = crypto::open(
        file.version,
        dek,
        BODY_INFO,
        &file.body_params,
        &file.body,
        &file.prefix(),
    )
    .ok_or_else(|| corrupt("The vault file was modified or damaged, so it was not opened."))?;
    unpack(&plain)
}

/// Counts the bytes written to it and keeps none.
struct Counter(usize);

impl io::Write for Counter {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        self.0 += buf.len();
        Ok(buf.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

/// Length, JSON, then zeros up to a multiple of `PAD_TO`. The JSON is
/// measured first and then written straight into one buffer of the final
/// size, so no growing buffer is reallocated and freed while holding values.
fn pack(body: &Body) -> Result<Zeroizing<Vec<u8>>> {
    let unsaved = || corrupt("The vault could not be saved.");
    let mut counter = Counter(0);
    serde_json::to_writer(&mut counter, body).map_err(|_| unsaved())?;
    let json_len = counter.0;
    let len = u32::try_from(json_len)
        .map_err(|_| Error::TooLarge("The vault is too large to save.".into()))?;
    let total = (4 + json_len).div_ceil(PAD_TO) * PAD_TO;
    let mut out = Zeroizing::new(Vec::with_capacity(total));
    out.extend_from_slice(&len.to_le_bytes());
    serde_json::to_writer(&mut *out, body).map_err(|_| unsaved())?;
    if out.len() != 4 + json_len {
        return Err(unsaved());
    }
    out.resize(total, 0);
    Ok(out)
}

/// Each string is copied once into a buffer of its exact size. A string
/// with escapes (`"`, `\`, control characters) first passes through
/// serde_json's private scratch buffer; the app's global allocator
/// (`app/src/zeroing_alloc.rs`) wipes it when it is freed.
fn unpack(plain: &[u8]) -> Result<Body> {
    let unreadable = || corrupt("The vault's contents are not readable.");
    let len_bytes: [u8; 4] = plain
        .get(..4)
        .and_then(|b| b.try_into().ok())
        .ok_or_else(unreadable)?;
    let len = u32::from_le_bytes(len_bytes) as usize;
    let json = plain.get(4..4 + len).ok_or_else(unreadable)?;
    // The parser's own message can quote the input, which here is a value.
    // The body is authenticated, so JSON of the wrong shape (an unknown
    // field, say) was written by another version, not damaged: refused, so
    // a save here can never drop what this build does not know.
    serde_json::from_slice(json).map_err(|err| {
        if err.is_data() {
            corrupt(
                "The vault holds data this version of Salted does not know, perhaps saved by a newer version, so it was not opened. Update Salted.",
            )
        } else {
            unreadable()
        }
    })
}

fn upsert(entries: &mut Vec<Entry>, project: &str, key: &str, value: &str, at: u64) -> ChangeKind {
    let existing = entries
        .iter_mut()
        .find(|entry| names::same(&entry.project, project) && names::same(&entry.key, key));
    match existing {
        Some(entry) => {
            entry.value.zeroize();
            entry.value = value.into();
            entry.key = key.into();
            // Strictly later, so a second window sees a change made in the same second.
            entry.updated = at.max(entry.updated.saturating_add(1));
            ChangeKind::Replaced
        }
        None => {
            entries.push(Entry {
                project: project.into(),
                key: key.into(),
                value: value.into(),
                updated: at,
            });
            ChangeKind::Added
        }
    }
}

#[cfg(test)]
mod tests;
