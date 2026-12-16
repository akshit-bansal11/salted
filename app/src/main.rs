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
//! window stalls nothing here. Changing the master password or the recovery
//! key is the exception: its new Argon2 key is derived holding the state
//! lock, because it changes the open session, so this window's other
//! requests wait for it.

#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod commands;
mod dto;
mod file_dialog;
mod os_events;
mod zeroing_alloc;

use std::{
    path::PathBuf,
    sync::{Mutex, MutexGuard},
    thread,
    time::{Duration, Instant, SystemTime},
};

use dto::{Failure, Snapshot};
use file_dialog::Purpose;
use salted_core::{Error, FileStamp, Session, Store, clipboard};
use tauri::{AppHandle, Emitter, Manager, RunEvent, WebviewWindow};

/// The vault locks itself after this long without activity in the window.
const IDLE_LOCK: Duration = Duration::from_secs(5 * 60);
/// How often the watcher checks the vault's modified time: one metadata call.
const WATCH_EVERY: Duration = Duration::from_millis(250);
/// The most `bounded` lets through: far past 1,024 characters in any form.
const MAX_MASTER_BYTES: usize = 16 * 1024;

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
/// (`lock_now`) never waits for it. Under one file lock, the session's key
/// must open the vault on disk and the password is checked against that
/// same read, so a vault swapped on disk is `Stale`, never checked as if it
/// were this one.
fn verified(state: &AppState, master: &str) -> Result<(), Failure> {
    bounded(master)?;
    let check = state.lock().session()?.master_check();
    Ok(check.verify(master)?)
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
        // (SECURITY-SPEC SEC-03). A new command gets a line here, and a path
        // under `commands/` (vault, notes, clipboard, files).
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
        //   import_text_file
        //   shred_imported                        unlocked session; only the
        //                                         file this side remembered
        //   forget_imported                       none: only forgets a path
        //   confirm_recovery                      none: no unlocked session; clears
        //                                         the unconfirmed-key flag only when
        //                                         the token names that key
        //   export_backup, export_note_plain,     unlocked session and the
        //   change_master, set_recovery,          master password asked again
        //   truncate
        .invoke_handler(tauri::generate_handler![
            commands::vault::status,
            commands::vault::check_password,
            commands::vault::create,
            commands::vault::unlock,
            commands::vault::recover,
            commands::files::choose_file,
            commands::vault::restore,
            commands::files::export_backup,
            commands::files::verify_download,
            commands::vault::lock,
            commands::vault::touch,
            commands::vault::reveal,
            commands::clipboard::copy,
            commands::clipboard::copy_text,
            commands::vault::generate,
            commands::vault::save,
            commands::vault::delete_key,
            commands::vault::delete_project,
            commands::vault::truncate,
            commands::vault::change_master,
            commands::vault::set_recovery,
            commands::vault::confirm_recovery,
            commands::notes::read_note,
            commands::notes::create_note,
            commands::notes::update_note,
            commands::notes::delete_note,
            commands::notes::search_notes,
            commands::notes::import_text_file,
            commands::notes::shred_imported,
            commands::notes::forget_imported,
            commands::notes::export_note_plain,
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
    use salted_core::check_new_master;

    use super::*;

    const MINUTE: Duration = Duration::from_secs(60);

    /// The value of `const <name> = a * b ...;` in a page script.
    fn page_constant(script: &str, name: &str) -> u64 {
        let start = format!("const {name} = ");
        let value = script
            .lines()
            .find_map(|line| line.trim_start_matches("export ").strip_prefix(&start))
            .unwrap_or_else(|| panic!("no {start} in the page"));
        value
            .trim_end_matches(';')
            .split('*')
            .map(|factor| factor.trim().replace('_', "").parse::<u64>().unwrap())
            .product()
    }

    /// The page keeps its own copy of these limits; it must match.
    #[test]
    fn the_page_limits_match_the_rust_ones() {
        let idle_ms = page_constant(include_str!("../../ui/state.js"), "IDLE_LOCK_MS");
        let note_bytes = page_constant(include_str!("../../ui/notes.js"), "MAX_NOTE_BYTES");

        assert_eq!(u128::from(idle_ms), IDLE_LOCK.as_millis());
        assert_eq!(note_bytes, salted_core::MAX_TEXT_BYTES as u64);
    }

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
}
