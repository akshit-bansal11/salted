//! Salted desktop app: a thin Tauri shell over `salted-core`.
//!
//! The page never sees a key, a password-derived secret or the vault file.
//! It asks for one value at a time (`reveal`), and copying happens here, so a
//! copied value never passes through the page. A watcher thread notices when
//! another window changes the vault and pushes a fresh snapshot.
//!
//! The only secrets the page receives: a value the person asked to see, a
//! generated password (shown before use), and a new recovery key, once.
//!
//! Lock order: the state lock (`AppState`) may be held while a session
//! operation takes the vault's file lock, never the other way round. Work
//! that needs only the store (create, unlock, recover, restore, the master
//! password re-ask) runs without the state lock, so a slow unlock in another
//! window stalls nothing here.

#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod dto;
mod file_dialog;
mod os_events;
mod zeroing_alloc;

use std::{
    fs::File,
    io::{ErrorKind, Read},
    path::{Path, PathBuf},
    sync::{Mutex, MutexGuard},
    thread,
    time::{Duration, Instant, SystemTime},
};

use dto::{Created, Failure, Generated, Imported, Issued, NoteText, Opened, Snapshot, Status};
use file_dialog::Purpose;
use salted_core::{
    ChangeKind, Charsets, Error, FileStamp, MAX_TITLE_CHARS, Session, Store, check_new_master,
    clipboard, generate_password, read_text_file, release,
};
use tauri::{AppHandle, Emitter, Manager, RunEvent, State, WebviewWindow};

/// The vault locks itself after this long without activity in the window.
const IDLE_LOCK: Duration = Duration::from_secs(5 * 60);
/// How often the watcher checks the vault's modified time: one metadata call.
const WATCH_EVERY: Duration = Duration::from_millis(250);
/// How long the timed clipboard clear keeps trying while another program
/// holds the clipboard.
const CLEAR_RETRY_FOR: Duration = Duration::from_secs(3);
/// What the Save dialog suggests for a backup.
const BACKUP_NAME: &str = "salted-backup.salted";
/// A release file larger than this is not one of ours.
const MAX_DOWNLOAD_BYTES: u64 = 1024 * 1024 * 1024;
/// `SHA512SUMS.txt` and its signature are a few KiB.
const MAX_SUMS_BYTES: u64 = 1024 * 1024;
/// The most `copy_text` copies: far past any password or key, and a cap on
/// what the page can make this side encode and hold.
const MAX_COPY_BYTES: usize = 64 * 1024;
/// The most `bounded` lets through: far past 1,024 characters in any form.
const MAX_MASTER_BYTES: usize = 16 * 1024;
const SUMS: &str = "SHA512SUMS.txt";
const SUMS_SIG: &str = "SHA512SUMS.txt.sig";
const NOTHING_TO_SHRED: &str = "Nothing to delete: the imported file is no longer remembered.";
const FROM_DATA_FOLDER: &str =
    "This file is in Salted's own data folder, so it was not imported. Choose a file elsewhere.";

/// The last activity, on two clocks. `Instant` stops while the computer
/// sleeps on Linux and macOS; the wall clock does not, so a resume after a
/// long sleep counts the sleep as idle time.
#[derive(Clone, Copy)]
struct Activity {
    at: Instant,
    wall: SystemTime,
}

impl Activity {
    fn now() -> Self {
        Self {
            at: Instant::now(),
            wall: SystemTime::now(),
        }
    }

    fn idle(&self) -> Duration {
        idle_gap(self.at.elapsed(), self.wall, SystemTime::now())
    }
}

/// The longer of the two clocks' idle times. A wall clock set back reads as
/// no gap, and the monotonic clock still counts.
fn idle_gap(monotonic: Duration, wall_then: SystemTime, wall_now: SystemTime) -> Duration {
    monotonic.max(wall_now.duration_since(wall_then).unwrap_or_default())
}

struct Inner {
    store: Option<Store>,
    /// Why there is no store: no data folder, or the vault could not be
    /// moved from the Saltcellar folder. Empty when there is one.
    problem: String,
    session: Option<Session>,
    /// Whether the open vault has a recovery key. Kept here because asking
    /// the session reads the file under its lock.
    has_recovery: bool,
    /// The vault's modified time, read before this process's last read or
    /// write began. Never later: a change made by another window in between
    /// is then picked up, at the cost of one refresh that changes nothing.
    seen: Option<SystemTime>,
    /// The snapshot the page has, so the watcher does not resend it.
    shown: Option<Snapshot>,
    active: Activity,
    /// Clipboard sequence of our last copy, cleared on exit if unchanged.
    copied: Option<u32>,
    /// A file chosen in a dialog, waiting for its password. Kept here so the
    /// page never hands this side a path to read.
    chosen: Option<PathBuf>,
    /// The file just imported as a note, for `shred_imported`. The page
    /// never sends a path. Cleared on lock, on `forget_imported`, after a
    /// shred and at the next import.
    imported: Option<Pending>,
}

/// A file imported as a note, and what proves it is still that file.
struct Pending {
    path: PathBuf,
    /// Its identity and the hash of the bytes read.
    stamp: FileStamp,
    /// The note made from it, which must still be in the vault.
    note: String,
}

struct AppState(Mutex<Inner>);

impl AppState {
    fn lock(&self) -> MutexGuard<'_, Inner> {
        // A poisoned lock only means a command panicked; the data is intact.
        self.0
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    /// A copy of the store, for work that must not hold the state lock.
    fn store(&self) -> Result<Store, Failure> {
        self.lock().store().cloned()
    }
}

impl Inner {
    fn store(&self) -> Result<&Store, Failure> {
        self.store
            .as_ref()
            .ok_or_else(|| Failure::new("unsupported", self.problem.clone()))
    }

    fn modified(&self) -> Option<SystemTime> {
        self.store.as_ref().and_then(Store::modified)
    }

    fn expired(&self) -> bool {
        self.active.idle() >= IDLE_LOCK
    }

    fn session(&mut self) -> Result<&mut Session, Failure> {
        // Just after a resume the watcher may not have run yet: nothing is
        // served past the idle limit, and the watcher locks within a tick.
        if self.expired() {
            return Err(Failure::locked());
        }
        self.active = Activity::now();
        self.session.as_mut().ok_or_else(Failure::locked)
    }

    /// The open vault as the page sees it, remembered as shown.
    fn snapshot(&mut self) -> Result<Snapshot, Failure> {
        let session = self.session.as_ref().ok_or_else(Failure::locked)?;
        let snapshot = Snapshot::new(session, self.has_recovery);
        self.shown = Some(snapshot.clone());
        Ok(snapshot)
    }

    /// `before` is the vault's modified time read before it was opened.
    fn enter(
        &mut self,
        session: Session,
        has_recovery: bool,
        before: Option<SystemTime>,
    ) -> Snapshot {
        let snapshot = Snapshot::new(&session, has_recovery);
        self.session = Some(session);
        self.has_recovery = has_recovery;
        self.seen = before;
        self.shown = Some(snapshot.clone());
        self.active = Activity::now();
        snapshot
    }

    /// The one way the vault locks (the page's Lock, idle, sleep, screen
    /// lock, stale, missing, exit): the session goes, and with it the
    /// remembered import. Returns whether it was open.
    fn lock_vault(&mut self) -> bool {
        self.imported = None;
        self.session.take().is_some()
    }

    /// The chosen file stays chosen until its password works, so a typo does
    /// not send the person back to the file dialog.
    fn chosen(&self) -> Result<PathBuf, Failure> {
        self.chosen
            .clone()
            .ok_or_else(|| Failure::io("Choose a file first."))
    }
}

/// The backoff after a wrong password or recovery key is served before
/// answering, after the state lock is dropped, so the window stays responsive.
/// Called only on the blocking pool (`blocking`).
fn served<T>(result: Result<T, Failure>) -> Result<T, Failure> {
    if let Err(Failure { wait_ms, .. }) = &result {
        thread::sleep(Duration::from_millis(*wait_ms));
    }
    result
}

/// Runs `work` on the blocking pool, never on an async worker: it may derive
/// a key (seconds of Argon2), wait for a file dialog, or serve a backoff.
async fn blocking<T: Send + 'static>(
    app: AppHandle,
    work: impl FnOnce(&AppState) -> Result<T, Failure> + Send + 'static,
) -> Result<T, Failure> {
    tauri::async_runtime::spawn_blocking(move || served(work(app.state::<AppState>().inner())))
        .await
        .map_err(|err| Failure::io(err.to_string()))?
}

/// Refuses a master password of absurd size before any work: no NFC pass or
/// Argon2 run on whatever the page sends. Loose on purpose: a password set
/// within the 1,024-character rule (counted in NFC by `check_new_master`)
/// may be longer as typed, and must still open its vault.
fn bounded(master: &str) -> Result<(), Failure> {
    if master.len() > MAX_MASTER_BYTES {
        return Err(Failure::new(
            "too-large",
            format!(
                "A master password is at most {} KiB.",
                MAX_MASTER_BYTES / 1024
            ),
        ));
    }
    Ok(())
}

/// Asks for the master password again before anything that adds a way in,
/// takes a copy away, or cannot be undone. Only while unlocked; the state
/// lock is released before Argon2 runs, so a lock on sleep or screen lock
/// (`lock_now`) never waits for it.
fn verified(state: &AppState, master: &str) -> Result<(), Failure> {
    bounded(master)?;
    let store = {
        let mut inner = state.lock();
        inner.session()?;
        inner.store()?.clone()
    };
    Ok(store.verify_master(master)?)
}

/// Runs `work` on the main thread, where native dialogs belong (macOS allows
/// them nowhere else), and waits for it.
#[cfg(not(target_os = "linux"))]
fn on_main_thread<T: Send + 'static>(
    app: &AppHandle,
    work: impl FnOnce() -> T + Send + 'static,
) -> Result<T, Failure> {
    let (sender, receiver) = std::sync::mpsc::channel();
    app.run_on_main_thread(move || {
        let _ = sender.send(work());
    })
    .map_err(|err| Failure::io(err.to_string()))?;
    receiver
        .recv()
        .map_err(|_| Failure::io("The file dialog closed without an answer."))
}

/// Shows a file dialog. `None` when cancelled; a dialog that could not open
/// is an error the page shows.
fn dialog(
    app: &AppHandle,
    window: WebviewWindow,
    purpose: Purpose,
    suggested: String,
) -> Result<Option<PathBuf>, Failure> {
    // Linux: rfd's GTK backend shows the dialog on its own GTK thread and
    // blocks the caller until it closes. Called from the main thread, that
    // wait would stop Tauri's event loop, which runs on the same GLib main
    // context, and could deadlock it. So it runs here, on the blocking pool.
    #[cfg(target_os = "linux")]
    let chosen = {
        let _ = app;
        file_dialog::choose(&window, purpose, &suggested)
    };
    #[cfg(not(target_os = "linux"))]
    let chosen = on_main_thread(app, move || {
        file_dialog::choose(&window, purpose, &suggested)
    })?;
    chosen.map_err(|err| Failure::io(format!("Salted could not open the file dialog: {err}")))
}

#[tauri::command(async)]
fn status(state: State<'_, AppState>) -> Status {
    let inner = state.lock();
    match &inner.store {
        Some(store) => Status {
            vault_path: store.vault_path().display().to_string(),
            exists: store.exists(),
            unlocked: inner.session.is_some(),
            lockout_secs: store.lockout_remaining().map_or(0, |left| left.as_secs()),
            recovery: inner.session.is_some() && inner.has_recovery,
            problem: String::new(),
            migrated_from: store
                .migrated_from()
                .map(|path| path.display().to_string())
                .unwrap_or_default(),
            recovery_unconfirmed: store.recovery_unconfirmed(),
            backup_pending: store.backup_forget_pending(),
        },
        None => Status {
            problem: inner.problem.clone(),
            ..Status::default()
        },
    }
}

/// Checks a new password against the policy without deriving anything, so
/// the form can say what is wrong before a slow submit.
#[tauri::command]
fn check_password(password: String) -> Result<(), Failure> {
    bounded(&password)?;
    Ok(check_new_master(&password)?)
}

/// Returned open: no unlock follows, so a lockout left from a vault that is
/// gone cannot drop the new recovery key.
#[tauri::command]
async fn create(app: AppHandle, master: String, recovery: bool) -> Result<Opened, Failure> {
    bounded(&master)?;
    blocking(app, move |state| {
        let store = state.store()?;
        let before = store.modified();
        let created = store.create(&master, recovery)?;
        let snapshot = state.lock().enter(created.session, recovery, before);
        Ok(Opened::new(
            snapshot,
            created.recovery,
            created.kept_backup.as_deref(),
        ))
    })
    .await
}

/// Upgrading a format v1 vault that had a recovery key issues a new one,
/// shown once like any other.
#[tauri::command]
async fn unlock(app: AppHandle, master: String) -> Result<Opened, Failure> {
    bounded(&master)?;
    blocking(app, move |state| {
        let store = state.store()?;
        let before = store.modified();
        let (session, recovery_key) = store.unlock(&master)?;
        let has_recovery = session.has_recovery();
        let upgraded = recovery_key.is_some();
        let snapshot = state.lock().enter(session, has_recovery, before);
        Ok(Opened {
            upgraded,
            ..Opened::new(snapshot, recovery_key, None)
        })
    })
    .await
}

/// Opens the vault with its recovery key and sets a new master password.
#[tauri::command]
async fn recover(
    app: AppHandle,
    recovery_key: String,
    new_master: String,
) -> Result<Opened, Failure> {
    bounded(&new_master)?;
    blocking(app, move |state| {
        let store = state.store()?;
        let before = store.modified();
        let (session, fresh) = store.recover(&recovery_key, &new_master)?;
        let snapshot = state.lock().enter(session, true, before);
        Ok(Opened::new(snapshot, Some(fresh), None))
    })
    .await
}

/// Shows an Open dialog and remembers the file. `purpose` is `backup`.
/// Returns the path to display, or `None` when cancelled.
#[tauri::command]
async fn choose_file(
    app: AppHandle,
    window: WebviewWindow,
    purpose: String,
) -> Result<Option<String>, Failure> {
    if purpose != "backup" {
        return Err(Failure::io("Unknown kind of file."));
    }
    let handle = app.clone();
    blocking(app, move |state| {
        let chosen = dialog(&handle, window, Purpose::OpenBackup, String::new())?;
        let display = chosen.as_ref().map(|path| path.display().to_string());
        state.lock().chosen = chosen;
        Ok(display)
    })
    .await
}

/// Restores the backup chosen in `choose_file`, if its password opens it.
/// The restored vault has a recovery key exactly when a new one is issued.
#[tauri::command]
async fn restore(app: AppHandle, master: String) -> Result<Opened, Failure> {
    bounded(&master)?;
    blocking(app, move |state| {
        let (store, backup) = {
            let inner = state.lock();
            (inner.store()?.clone(), inner.chosen()?)
        };
        let before = store.modified();
        let restored = store.restore(&backup, &master)?;
        let mut inner = state.lock();
        inner.chosen = None;
        let has_recovery = restored.recovery.is_some();
        let snapshot = inner.enter(restored.session, has_recovery, before);
        Ok(Opened::new(
            snapshot,
            restored.recovery,
            restored.kept_backup.as_deref(),
        ))
    })
    .await
}

/// Asks for the master password again, then where to save, then writes the
/// encrypted backup. Returns the path written, or `None` when cancelled.
/// A place inside the data folder is refused with core's message.
#[tauri::command]
async fn export_backup(
    app: AppHandle,
    window: WebviewWindow,
    master: String,
) -> Result<Option<String>, Failure> {
    let handle = app.clone();
    blocking(app, move |state| {
        verified(state, &master)?;
        let suggested = BACKUP_NAME.to_owned();
        let Some(dest) = dialog(&handle, window, Purpose::SaveBackup, suggested)? else {
            return Ok(None);
        };
        state.lock().session()?.export(&dest)?;
        Ok(Some(dest.display().to_string()))
    })
    .await
}

/// Reads a release file, refusing one over `cap` bytes. The length read is
/// checked, not the metadata, so a pipe or a device cannot make this read
/// without end.
fn read_release_file(path: &Path, cap: u64) -> Result<Vec<u8>, Failure> {
    let failed = |err: std::io::Error| {
        let which = path.display();
        Failure::io(match err.kind() {
            ErrorKind::NotFound => format!("{which} was not found next to the download."),
            ErrorKind::PermissionDenied => format!("Salted is not allowed to read {which}."),
            _ => format!("Salted could not read {which}: {err}"),
        })
    };
    let mut bytes = Vec::new();
    File::open(path)
        .map_err(failed)?
        .take(cap.saturating_add(1))
        .read_to_end(&mut bytes)
        .map_err(failed)?;
    if bytes.len() as u64 > cap {
        return Err(Failure::new(
            "bad-signature",
            format!("{} is too large to be part of a release.", path.display()),
        ));
    }
    Ok(bytes)
}

/// Checks a downloaded release file against the signed `SHA512SUMS.txt`
/// beside it, with the release key built into this app. Needs no vault.
/// Returns the file name checked, or `None` when cancelled.
#[tauri::command]
async fn verify_download(app: AppHandle, window: WebviewWindow) -> Result<Option<String>, Failure> {
    let handle = app.clone();
    blocking(app, move |_| {
        let Some(path) = dialog(&handle, window, Purpose::OpenDownload, String::new())? else {
            return Ok(None);
        };
        let folder = path.parent().map(PathBuf::from).unwrap_or_default();
        let name = dto::file_name(&path);
        let sums = read_release_file(&folder.join(SUMS), MAX_SUMS_BYTES)?;
        let signature = read_release_file(&folder.join(SUMS_SIG), MAX_SUMS_BYTES)?;
        let file = read_release_file(&path, MAX_DOWNLOAD_BYTES)?;
        release::verify_download(&sums, &signature, &name, &file)?;
        Ok(Some(name))
    })
    .await
}

#[tauri::command(async)]
fn lock(state: State<'_, AppState>) {
    state.lock().lock_vault();
}

/// Activity in the page. Ignored past the idle limit, so waking the
/// computer and moving the mouse does not keep a vault open that should
/// have locked during the sleep.
#[tauri::command(async)]
fn touch(state: State<'_, AppState>) {
    let mut inner = state.lock();
    if !inner.expired() {
        inner.active = Activity::now();
    }
}

#[tauri::command(async)]
fn reveal(state: State<'_, AppState>, project: String, key: String) -> Result<String, Failure> {
    let mut inner = state.lock();
    Ok(inner.session()?.get(&project, &key)?.value.clone())
}

/// Calls `attempt` until it succeeds or `limit` has passed, waiting 50 ms
/// first, then twice as long each time up to 500 ms.
fn retry(limit: Duration, mut attempt: impl FnMut() -> bool) -> bool {
    let start = Instant::now();
    let mut wait = Duration::from_millis(50);
    loop {
        if attempt() {
            return true;
        }
        if start.elapsed() + wait > limit {
            return false;
        }
        thread::sleep(wait);
        wait = (wait * 2).min(Duration::from_millis(500));
    }
}

/// Remembers our copy for the clear on exit and schedules the timed clear.
/// Returns the delay in seconds.
fn clear_later(inner: &mut Inner, sequence: u32) -> u64 {
    inner.copied = Some(sequence);
    thread::spawn(move || {
        thread::sleep(clipboard::CLEAR_AFTER);
        // A failure means another program holds the clipboard right now, so
        // try again for a while. Each try checks the sequence first, so a
        // later copy by the person is never cleared.
        retry(CLEAR_RETRY_FOR, || {
            clipboard::clear_if_unchanged(sequence).is_ok()
        });
    });
    clipboard::CLEAR_AFTER.as_secs()
}

/// Copies a saved value and schedules the clear.
#[tauri::command(async)]
fn copy(state: State<'_, AppState>, project: String, key: String) -> Result<u64, Failure> {
    let mut inner = state.lock();
    let sequence = clipboard::copy_secret(&inner.session()?.get(&project, &key)?.value)?;
    Ok(clear_later(&mut inner, sequence))
}

/// Refuses text over `MAX_COPY_BYTES`, before it is encoded or copied.
fn copyable(value: &str) -> Result<(), Failure> {
    if value.len() > MAX_COPY_BYTES {
        return Err(Failure::new(
            "too-large",
            format!(
                "Salted copies at most {} KiB of text at a time.",
                MAX_COPY_BYTES / 1024
            ),
        ));
    }
    Ok(())
}

/// Copies text the page holds (a generated password, a selection, a new
/// recovery key) the same protected way. Only while unlocked, and at most
/// `MAX_COPY_BYTES`, refused before any work.
#[tauri::command(async)]
fn copy_text(state: State<'_, AppState>, value: String) -> Result<u64, Failure> {
    copyable(&value)?;
    let mut inner = state.lock();
    inner.session()?;
    let sequence = clipboard::copy_secret(&value)?;
    Ok(clear_later(&mut inner, sequence))
}

#[tauri::command(async)]
fn generate(
    state: State<'_, AppState>,
    length: usize,
    upper: bool,
    lower: bool,
    digits: bool,
    symbols: bool,
) -> Result<Generated, Failure> {
    state.lock().session()?;
    let sets = Charsets {
        upper,
        lower,
        digits,
        symbols,
    };
    let value = generate_password(length, sets)?;
    Ok(Generated {
        value: value.as_str().to_owned(),
        bits: sets.bits(length),
    })
}

#[tauri::command(async)]
fn save(
    state: State<'_, AppState>,
    project: String,
    key: String,
    value: String,
) -> Result<Snapshot, Failure> {
    let mut inner = state.lock();
    let before = inner.modified();
    let kind = inner.session()?.put(&project, &key, &value)?;
    inner.seen = before;
    let mut snapshot = inner.snapshot()?;
    snapshot.saved = Some(kind == ChangeKind::Added);
    Ok(snapshot)
}

#[tauri::command(async)]
fn delete_key(
    state: State<'_, AppState>,
    project: String,
    key: String,
) -> Result<Snapshot, Failure> {
    mutate(&state, |session| session.delete_key(&project, &key))
}

#[tauri::command(async)]
fn delete_project(state: State<'_, AppState>, project: String) -> Result<Snapshot, Failure> {
    mutate(&state, |session| {
        session.delete_project(&project).map(|_| ())
    })
}

/// Deletes every key, and the `.bak` beside the vault. Re-asks the password.
#[tauri::command]
async fn truncate(app: AppHandle, master: String) -> Result<Snapshot, Failure> {
    blocking(app, move |state| {
        verified(state, &master)?;
        mutate(state, |session| session.truncate().map(|_| ()))
    })
    .await
}

/// Returns the replacement recovery key when the vault has one.
#[tauri::command]
async fn change_master(
    app: AppHandle,
    current_master: String,
    new_master: String,
) -> Result<Option<Issued>, Failure> {
    bounded(&new_master)?;
    blocking(app, move |state| {
        verified(state, &current_master)?;
        let mut inner = state.lock();
        let before = inner.modified();
        let fresh = inner.session()?.change_master(&new_master)?;
        inner.seen = before;
        Ok(fresh.map(Issued::from))
    })
    .await
}

/// Issues a new recovery key (`on`), returned once, or removes it.
#[tauri::command]
async fn set_recovery(app: AppHandle, master: String, on: bool) -> Result<Option<Issued>, Failure> {
    blocking(app, move |state| {
        verified(state, &master)?;
        let mut inner = state.lock();
        let before = inner.modified();
        let fresh = inner.session()?.set_recovery(on)?;
        inner.seen = before;
        inner.has_recovery = on;
        Ok(fresh.map(Issued::from))
    })
    .await
}

/// The page reports that the recovery key that came with `token` was typed
/// back. `false` when a newer key was issued since: the flag stays, and the
/// next unlock asks for a new key. Takes the file lock, so never under the
/// state lock.
#[tauri::command(async)]
fn confirm_recovery(state: State<'_, AppState>, token: String) -> Result<bool, Failure> {
    Ok(state.store()?.confirm_recovery(&token)?)
}

/// A note's text, sent only for the note the page opens.
#[tauri::command(async)]
fn read_note(state: State<'_, AppState>, id: String) -> Result<NoteText, Failure> {
    let mut inner = state.lock();
    Ok(NoteText::from(inner.session()?.note(&id)?))
}

#[tauri::command(async)]
fn create_note(
    state: State<'_, AppState>,
    title: String,
    text: String,
) -> Result<Created, Failure> {
    let (id, snapshot) = mutate_with(&state, |session| session.create_note(&title, &text))?;
    Ok(Created { snapshot, id })
}

/// `note-conflict` when another window saved the note after the page read
/// it at `expected_updated`; nothing changes then.
#[tauri::command(async)]
fn update_note(
    state: State<'_, AppState>,
    id: String,
    title: String,
    text: String,
    expected_updated: u64,
) -> Result<Snapshot, Failure> {
    mutate(&state, |session| {
        session.update_note(&id, &title, &text, expected_updated)
    })
}

#[tauri::command(async)]
fn delete_note(state: State<'_, AppState>, id: String) -> Result<Snapshot, Failure> {
    mutate(&state, |session| session.delete_note(&id))
}

/// Ids of the matching notes; every id for an empty query.
#[tauri::command(async)]
fn search_notes(state: State<'_, AppState>, query: String) -> Result<Vec<String>, Failure> {
    Ok(state.lock().session()?.search_notes(&query))
}

/// A new note's title: the file's name without its last extension
/// (`a.b.md` is "a.b", `.env` stays ".env"), trimmed, its first
/// `MAX_TITLE_CHARS` code points. "Imported note" when that is empty or
/// holds a control character.
fn import_title(path: &Path) -> String {
    let stem = path
        .file_stem()
        .map(|stem| stem.to_string_lossy())
        .unwrap_or_default();
    let title: String = stem.trim().chars().take(MAX_TITLE_CHARS).collect();
    if title.trim().is_empty() || title.chars().any(char::is_control) {
        "Imported note".to_owned()
    } else {
        title
    }
}

/// Asks for a text file and saves it as a new note, which is read back
/// from the vault on disk before the answer: the page then offers to delete
/// the original, so it must be safe in the vault first. The path stays
/// here for `shred_imported`; the page gets the file's name only.
/// `None` when cancelled.
#[tauri::command]
async fn import_text_file(
    app: AppHandle,
    window: WebviewWindow,
) -> Result<Option<Imported>, Failure> {
    let handle = app.clone();
    blocking(app, move |state| {
        {
            let mut inner = state.lock();
            inner.session()?;
            inner.imported = None;
        }
        let Some(path) = dialog(&handle, window, Purpose::OpenText, String::new())? else {
            return Ok(None);
        };
        if state.store()?.holds(&path) {
            return Err(Failure::new("unsupported", FROM_DATA_FOLDER));
        }
        let (text, stamp) = read_text_file(&path)?;
        let title = import_title(&path);
        let mut inner = state.lock();
        let before = inner.modified();
        let session = inner.session()?;
        let id = session.create_note(&title, &text)?;
        let has_recovery = session.refresh()?;
        if session.note(&id)?.text != *text {
            return Err(Failure::io(
                "The note did not read back from the vault as imported, so keep the original.",
            ));
        }
        inner.seen = before;
        inner.has_recovery = has_recovery;
        inner.imported = Some(Pending {
            path: path.clone(),
            stamp,
            note: id.clone(),
        });
        Ok(Some(Imported {
            snapshot: inner.snapshot()?,
            id,
            file_name: dto::file_name(&path),
            bytes: text.len(),
        }))
    })
    .await
}

/// Overwrites and deletes the file just imported, once. Only the file this
/// side remembered can go: the page never names one. After a failure it
/// stays remembered, for another try.
///
/// Holds the state lock throughout (a 1 MiB overwrite and its syncs): the
/// note must be read back from disk under it anyway, and no lock or import
/// can then run between the failure and putting the file back, so no
/// generation count is needed.
#[tauri::command(async)]
fn shred_imported(state: State<'_, AppState>) -> Result<(), Failure> {
    let mut inner = state.lock();
    inner.session()?;
    let Some(pending) = inner.imported.take() else {
        return Err(Failure::new("unsupported", NOTHING_TO_SHRED));
    };
    let before = inner.modified();
    let session = inner.session()?;
    let shredded = session.shred_imported(&pending.path, &pending.stamp, &pending.note);
    inner.seen = before;
    if shredded.is_err() {
        inner.imported = Some(pending);
    }
    Ok(shredded?)
}

/// The person chose to keep the original file.
#[tauri::command(async)]
fn forget_imported(state: State<'_, AppState>) {
    state.lock().imported = None;
}

/// Asks where to save, then writes the note's text unencrypted; the page
/// has warned first. `false` when cancelled. A place inside the data folder
/// is refused, as for a backup.
#[tauri::command]
async fn export_note_plain(
    app: AppHandle,
    window: WebviewWindow,
    id: String,
) -> Result<bool, Failure> {
    let handle = app.clone();
    blocking(app, move |state| {
        // Not held across the dialog.
        let suggested = dto::note_file_name(&state.lock().session()?.note(&id)?.title);
        let Some(dest) = dialog(&handle, window, Purpose::SaveNote, suggested)? else {
            return Ok(false);
        };
        state.lock().session()?.export_note(&id, &dest)?;
        Ok(true)
    })
    .await
}

fn mutate(
    state: &AppState,
    change: impl FnOnce(&mut Session) -> salted_core::Result<()>,
) -> Result<Snapshot, Failure> {
    mutate_with(state, change).map(|((), snapshot)| snapshot)
}

fn mutate_with<T>(
    state: &AppState,
    change: impl FnOnce(&mut Session) -> salted_core::Result<T>,
) -> Result<(T, Snapshot), Failure> {
    let mut inner = state.lock();
    let before = inner.modified();
    let out = change(inner.session()?)?;
    inner.seen = before;
    Ok((out, inner.snapshot()?))
}

/// Locks at once, as the idle lock in `watch` does, when the OS reports
/// sleep or a locked screen (`os_events`). Nothing to do when locked.
fn lock_now(app: &AppHandle, reason: &str) {
    let state = app.state::<AppState>();
    let mut inner = state.lock();
    if inner.lock_vault() {
        let _ = app.emit("vault-locked", reason);
    }
}

/// Pushes changes made by other windows, and locks after `IDLE_LOCK`,
/// counting time asleep.
fn watch(app: &AppHandle) {
    let mut reported = None;
    loop {
        thread::sleep(WATCH_EVERY);
        let state = app.state::<AppState>();
        let mut inner = state.lock();
        if inner.session.is_none() {
            continue;
        }
        if inner.expired() {
            inner.lock_vault();
            let _ = app.emit("vault-locked", "idle");
            continue;
        }
        // Read before the refresh, which takes the file lock: see `seen`.
        let modified = inner.modified();
        if modified == inner.seen {
            continue;
        }
        let Some(session) = inner.session.as_mut() else {
            continue;
        };
        match session.refresh() {
            Ok(has_recovery) => {
                inner.seen = modified;
                inner.has_recovery = has_recovery;
                let before = inner.shown.take();
                if let Ok(snapshot) = inner.snapshot()
                    && before.as_ref() != Some(&snapshot)
                {
                    let _ = app.emit("vault-changed", snapshot);
                }
            }
            Err(Error::Stale) => {
                inner.lock_vault();
                let _ = app.emit("vault-locked", "stale");
            }
            Err(Error::NoVault) => {
                inner.lock_vault();
                let _ = app.emit("vault-locked", "missing");
            }
            Err(other) => {
                // Probably a write in progress. Reported once per change.
                if reported != modified {
                    reported = modified;
                    let _ = app.emit("vault-error", other.to_string());
                }
            }
        }
    }
}

/// A core dump of this process would hold the unlocked vault's keys and
/// entries. Turned off at startup on Linux and macOS; on Linux the process is
/// also made non-dumpable, which keeps other same-user programs from
/// attaching a debugger to it. Child processes started with fork inherit the
/// limit (WebKitGTK's on Linux); macOS's WebKit processes are launched by the
/// system and do not. Windows writes no dump unless WER LocalDumps is set up.
#[cfg(unix)]
fn no_core_dumps() {
    let none = libc::rlimit {
        rlim_cur: 0,
        rlim_max: 0,
    };
    // SAFETY: plain system calls with a valid pointer; a failure only leaves
    // the system default in place.
    unsafe {
        libc::setrlimit(libc::RLIMIT_CORE, &none);
    }
    #[cfg(target_os = "linux")]
    {
        // prctl is variadic: pass the full unsigned long the kernel reads.
        let off: libc::c_ulong = 0;
        // SAFETY: PR_SET_DUMPABLE takes one integer argument.
        unsafe {
            libc::prctl(libc::PR_SET_DUMPABLE, off);
        }
    }
}

fn main() {
    #[cfg(unix)]
    no_core_dumps();
    let (store, problem) = match Store::open_default() {
        Ok(store) => (Some(store), String::new()),
        Err(err) => (None, err.to_string()),
    };
    let app = tauri::Builder::default()
        .manage(AppState(Mutex::new(Inner {
            store,
            problem,
            session: None,
            has_recovery: false,
            seen: None,
            shown: None,
            active: Activity::now(),
            copied: None,
            chosen: None,
            imported: None,
        })))
        .setup(|app| {
            let handle = app.handle().clone();
            thread::spawn(move || watch(&handle));
            // On the main thread, where macOS wants its observers added.
            os_events::start(app.handle());
            Ok(())
        })
        // Every command the page can call, and what stands in front of it
        // (SECURITY-SPEC SEC-03). A new command gets a line here.
        //
        //   status, check_password, lock, touch   none: read no vault data
        //   choose_file                           none: only remembers a path
        //   verify_download                       none: reads only release files
        //   create                                refused when a vault exists
        //   unlock                                master password, lockout
        //   recover                               recovery key, lockout
        //   restore                               the backup's password, lockout;
        //                                         refused when a vault exists
        //   reveal, copy, copy_text, generate,    unlocked session
        //   save, delete_key, delete_project,
        //   read_note, create_note, update_note,
        //   delete_note, search_notes,
        //   import_text_file, export_note_plain
        //   shred_imported                        unlocked session; only the
        //                                         file this side remembered
        //   forget_imported                       none: only forgets a path
        //   confirm_recovery                      none: no unlocked session; clears
        //                                         the unconfirmed-key flag only when
        //                                         the token names that key
        //   export_backup, change_master,         unlocked session and the
        //   set_recovery, truncate                master password asked again
        .invoke_handler(tauri::generate_handler![
            status,
            check_password,
            create,
            unlock,
            recover,
            choose_file,
            restore,
            export_backup,
            verify_download,
            lock,
            touch,
            reveal,
            copy,
            copy_text,
            generate,
            save,
            delete_key,
            delete_project,
            truncate,
            change_master,
            set_recovery,
            confirm_recovery,
            read_note,
            create_note,
            update_note,
            delete_note,
            search_notes,
            import_text_file,
            shred_imported,
            forget_imported,
            export_note_plain,
        ])
        .build(tauri::generate_context!())
        .expect("Salted failed to start");

    app.run(|handle, event| {
        if let RunEvent::Exit = event {
            os_events::stop();
            let state = handle.state::<AppState>();
            let mut inner = state.lock();
            inner.lock_vault();
            // Do not leave a copied secret behind when the app closes.
            if let Some(sequence) = inner.copied.take() {
                let _ = clipboard::clear_if_unchanged(sequence);
            }
        }
    });
}

#[cfg(test)]
mod tests {
    use std::{fs, process};

    use super::*;

    const MINUTE: Duration = Duration::from_secs(60);

    /// Fails to build if the module, and so the allocator, is ever dropped.
    #[test]
    fn the_wiping_allocator_is_installed() {
        let _: &zeroing_alloc::ZeroingAlloc = &zeroing_alloc::GLOBAL;
    }

    #[test]
    fn a_long_sleep_counts_as_idle_though_the_monotonic_clock_stopped() {
        let then = SystemTime::now();
        let after_sleep = then + 60 * MINUTE;

        let idle = idle_gap(Duration::from_secs(1), then, after_sleep);

        assert_eq!(idle, 60 * MINUTE);
        assert!(idle >= IDLE_LOCK);
    }

    #[test]
    fn a_wall_clock_set_back_falls_back_to_the_monotonic_clock() {
        let then = SystemTime::now();
        let set_back = then - 60 * MINUTE;

        assert_eq!(idle_gap(6 * MINUTE, then, set_back), 6 * MINUTE);
        assert_eq!(idle_gap(MINUTE, then, then), MINUTE);
    }

    /// A file of `len` bytes in the temp folder, removed on drop.
    struct TempFile(PathBuf);

    impl TempFile {
        fn new(name: &str, len: usize) -> Self {
            let name = format!("salted-app-{}-{name}", process::id());
            let path = std::env::temp_dir().join(name);
            fs::write(&path, vec![b'x'; len]).unwrap();
            Self(path)
        }
    }

    impl Drop for TempFile {
        fn drop(&mut self) {
            let _ = fs::remove_file(&self.0);
        }
    }

    #[test]
    fn a_release_file_at_the_cap_is_read_whole() {
        let file = TempFile::new("at-cap", 64);

        assert_eq!(read_release_file(&file.0, 64).unwrap().len(), 64);
    }

    #[test]
    fn a_release_file_over_the_cap_is_refused() {
        let file = TempFile::new("over-cap", 65);

        let failure = read_release_file(&file.0, 64).unwrap_err();

        assert_eq!(failure.code, "bad-signature");
        assert!(failure.message.contains("too large"), "{}", failure.message);
    }

    #[test]
    fn the_sums_cap_is_far_below_the_download_cap() {
        let sums = TempFile::new("sums", usize::try_from(MAX_SUMS_BYTES).unwrap() + 1);

        assert!(read_release_file(&sums.0, MAX_SUMS_BYTES).is_err());
        assert!(read_release_file(&sums.0, MAX_DOWNLOAD_BYTES).is_ok());
    }

    #[test]
    fn a_missing_release_file_says_not_found() {
        let missing = std::env::temp_dir().join(format!("salted-app-{}-gone", process::id()));

        let failure = read_release_file(&missing, 64).unwrap_err();

        assert_eq!(failure.code, "io");
        assert!(
            failure.message.contains("was not found"),
            "{}",
            failure.message
        );
    }

    #[test]
    fn an_imported_note_is_titled_after_the_file() {
        assert_eq!(import_title(Path::new("dir/notes.txt")), "notes");
        assert_eq!(import_title(Path::new(".env")), ".env");
        assert_eq!(import_title(Path::new("a.b.md")), "a.b");
        assert_eq!(import_title(Path::new("  padded .txt")), "padded");
        assert_eq!(import_title(Path::new("a\tb.txt")), "Imported note");
        assert_eq!(import_title(Path::new("   .txt")), "Imported note");
        let long = format!("{}.txt", "é".repeat(MAX_TITLE_CHARS + 5));
        let title = import_title(Path::new(&long));
        assert_eq!(title.chars().count(), MAX_TITLE_CHARS);
    }

    #[test]
    fn retry_stops_at_the_first_success() {
        let mut tries = 0;

        let cleared = retry(CLEAR_RETRY_FOR, || {
            tries += 1;
            tries == 3
        });

        assert!(cleared);
        assert_eq!(tries, 3);
    }

    #[test]
    fn retry_gives_up_after_the_limit() {
        let mut tries = 0;
        let start = Instant::now();

        let cleared = retry(Duration::from_millis(200), || {
            tries += 1;
            false
        });

        assert!(!cleared);
        // Waits of 50 and 100 ms; the next, 200 ms, would pass the limit.
        assert!((2..=3).contains(&tries), "{tries}");
        assert!(start.elapsed() < Duration::from_secs(1));
    }

    /// 1,200 characters as typed (decomposed accents), 600 in NFC: allowed
    /// as a new password, so it must pass the cap to unlock its vault.
    #[test]
    fn a_long_decomposed_password_that_can_be_set_passes_the_cap() {
        let nfd = "e\u{301}a\u{301}".repeat(300);
        assert!(nfd.chars().count() > 1024);

        assert!(check_new_master(&nfd).is_ok());
        assert!(bounded(&nfd).is_ok());
    }

    #[test]
    fn a_master_password_over_the_limit_is_refused() {
        assert!(bounded(&"x".repeat(MAX_MASTER_BYTES)).is_ok());

        let refused = bounded(&"x".repeat(MAX_MASTER_BYTES + 1)).unwrap_err();

        assert_eq!(refused.code, "too-large");
    }

    #[test]
    fn text_over_the_copy_limit_is_refused() {
        assert!(copyable(&"x".repeat(MAX_COPY_BYTES)).is_ok());

        let refused = copyable(&"x".repeat(MAX_COPY_BYTES + 1)).unwrap_err();

        assert_eq!(refused.code, "too-large");
    }
}
