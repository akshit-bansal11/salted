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
    store::{History, Store, read_capped},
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
        let file = VaultFile::parse(&read_capped(backup)?)?;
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

    /// Asks for the master password again, before an action that takes a
    /// copy away or cannot be undone. A wrong one counts toward the lockout.
    /// Needs no session: the caller checks that one is open, and need not
    /// hold its own state while Argon2 runs.
    pub fn verify_master(&self, master: &str) -> Result<()> {
        self.locked(|store| {
            lockout::check(store.dir())?;
            let file = store.read()?;
            let slot = file
                .slot(SlotKind::Password)
                .ok_or_else(|| corrupt("The vault has no password slot."))?;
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

impl Session {
    pub fn store(&self) -> &Store {
        &self.store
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
            entry.updated = at;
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
mod tests {
    use std::fs;

    use proptest::prelude::*;

    use super::*;

    const MASTER: &str = "correct horse battery staple";
    const OTHER: &str = "a different long passphrase";

    fn store() -> (tempfile::TempDir, Store) {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::at(dir.path());
        (dir, store)
    }

    fn body_with(entries: &[(&str, &str, &str)]) -> Body {
        Body {
            entries: entries
                .iter()
                .map(|(project, key, value)| Entry {
                    project: (*project).into(),
                    key: (*key).into(),
                    value: (*value).into(),
                    updated: 1,
                })
                .collect(),
            notes: Vec::new(),
        }
    }

    #[test]
    fn create_put_lock_unlock_keeps_the_value() {
        let (_dir, store) = store();
        store.create(MASTER, false).unwrap();
        let mut session = store.unlock(MASTER).unwrap().0;
        session.put("web", "API_KEY", "sk-live-1").unwrap();
        drop(session);

        let session = store.unlock(MASTER).unwrap().0;

        assert_eq!(session.get("WEB", "api_key").unwrap().value, "sk-live-1");
    }

    #[test]
    fn a_wrong_password_counts_toward_the_lockout() {
        let (_dir, store) = store();
        store.create(MASTER, false).unwrap();

        let wrong = store.unlock(OTHER);

        assert!(matches!(
            wrong,
            Err(Error::WrongPassword {
                attempts_left: 9,
                ..
            })
        ));
        let Err(Error::WrongPassword { wait, .. }) = wrong else {
            unreachable!("checked just above");
        };
        // Even the right password waits out the backoff.
        assert!(matches!(store.unlock(MASTER), Err(Error::LockedOut { .. })));
        std::thread::sleep(wait);
        assert!(store.unlock(MASTER).is_ok());
    }

    /// The same password, with "é" composed (NFC) and decomposed (NFD).
    const ACCENT_NFC: &str = "caf\u{e9} velvet otter plumbing";
    const ACCENT_NFD: &str = "cafe\u{301} velvet otter plumbing";

    #[test]
    fn an_nfd_password_unlocks_a_vault_made_with_its_nfc_form() {
        let (_dir, store) = store();
        store.create(ACCENT_NFC, false).unwrap();

        assert!(store.unlock(ACCENT_NFD).is_ok());
        assert!(store.verify_master(ACCENT_NFD).is_ok());
    }

    /// 1,200 characters as typed (decomposed accents), 600 in NFC: within
    /// the 1,024 limit in the form the key is derived from, so the live
    /// check and the save agree.
    #[test]
    fn a_new_master_is_checked_in_the_form_its_key_comes_from() {
        let nfd = "e\u{301}a\u{301}".repeat(300);
        assert!(nfd.chars().count() > 1024);

        assert!(check_new_master(&nfd).is_ok());
        assert!(password::check_new("master", &nfd).is_err());
        // And a vault made with it opens with it, as typed.
        let (_dir, store) = store();
        store.create(&nfd, false).unwrap();
        assert!(store.unlock(&nfd).is_ok());
    }

    /// The re-ask needs no session: another `Store` on the same folder
    /// checks the password, and a wrong one counts toward the lockout.
    #[test]
    fn the_master_password_is_verified_without_a_session() {
        let (dir, store) = store();
        store.create(MASTER, false).unwrap();
        let other = Store::at(dir.path());

        assert!(other.verify_master(MASTER).is_ok());
        assert!(matches!(
            other.verify_master(OTHER),
            Err(Error::WrongPassword {
                attempts_left: 9,
                ..
            })
        ));
    }

    #[test]
    fn a_vault_keyed_with_raw_nfd_bytes_opens_and_is_rewrapped_under_nfc() {
        let (_dir, store) = store();
        // A vault from before normalization: keyed with the bytes as typed.
        let salt: [u8; SALT_LEN] = crypto::random();
        let raw = crypto::derive_key(ACCENT_NFD.as_bytes(), &salt, KdfParams::DEFAULT).unwrap();
        let body = body_with(&[("web", "K", "v")]);
        let (file, _, _) = seal_new(KdfParams::DEFAULT, &raw, salt, &body, false).unwrap();
        let write = |store: &Store| write_slots(store, &file, History::Keep, &raw, None);
        store.locked(write).unwrap();

        let mut session = store.unlock(ACCENT_NFD).unwrap().0;

        assert_eq!(session.get("web", "K").unwrap().value, "v");
        let file = store.read().unwrap();
        let slot = file.slot(SlotKind::Password).unwrap();
        let nfc_kek = crypto::derive_key(ACCENT_NFC.as_bytes(), &slot.salt, file.kdf).unwrap();
        assert!(unwrap_slot(&file, slot, &nfc_kek).unwrap().is_some());
        // The session follows the rewrapped file.
        session.put("web", "K2", "v2").unwrap();
        assert!(store.unlock(ACCENT_NFC).is_ok());
    }

    #[test]
    fn a_wrong_password_not_in_nfc_counts_one_failed_attempt() {
        let (_dir, store) = store();
        store.create(MASTER, false).unwrap();

        // Not NFC, so both the NFC form and the raw bytes are tried.
        let wrong = store.unlock(ACCENT_NFD);

        assert!(matches!(
            wrong,
            Err(Error::WrongPassword {
                attempts_left: 9,
                ..
            })
        ));
    }

    #[test]
    fn the_file_never_holds_a_value_in_the_clear() {
        let (_dir, store) = store();
        store.create(MASTER, false).unwrap();
        let mut session = store.unlock(MASTER).unwrap().0;
        session
            .put("web", "TOKEN", "plain-text-marker-123")
            .unwrap();

        let bytes = fs::read(store.vault_path()).unwrap();

        assert!(!bytes.windows(21).any(|w| w == b"plain-text-marker-123"));
        assert!(!bytes.windows(5).any(|w| w == b"TOKEN"));
    }

    #[test]
    fn every_flipped_byte_of_the_file_stops_it_opening() {
        let (_dir, store) = store();
        store.create(MASTER, true).unwrap();
        let session = store.unlock(MASTER).unwrap().0;
        let good = fs::read(store.vault_path()).unwrap();

        assert_eq!(VaultFile::parse(&good).unwrap().version, Version::V2);
        assert_every_flip_fails(&good, &session.kek);
    }

    #[test]
    fn every_flipped_byte_of_a_v1_file_stops_it_opening() {
        let (v1, _) = v1_file(MASTER, &body_with(&[("web", "A", "1")]), true);
        let good = v1.encode();
        let slot = v1.slot(SlotKind::Password).unwrap();
        let kek = crypto::derive_key(MASTER.as_bytes(), &slot.salt, v1.kdf).unwrap();

        assert_every_flip_fails(&good, &kek);
    }

    /// One derivation, then every byte of the file flipped in turn: none may
    /// open both the password slot and the body.
    fn assert_every_flip_fails(good: &[u8], kek: &Key) {
        let parsed = VaultFile::parse(good).unwrap();
        let slot = parsed.slot(SlotKind::Password).unwrap();
        let dek = unwrap_slot(&parsed, slot, kek).unwrap().unwrap();
        assert!(
            open_body(&parsed, &dek).is_ok(),
            "the unmodified file opens"
        );
        for index in 0..good.len() {
            let mut bad = good.to_vec();
            bad[index] ^= 0x01;
            let Ok(parsed) = VaultFile::parse(&bad) else {
                continue;
            };
            let opened = parsed
                .slot(SlotKind::Password)
                .and_then(|slot| unwrap_slot(&parsed, slot, kek).ok().flatten())
                .and_then(|dek| open_body(&parsed, &dek).ok());
            assert!(
                opened.is_none(),
                "flipping byte {index} still opened the vault"
            );
        }
    }

    /// The format v1 writer of 1.0's pre-releases, kept only to make
    /// fixtures: XChaCha20-Poly1305, Argon2id 128 MiB, t=3, p=1. Returns the
    /// file and, with `recovery`, its recovery key.
    fn v1_file(master: &str, body: &Body, recovery: bool) -> (VaultFile, Option<RecoveryKey>) {
        let kdf = KdfParams {
            m_kib: 128 * 1024,
            t: 3,
            p: 1,
        };
        let dek = crypto::new_key();
        let slot = |kind: SlotKind, secret: &[u8]| {
            let salt: [u8; SALT_LEN] = crypto::random();
            let kek = crypto::derive_key(secret, &salt, kdf).unwrap();
            let aad = slot_aad(Version::V1, kdf, kind, &salt);
            let (params, ct) = crypto::seal_v1(&kek, &dek[..], &aad);
            Slot {
                kind,
                salt,
                params,
                wrapped: ct.try_into().unwrap(),
            }
        };
        let mut slots = vec![slot(SlotKind::Password, master.as_bytes())];
        let mut recovery_key = None;
        if recovery {
            let (secret, text) = crypto::new_recovery_key();
            slots.push(slot(SlotKind::Recovery, &secret[..]));
            recovery_key = Some(text);
        }
        let mut file = VaultFile {
            version: Version::V1,
            kdf,
            slots,
            body_params: Vec::new(),
            body: Vec::new(),
        };
        let (params, ct) = crypto::seal_v1(&dek, &pack(body).unwrap(), &file.prefix());
        file.body_params = params;
        file.body = ct;
        (file, recovery_key)
    }

    fn version_on_disk(path: &Path) -> Version {
        VaultFile::parse(&fs::read(path).unwrap()).unwrap().version
    }

    #[test]
    fn a_v1_vault_opens_and_is_upgraded_with_the_v1_file_kept_as_bak() {
        let (dir, store) = store();
        let (v1, _) = v1_file(MASTER, &body_with(&[("web", "A", "old value")]), false);
        fs::write(store.vault_path(), v1.encode()).unwrap();

        let (session, recovery_key) = store.unlock(MASTER).unwrap();

        assert_eq!(session.get("web", "A").unwrap().value, "old value");
        assert!(recovery_key.is_none());
        let upgraded = store.locked(Store::read).unwrap();
        assert_eq!(upgraded.version, Version::V2);
        assert_eq!(upgraded.kdf, KdfParams::DEFAULT);
        assert_eq!(
            fs::read(dir.path().join("vault.salted.bak")).unwrap(),
            v1.encode()
        );
        drop(session);
        let (mut again, none) = store.unlock(MASTER).unwrap();
        assert!(none.is_none());
        again.put("web", "B", "new").unwrap();
        assert_eq!(version_on_disk(&store.vault_path()), Version::V2);
        assert_eq!(store.unlock(MASTER).unwrap().0.entries().len(), 2);
    }

    #[test]
    fn upgrading_a_v1_vault_with_a_recovery_key_issues_a_new_one() {
        let (dir, store) = store();
        let (v1, old_key) = v1_file(MASTER, &body_with(&[("web", "A", "1")]), true);
        let old_key = old_key.unwrap();
        fs::write(store.vault_path(), v1.encode()).unwrap();

        let (_, new_key) = store.unlock(MASTER).unwrap();
        let new_key = new_key.unwrap().key;
        // Unconfirmed until the page reports the key typed back.
        assert!(store.recovery_unconfirmed());
        assert!(!store.backup_forget_pending());

        // No file left in the data folder opens with the retired key: the
        // .bak was overwritten with the v2 vault once it read back.
        let secret = crypto::parse_recovery_key(&old_key).unwrap();
        for entry in fs::read_dir(dir.path()).unwrap() {
            let path = entry.unwrap().path();
            let Ok(file) = VaultFile::parse(&fs::read(&path).unwrap()) else {
                continue;
            };
            assert_eq!(file.version, Version::V2, "{}", path.display());
            let slot = file.slot(SlotKind::Recovery).unwrap();
            let rkek = crypto::derive_key(&secret[..], &slot.salt, file.kdf).unwrap();
            assert!(
                unwrap_slot(&file, slot, &rkek).unwrap().is_none(),
                "{} opens with the old recovery key",
                path.display()
            );
        }
        assert_eq!(
            fs::read(dir.path().join("vault.salted.bak")).unwrap(),
            fs::read(store.vault_path()).unwrap()
        );
        let Err(Error::WrongPassword { wait, .. }) = store.recover(&old_key, OTHER) else {
            panic!("the retired recovery key was not refused");
        };
        // The next attempt is taken once the backoff is over.
        std::thread::sleep(wait);
        // The new key opens the upgraded vault.
        let (session, _) = store.recover(&new_key, OTHER).unwrap();
        // Recovery issued another key: unconfirmed until it is typed back.
        assert!(store.recovery_unconfirmed());
        assert_eq!(session.get("web", "A").unwrap().value, "1");
    }

    #[test]
    fn a_wrong_password_on_a_v1_vault_fails_and_leaves_it_untouched() {
        let (_dir, store) = store();
        let (v1, _) = v1_file(MASTER, &Body::default(), false);
        fs::write(store.vault_path(), v1.encode()).unwrap();

        assert!(matches!(
            store.unlock(OTHER),
            Err(Error::WrongPassword { .. })
        ));
        assert_eq!(fs::read(store.vault_path()).unwrap(), v1.encode());
    }

    #[test]
    fn a_v1_vault_opens_with_its_recovery_key_and_is_written_as_v2() {
        let (_dir, store) = store();
        let (v1, key) = v1_file(MASTER, &body_with(&[("web", "A", "1")]), true);
        fs::write(store.vault_path(), v1.encode()).unwrap();

        let (session, _) = store.recover(&key.unwrap(), OTHER).unwrap();

        assert_eq!(session.get("web", "A").unwrap().value, "1");
        assert_eq!(version_on_disk(&store.vault_path()), Version::V2);
    }

    #[test]
    fn a_v1_backup_restores_as_v2_and_exports_as_v2() {
        let (dir, _) = store();
        let (v1, _) = v1_file(MASTER, &body_with(&[("web", "A", "1")]), true);
        let backup = dir.path().join("old-backup.salted");
        fs::write(&backup, v1.encode()).unwrap();

        let other = tempfile::tempdir().unwrap();
        let store = Store::at(other.path());
        let restored = store.restore(&backup, MASTER).unwrap();
        let (mut restored, recovery) = (restored.session, restored.recovery);

        assert_eq!(restored.get("web", "A").unwrap().value, "1");
        assert!(recovery.is_some());
        assert_eq!(version_on_disk(&store.vault_path()), Version::V2);
        let exported = dir.path().join("export.salted");
        restored.export(&exported).unwrap();
        let exported = VaultFile::parse(&fs::read(&exported).unwrap()).unwrap();
        assert_eq!(exported.version, Version::V2);
        assert_eq!(exported.kdf, KdfParams::DEFAULT);
    }

    /// Downgrade: a v2 vault with its version field set to 1 never opens.
    #[test]
    fn a_v2_vault_relabelled_as_v1_does_not_open() {
        let (_dir, store) = store();
        store.create(MASTER, true).unwrap();
        let mut bytes = fs::read(store.vault_path()).unwrap();
        bytes[8..10].copy_from_slice(&1u16.to_le_bytes());
        fs::write(store.vault_path(), &bytes).unwrap();

        assert!(store.unlock(MASTER).is_err());
        assert_eq!(fs::read(store.vault_path()).unwrap(), bytes);
    }

    #[test]
    fn a_truncated_vault_does_not_open() {
        let (_dir, store) = store();
        store.create(MASTER, false).unwrap();
        let good = fs::read(store.vault_path()).unwrap();

        for len in [0, 8, 22, 23, good.len() / 2, good.len() - 1] {
            fs::write(store.vault_path(), &good[..len]).unwrap();
            assert!(
                matches!(store.unlock(MASTER), Err(Error::Corrupt(_))),
                "cut to {len} bytes"
            );
        }
    }

    /// Passwords of `tests/fixtures/v1.salted` (made at d52e2d1 by
    /// `.github/workflows/fixtures.yml`) and of `v2-golden.salted`.
    const V1_MASTER: &str = "fixture-password-not-secret-1";
    const GOLDEN_MASTER: &str = "golden-password-not-secret-2";

    fn fixture(name: &str) -> std::path::PathBuf {
        Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("tests/fixtures")
            .join(name)
    }

    fn golden_body() -> Body {
        body_with(&[("web", "GOLDEN_KEY", "golden value")])
    }

    /// Format v2 byte for byte, written with the deterministic test RNG: the
    /// writer is checked against a file, not against its own reader. A missing
    /// file fails the test, unless
    /// `SALTED_WRITE_GOLDEN=1`, which writes it (the fixtures workflow does).
    #[test]
    fn format_v2_matches_the_golden_file() {
        crypto::test_rng::start();
        let (kek, salt) = password_key(GOLDEN_MASTER, KdfParams::DEFAULT).unwrap();
        let made = seal_new(KdfParams::DEFAULT, &kek, salt, &golden_body(), true);
        crypto::test_rng::stop();
        let (file, _, recovery_key) = made.unwrap();
        let bytes = file.encode();
        let path = fixture("v2-golden.salted");

        match fs::read(&path) {
            Ok(golden) => assert!(
                bytes == golden,
                "format v2 output differs from {}",
                path.display()
            ),
            Err(_) if std::env::var_os("SALTED_WRITE_GOLDEN").is_some_and(|v| v == "1") => {
                fs::create_dir_all(path.parent().unwrap()).unwrap();
                fs::write(&path, &bytes).unwrap();
                fs::write(
                    fixture("v2-golden-recovery-key.txt"),
                    recovery_key.unwrap().key.as_bytes(),
                )
                .unwrap();
            }
            Err(err) => panic!(
                "{} is missing ({err}); the fixtures workflow writes it",
                path.display()
            ),
        }
    }

    /// Reads a committed fixture into a fresh data folder as its vault.
    fn store_with_fixture(name: &str) -> (tempfile::TempDir, Store) {
        let (dir, store) = store();
        fs::write(store.vault_path(), fs::read(fixture(name)).unwrap()).unwrap();
        (dir, store)
    }

    fn fixture_text(name: &str) -> String {
        fs::read_to_string(fixture(name)).unwrap().trim().to_owned()
    }

    // The four tests below read the fixtures the fixtures workflow made
    // (CI run 47637935186): v1 from the d52e2d1 writer, v2 the golden file.

    #[test]
    fn the_v1_fixture_opens_with_its_password_and_upgrades() {
        let (dir, store) = store_with_fixture("v1.salted");
        let v1 = fs::read(store.vault_path()).unwrap();

        let (session, new_key) = store.unlock(V1_MASTER).unwrap();

        assert_eq!(
            session.get("web", "FIXTURE_KEY").unwrap().value,
            "fixture value"
        );
        assert!(new_key.is_some(), "the fixture has a recovery slot");
        assert_eq!(version_on_disk(&store.vault_path()), Version::V2);
        assert_ne!(fs::read(dir.path().join("vault.salted.bak")).unwrap(), v1);
    }

    #[test]
    fn the_v1_fixture_opens_with_its_recovery_key() {
        let (_dir, store) = store_with_fixture("v1.salted");

        let (session, _) = store
            .recover(&fixture_text("v1-recovery-key.txt"), OTHER)
            .unwrap();

        assert_eq!(
            session.get("web", "FIXTURE_KEY").unwrap().value,
            "fixture value"
        );
        assert_eq!(version_on_disk(&store.vault_path()), Version::V2);
    }

    #[test]
    fn the_v2_golden_file_opens_with_its_password() {
        let (_dir, store) = store_with_fixture("v2-golden.salted");

        let (session, new_key) = store.unlock(GOLDEN_MASTER).unwrap();

        assert_eq!(
            session.get("web", "GOLDEN_KEY").unwrap().value,
            "golden value"
        );
        assert!(new_key.is_none());
    }

    #[test]
    fn the_v2_golden_file_opens_with_its_recovery_key() {
        let (_dir, store) = store_with_fixture("v2-golden.salted");

        let (session, _) = store
            .recover(&fixture_text("v2-golden-recovery-key.txt"), OTHER)
            .unwrap();

        assert_eq!(
            session.get("web", "GOLDEN_KEY").unwrap().value,
            "golden value"
        );
    }

    #[test]
    fn a_session_whose_file_is_put_back_to_v1_goes_stale() {
        let (_dir, store) = store();
        store.create(MASTER, false).unwrap();
        let (mut session, _) = store.unlock(MASTER).unwrap();
        let (v1, _) = v1_file(MASTER, &Body::default(), false);
        fs::write(store.vault_path(), v1.encode()).unwrap();

        assert!(matches!(session.put("web", "A", "x"), Err(Error::Stale)));
        assert_eq!(fs::read(store.vault_path()).unwrap(), v1.encode());
    }

    /// The key-encryption key is fixed here, not derived: a real password
    /// would derive a different key at the lowered cost and fail for that
    /// reason alone. With the same key, only the AAD can catch the edit.
    #[test]
    fn a_header_with_a_weaker_but_legal_cost_does_not_open() {
        let kek: Key = Zeroizing::new([0x42; KEY_LEN]);
        let (file, _, _) = seal_new(
            KdfParams::DEFAULT,
            &kek,
            [1; SALT_LEN],
            &body_with(&[("web", "A", "1")]),
            false,
        )
        .unwrap();
        let slot = file.slot(SlotKind::Password).unwrap();
        assert!(unwrap_slot(&file, slot, &kek).unwrap().is_some());

        let mut bytes = file.encode();
        // 256 MiB → 64 MiB: still inside the bounds, so only the AAD catches it.
        bytes[10..14].copy_from_slice(&(64u32 * 1024).to_le_bytes());
        let weakened = VaultFile::parse(&bytes).unwrap();
        let slot = weakened.slot(SlotKind::Password).unwrap();

        assert!(unwrap_slot(&weakened, slot, &kek).unwrap().is_none());
    }

    #[test]
    fn recovery_opens_and_issues_a_new_key_the_old_one_stops_working() {
        let (_dir, store) = store();
        let first = store.create(MASTER, true).unwrap().recovery.unwrap().key;

        let second = store.recover(&first, OTHER).unwrap().1.key;

        assert!(store.unlock(OTHER).is_ok());
        let Err(Error::WrongPassword { wait, .. }) = store.recover(&first, MASTER) else {
            panic!("the used recovery key was not refused");
        };
        std::thread::sleep(wait);
        assert!(store.recover(&second, MASTER).is_ok());
    }

    #[test]
    fn changing_the_password_leaves_an_old_copy_opening_only_the_old_contents() {
        let (_dir, store) = store();
        store.create(MASTER, false).unwrap();
        let mut session = store.unlock(MASTER).unwrap().0;
        session.put("web", "A", "old").unwrap();
        let out = tempfile::tempdir().unwrap();
        let old_copy = out.path().join("old.salted");
        session.export(&old_copy).unwrap();

        session.change_master(OTHER).unwrap();
        session.put("web", "A", "new").unwrap();

        assert!(matches!(
            store.unlock(MASTER),
            Err(Error::WrongPassword { .. })
        ));
        let old = VaultFile::parse(&fs::read(&old_copy).unwrap()).unwrap();
        let slot = old.slot(SlotKind::Password).unwrap();
        let kek = crypto::derive_key(MASTER.as_bytes(), &slot.salt, old.kdf).unwrap();
        let dek = unwrap_slot(&old, slot, &kek).unwrap().unwrap();
        assert_eq!(open_body(&old, &dek).unwrap().entries[0].value, "old");
    }

    #[test]
    fn another_window_changing_the_password_makes_this_session_stale() {
        let (_dir, store) = store();
        store.create(MASTER, false).unwrap();
        let mut first = store.unlock(MASTER).unwrap().0;
        let mut second = store.unlock(MASTER).unwrap().0;

        second.change_master(OTHER).unwrap();

        assert!(matches!(first.put("web", "A", "x"), Err(Error::Stale)));
    }

    /// Two sessions, each on its own thread, released at once by a barrier,
    /// save at the same moment: the file lock makes one wait for the other.
    #[test]
    fn two_windows_saving_at_once_merge_instead_of_overwriting() {
        let (_dir, store) = store();
        store.create(MASTER, false).unwrap();
        let barrier = std::sync::Barrier::new(2);

        std::thread::scope(|scope| {
            for key in ["A", "B"] {
                let mut session = store.unlock(MASTER).unwrap().0;
                let barrier = &barrier;
                scope.spawn(move || {
                    barrier.wait();
                    session.put("web", key, "1").unwrap();
                });
            }
        });

        let session = store.unlock(MASTER).unwrap().0;
        assert_eq!(session.entries().len(), 2);
    }

    #[test]
    fn export_then_restore_on_an_empty_folder() {
        let (_dir, store) = store();
        store.create(MASTER, true).unwrap();
        let mut session = store.unlock(MASTER).unwrap().0;
        session.put("web", "A", "1").unwrap();
        let out = tempfile::tempdir().unwrap();
        let backup = out.path().join("backup.salted");
        session.export(&backup).unwrap();

        let other_dir = tempfile::tempdir().unwrap();
        let restored = Store::at(other_dir.path())
            .restore(&backup, MASTER)
            .unwrap();

        assert_eq!(restored.session.get("web", "A").unwrap().value, "1");
        assert!(restored.recovery.is_some());
        assert!(matches!(
            store.restore(&backup, MASTER),
            Err(Error::VaultExists)
        ));
    }

    #[test]
    fn deleting_and_truncating_rewrite_the_bak_file() {
        let (dir, store) = store();
        store.create(MASTER, false).unwrap();
        let mut session = store.unlock(MASTER).unwrap().0;
        session.put("web", "A", "1").unwrap();
        session.put("web", "B", "2").unwrap();

        session.delete_key("web", "a").unwrap();
        assert_eq!(
            fs::read(dir.path().join("vault.salted.bak")).unwrap(),
            fs::read(store.vault_path()).unwrap()
        );
        assert_eq!(session.truncate().unwrap(), 1);
        assert!(session.entries().is_empty());
    }

    #[test]
    fn projects_count_entries_with_default_first() {
        let (_dir, store) = store();
        store.create(MASTER, false).unwrap();
        let mut session = store.unlock(MASTER).unwrap().0;
        session.put("zeta", "A", "1").unwrap();
        session.put("default", "B", "2").unwrap();
        session.put("alpha", "C", "3").unwrap();
        session.put("Alpha", "D", "4").unwrap();

        assert_eq!(
            session.projects(),
            vec![
                (String::from("default"), 1),
                (String::from("alpha"), 2),
                (String::from("zeta"), 1)
            ]
        );
    }

    fn orphans_in(dir: &Path) -> Vec<std::path::PathBuf> {
        fs::read_dir(dir)
            .unwrap()
            .map(|entry| entry.unwrap().path())
            .filter(|path| path.to_string_lossy().contains("vault.salted.bak.orphan-"))
            .collect()
    }

    /// The vault is gone but its `.bak` is not: a new vault and two saves
    /// (the second copies the vault over `.bak`) leave the old `.bak` intact.
    #[test]
    fn an_orphaned_backup_survives_create_and_save() {
        let (dir, store) = store();
        fs::write(dir.path().join("vault.salted.bak"), b"the only copy left").unwrap();

        let created = store.create(MASTER, false).unwrap();
        let mut session = created.session;
        session.put("web", "A", "1").unwrap();
        session.put("web", "A", "2").unwrap();

        let kept = created.kept_backup.unwrap();
        assert_eq!(orphans_in(dir.path()), std::slice::from_ref(&kept));
        assert_eq!(fs::read(&kept).unwrap(), b"the only copy left");
    }

    #[test]
    fn restore_keeps_an_orphaned_backup_aside() {
        let (_dir, store) = store();
        store.create(MASTER, false).unwrap();
        let out = tempfile::tempdir().unwrap();
        let backup = out.path().join("backup.salted");
        store.unlock(MASTER).unwrap().0.export(&backup).unwrap();
        let other = tempfile::tempdir().unwrap();
        fs::write(other.path().join("vault.salted.bak"), b"the only copy left").unwrap();

        let mut restored = Store::at(other.path())
            .restore(&backup, MASTER)
            .unwrap()
            .session;
        restored.put("web", "A", "1").unwrap();
        restored.put("web", "A", "2").unwrap();

        let kept = orphans_in(other.path());
        assert_eq!(kept.len(), 1);
        assert_eq!(fs::read(&kept[0]).unwrap(), b"the only copy left");
    }

    #[test]
    fn create_while_locked_out_returns_the_open_vault_and_its_key() {
        let (dir, store) = store();
        let until = lockout::now() + 600;
        fs::write(
            dir.path().join(lockout::FILE),
            format!(r#"{{"fails":0,"until":{until}}}"#),
        )
        .unwrap();
        assert!(store.lockout_remaining().is_some());

        let created = store.create(MASTER, true).unwrap();

        assert!(created.recovery.is_some());
        assert!(created.session.entries().is_empty());
        assert!(store.lockout_remaining().is_none());
        assert!(store.unlock(MASTER).is_ok());
    }

    #[test]
    fn create_clears_flags_left_by_a_vault_that_is_gone() {
        let (dir, store) = store();
        fs::write(dir.path().join("vault.salted.bak-pending-delete"), b"").unwrap();
        fs::write(dir.path().join("vault.salted.recovery-unconfirmed"), b"").unwrap();

        store.create(MASTER, false).unwrap();

        assert!(!store.backup_forget_pending());
        assert!(!store.recovery_unconfirmed());
    }

    /// A write that fails after `apply` changed the body (here: a folder
    /// where a deletion's forget flag goes) leaves the session serving what
    /// is saved.
    #[test]
    fn a_failed_save_does_not_change_what_the_session_serves() {
        let (dir, store) = store();
        let mut session = store.create(MASTER, false).unwrap().session;
        session.put("web", "A", "saved").unwrap();
        fs::create_dir(dir.path().join("vault.salted.bak-pending-delete")).unwrap();

        assert!(session.delete_key("web", "A").is_err());
        assert!(session.delete_project("web").is_err());
        assert!(session.truncate().is_err());

        assert_eq!(session.get("web", "A").unwrap().value, "saved");
        assert_eq!(session.entries().len(), 1);
    }

    /// Each one sets the flag, naming its own key, before its write; only
    /// `confirm_recovery` with that key's token (or removing the slot)
    /// clears it.
    #[test]
    fn every_operation_that_issues_a_recovery_key_marks_it_unconfirmed() {
        let (_dir, store) = store();
        let created = store.create(MASTER, true).unwrap();
        let mut session = created.session;
        assert!(store.recovery_unconfirmed(), "create");
        assert!(
            store
                .confirm_recovery(&created.recovery.unwrap().token)
                .unwrap()
        );
        assert!(!store.recovery_unconfirmed());

        let changed = session.change_master(OTHER).unwrap().unwrap();
        assert!(store.recovery_unconfirmed(), "change_master");
        assert!(store.confirm_recovery(&changed.token).unwrap());

        let set = session.set_recovery(true).unwrap().unwrap();
        assert!(store.recovery_unconfirmed(), "set_recovery(true)");
        assert!(store.confirm_recovery(&set.token).unwrap());

        let (mut session, recovered) = store.recover(&set.key, MASTER).unwrap();
        assert!(store.recovery_unconfirmed(), "recover");
        assert!(
            !store.confirm_recovery(&set.token).unwrap(),
            "a retired key"
        );
        assert!(store.recovery_unconfirmed());
        assert_ne!(recovered.token, set.token);

        session.set_recovery(false).unwrap();
        assert!(!store.recovery_unconfirmed(), "set_recovery(false)");
    }

    #[test]
    fn restore_with_a_recovery_key_marks_it_unconfirmed() {
        let (_dir, store) = store();
        let token = store.create(MASTER, true).unwrap().recovery.unwrap().token;
        store.confirm_recovery(&token).unwrap();
        let out = tempfile::tempdir().unwrap();
        let backup = out.path().join("backup.salted");
        store.unlock(MASTER).unwrap().0.export(&backup).unwrap();
        let other = Store::at(out.path().join("restored"));

        let issued = other.restore(&backup, MASTER).unwrap().recovery.unwrap();

        assert!(other.recovery_unconfirmed());
        assert!(other.confirm_recovery(&issued.token).unwrap());
        assert!(!other.recovery_unconfirmed());
    }

    /// A write of a newly issued recovery key that fails (here: a folder
    /// where the vault goes, so the rename fails) puts the flag back as it
    /// was: the previous key's token, or no flag at all.
    #[test]
    fn a_failed_write_of_an_issued_key_puts_the_previous_flag_back() {
        let (_dir, store) = store();
        fs::create_dir(store.vault_path()).unwrap();
        let (kek, salt) = password_key(MASTER, KdfParams::DEFAULT).unwrap();
        let (file, _, issued) =
            seal_new(KdfParams::DEFAULT, &kek, salt, &Body::default(), true).unwrap();
        let issued = issued.unwrap();
        let write = |store: &Store| write_slots(store, &file, History::Keep, &kek, Some(&issued));

        store.mark_recovery_unconfirmed("older").unwrap();
        assert!(store.locked(write).is_err());
        assert_eq!(store.unconfirmed_token().as_deref(), Some("older"));

        store.drop_recovery_flag().unwrap();
        assert!(store.locked(write).is_err());
        assert!(!store.recovery_unconfirmed());
    }

    /// The token is the recovery slot's salt, in hex.
    #[test]
    fn the_token_names_the_recovery_slot_on_disk() {
        let (_dir, store) = store();
        let token = store.create(MASTER, true).unwrap().recovery.unwrap().token;

        let file = store.read().unwrap();
        let slot = file.slot(SlotKind::Recovery).unwrap();
        assert_eq!(token, crate::release::to_hex(&slot.salt));
    }

    #[test]
    fn refresh_reports_a_recovery_key_removed_by_another_window() {
        let (_dir, store) = store();
        let mut first = store.create(MASTER, true).unwrap().session;
        let mut second = store.unlock(MASTER).unwrap().0;
        assert!(first.refresh().unwrap());

        second.set_recovery(false).unwrap();

        assert!(!first.refresh().unwrap());
    }

    /// The JSON goes straight into one buffer of the final size: a buffer
    /// that grew would have been reallocated, leaving freed copies behind.
    #[test]
    fn pack_writes_into_one_buffer_of_the_final_size() {
        let long = "v".repeat(5000);
        let body = body_with(&[
            (
                "web",
                "A",
                "quote \" backslash \\ newline \n accent é key 🔑",
            ),
            ("web", "B", &long),
        ]);

        let packed = pack(&body).unwrap();

        assert_eq!(packed.len() % PAD_TO, 0);
        assert_eq!(packed.capacity(), packed.len());
        assert_eq!(
            unpack(&packed).unwrap().entries[0].value,
            body.entries[0].value
        );
    }

    #[test]
    fn a_body_parse_error_never_quotes_the_contents() {
        let mut plain = 20u32.to_le_bytes().to_vec();
        plain.extend_from_slice(br#"{"entries":"secret"}"#);

        let message = unpack(&plain).err().unwrap().to_string();

        assert!(!message.contains("secret"));
    }

    #[test]
    fn entry_debug_output_hides_the_value() {
        let printed = format!("{:?}", body_with(&[("web", "K", "sk-live-123")]).entries[0]);

        assert!(!printed.contains("sk-live-123"));
    }

    fn open_vault() -> (tempfile::TempDir, Store, Session) {
        let (dir, store) = store();
        let session = store.create(MASTER, false).unwrap().session;
        (dir, store, session)
    }

    fn note_with(text: &str) -> Note {
        Note {
            id: notes::new_id(),
            title: "T".into(),
            text: text.into(),
            created: 1,
            updated: 1,
        }
    }

    #[test]
    fn a_body_saved_before_notes_existed_opens_with_none() {
        let json = br#"{"entries":[{"project":"web","key":"A","value":"1","updated":1}]}"#;
        let mut plain = u32::try_from(json.len()).unwrap().to_le_bytes().to_vec();
        plain.extend_from_slice(json);

        let body = unpack(&plain).unwrap();

        assert_eq!(body.entries.len(), 1);
        assert!(body.notes.is_empty());
    }

    #[test]
    fn a_body_with_a_field_this_build_does_not_know_is_refused() {
        for json in [
            br#"{"entries":[],"future":1}"#.as_slice(),
            br#"{"entries":[{"project":"p","key":"K","value":"v","updated":1,"tag":2}]}"#,
            br#"{"entries":[],"notes":[{"id":"a","title":"T","text":"","created":1,"updated":1,"pinned":true}]}"#,
        ] {
            let mut plain = u32::try_from(json.len()).unwrap().to_le_bytes().to_vec();
            plain.extend_from_slice(json);

            let refused = unpack(&plain).err().unwrap();

            assert!(matches!(refused, Error::Corrupt(_)));
            assert!(refused.to_string().contains("newer version"));
        }
    }

    #[test]
    fn a_body_without_notes_is_written_as_before() {
        let packed = pack(&body_with(&[("web", "A", "1")])).unwrap();
        let len = u32::from_le_bytes(packed[..4].try_into().unwrap()) as usize;
        let json = String::from_utf8_lossy(&packed[4..4 + len]);

        assert!(!json.contains("notes"));
    }

    #[test]
    fn notes_are_padded_like_entries() {
        let mut short = body_with(&[]);
        short.notes.push(note_with("hi"));
        let mut longer = body_with(&[]);
        longer.notes.push(note_with(&"x".repeat(1000)));

        let (a, b) = (pack(&short).unwrap(), pack(&longer).unwrap());

        assert_eq!(a.len() % PAD_TO, 0);
        assert_eq!(a.len(), b.len());
        assert_eq!(unpack(&b).unwrap().notes[0].text, longer.notes[0].text);
    }

    #[test]
    fn a_vault_over_the_file_cap_is_not_sealed() {
        let dek = crypto::new_key();
        let cap = usize::try_from(MAX_FILE_BYTES).unwrap();
        let mut body = body_with(&[]);
        body.notes.push(note_with(&"x".repeat(cap)));
        let slot = wrap(
            KdfParams::DEFAULT,
            SlotKind::Password,
            [1; SALT_LEN],
            &dek,
            &dek,
        );
        let mut file = VaultFile {
            version: Version::V2,
            kdf: KdfParams::DEFAULT,
            slots: vec![slot],
            body_params: Vec::new(),
            body: Vec::new(),
        };

        assert!(matches!(
            reseal(&dek, &body, &mut file),
            Err(Error::TooLarge(_))
        ));
    }

    #[test]
    fn a_note_is_saved_trimmed_and_listed_without_its_text() {
        let (_dir, store, mut session) = open_vault();
        let id = session.create_note("  Wi-Fi ", "pw: hunter2").unwrap();
        drop(session);

        let session = store.unlock(MASTER).unwrap().0;
        let note = session.note(&id).unwrap();

        assert_eq!(note.title, "Wi-Fi");
        assert_eq!(note.text, "pw: hunter2");
        assert_eq!(
            session.notes(),
            [NoteInfo {
                id: id.clone(),
                title: "Wi-Fi".into(),
                updated: note.updated,
                bytes: 11,
            }]
        );
    }

    #[test]
    fn a_note_over_a_limit_is_refused_and_nothing_is_saved() {
        let (_dir, _store, mut session) = open_vault();
        let too_long = "x".repeat(notes::MAX_TEXT_BYTES + 1);

        assert!(matches!(
            session.create_note(" ", "x"),
            Err(Error::InvalidName(_))
        ));
        assert!(matches!(
            session.create_note("T", &too_long),
            Err(Error::TooLarge(_))
        ));
        assert!(session.notes().is_empty());
        let title = "t".repeat(notes::MAX_TITLE_CHARS);
        let full = "x".repeat(notes::MAX_TEXT_BYTES);
        let id = session.create_note(&title, &full).unwrap();
        let updated = session.note(&id).unwrap().updated;
        assert!(matches!(
            session.update_note(&id, "T", &too_long, updated),
            Err(Error::TooLarge(_))
        ));
        assert_eq!(session.note(&id).unwrap().text, full);
    }

    #[test]
    fn an_update_from_a_stale_read_is_a_conflict() {
        let (_dir, _store, mut session) = open_vault();
        let id = session.create_note("T", "").unwrap();
        let read = session.note(&id).unwrap().updated;
        session.update_note(&id, "T", "first", read).unwrap();
        let after = session.note(&id).unwrap().updated;

        let stale = session.update_note(&id, "T", "second", read);

        assert!(after > read);
        assert!(matches!(stale, Err(Error::NoteConflict)));
        assert_eq!(session.note(&id).unwrap().text, "first");
        session.update_note(&id, "T", "second", after).unwrap();
    }

    #[test]
    fn a_missing_note_is_not_found() {
        let (dir, _store, mut session) = open_vault();

        assert!(matches!(session.note("nope"), Err(Error::NoteNotFound)));
        assert!(matches!(
            session.update_note("nope", "T", "", 0),
            Err(Error::NoteNotFound)
        ));
        assert!(matches!(
            session.delete_note("nope"),
            Err(Error::NoteNotFound)
        ));
        assert!(matches!(
            session.export_note("nope", &dir.path().join("out.txt")),
            Err(Error::NoteNotFound)
        ));
    }

    #[test]
    fn search_finds_notes_by_title_or_text() {
        let (_dir, _store, mut session) = open_vault();
        let wifi = session.create_note("Wi-Fi", "hunter2").unwrap();
        let door = session
            .create_note("Door", "code 1234, not the WI-FI")
            .unwrap();

        let mut found = session.search_notes("wi-fi");
        found.sort();
        let mut both = vec![wifi.clone(), door];
        both.sort();

        assert_eq!(found, both);
        assert_eq!(session.search_notes("HUNTER"), [wifi]);
        assert_eq!(session.search_notes("").len(), 2);
    }

    #[test]
    fn editing_a_note_keeps_the_bak_and_deleting_it_rewrites_the_bak() {
        let (dir, store, mut session) = open_vault();
        let id = session.create_note("T", "v1").unwrap();
        let updated = session.note(&id).unwrap().updated;
        let before_edit = fs::read(store.vault_path()).unwrap();
        let bak = dir.path().join("vault.salted.bak");

        session.update_note(&id, "T", "v2", updated).unwrap();
        assert_eq!(fs::read(&bak).unwrap(), before_edit);
        session.delete_note(&id).unwrap();

        assert_eq!(
            fs::read(&bak).unwrap(),
            fs::read(store.vault_path()).unwrap()
        );
        assert!(session.notes().is_empty());
    }

    #[test]
    fn a_note_exports_as_plain_text_but_never_into_the_data_folder() {
        let (dir, _store, mut session) = open_vault();
        let id = session.create_note("T", "line 1\r\nline 2").unwrap();
        let out = tempfile::tempdir().unwrap();
        let dest = out.path().join("T.txt");

        session.export_note(&id, &dest).unwrap();

        assert_eq!(fs::read(&dest).unwrap(), b"line 1\r\nline 2");
        assert_eq!(fs::read_dir(out.path()).unwrap().count(), 1);
        assert!(matches!(
            session.export_note(&id, &dir.path().join("T.txt")),
            Err(Error::Unsupported(_))
        ));
    }

    proptest! {
        #![proptest_config(ProptestConfig::with_cases(64))]

        #[test]
        fn pack_unpack_round_trips_and_pads(entries in proptest::collection::vec(
            ("[a-z]{1,8}", "[A-Z_]{1,12}", ".{0,200}"), 0..30)) {
            let body = Body {
                entries: entries.iter().map(|(p, k, v)| Entry {
                    project: p.clone(), key: k.clone(), value: v.clone(), updated: 7,
                }).collect(),
                notes: Vec::new(),
            };
            let packed = pack(&body).unwrap();
            prop_assert_eq!(packed.len() % PAD_TO, 0);
            let back = unpack(&packed).unwrap();
            prop_assert_eq!(back.entries.len(), body.entries.len());
            for (a, b) in back.entries.iter().zip(body.entries.iter()) {
                prop_assert_eq!(&a.value, &b.value);
            }
        }

        #[test]
        fn reseal_open_round_trips_under_any_data_key(dek in any::<[u8; KEY_LEN]>(),
                                                      value in ".{0,500}") {
            let dek = Zeroizing::new(dek);
            let body = body_with(&[("p", "K", &value)]);
            let mut file = VaultFile {
                version: Version::V2,
                kdf: KdfParams::DEFAULT,
                slots: vec![wrap(KdfParams::DEFAULT, SlotKind::Password, [1; SALT_LEN], &dek, &dek)],
                body_params: Vec::new(),
                body: Vec::new(),
            };
            reseal(&dek, &body, &mut file).unwrap();
            let parsed = VaultFile::parse(&file.encode()).unwrap();
            prop_assert_eq!(&open_body(&parsed, &dek).unwrap().entries[0].value, &value);
        }
    }
}
