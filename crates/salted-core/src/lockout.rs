//! Backoff and lockout for wrong passwords. It lives next to the vault, so
//! every process that opens that vault shares one count. The backoff after
//! each wrong attempt is enforced in this process: an attempt before it is
//! over is refused, not only answered late.
//!
//! This stops a person or script hammering the prompt. It is not the real
//! defence against a stolen file: anyone holding `vault.salted` can skip this
//! entirely, which is why the key derivation is deliberately expensive.

use std::{
    collections::BTreeMap,
    fs, io,
    path::{Path, PathBuf},
    sync::{Mutex, MutexGuard, PoisonError},
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

use serde::{Deserialize, Serialize};

use crate::{Error, Result};

/// Named after the vault so it never collides with a 1.x `lockout.json` in the same folder.
pub(crate) const FILE: &str = "vault.salted.lockout";
const MAX_FAILS: u32 = 10;
const LOCKOUT: Duration = Duration::from_secs(15 * 60);
const BACKOFF_CAP_SECS: u64 = 30;

/// What this process remembers about one data folder. In memory only, so
/// the file's format is unchanged.
#[derive(Default)]
struct Memory {
    /// When the backoff after the last wrong attempt ends: at most 30 s, so
    /// a monotonic clock that stops during sleep only ever adds seconds.
    not_before: Option<Instant>,
    /// Only while the file could not be saved: what it should hold. Its
    /// `until` is wall-clock time, like the file's, so a lock kept here ends
    /// when the file's would have, sleep or not.
    unsaved: Option<State>,
}

static MEMORY: Mutex<BTreeMap<PathBuf, Memory>> = Mutex::new(BTreeMap::new());

fn memory() -> MutexGuard<'static, BTreeMap<PathBuf, Memory>> {
    MEMORY.lock().unwrap_or_else(PoisonError::into_inner)
}

/// The wait this process still imposes on `dir`: the backoff, rounded up
/// to whole seconds for the message, or a lock that could not be saved,
/// clamped to `LOCKOUT` from `now` as `clamp_at` clamps the file's.
fn remembered(dir: &Path, now: u64) -> Option<Duration> {
    let mut memory = memory();
    let mine = memory.get_mut(dir)?;
    let backoff = mine
        .not_before
        .map(|end| end.saturating_duration_since(Instant::now()))
        .filter(|left| !left.is_zero())
        .map(|left| Duration::from_secs(left.as_millis().div_ceil(1000) as u64));
    let lock = mine.unsaved.as_mut().and_then(|state| {
        state.until = state.until.min(now.saturating_add(LOCKOUT.as_secs()));
        let left = state.until.saturating_sub(now);
        (left > 0).then(|| Duration::from_secs(left))
    });
    backoff.max(lock)
}

#[derive(Default, Serialize, Deserialize)]
struct State {
    fails: u32,
    /// Unix seconds until which every attempt is refused; 0 when not locked.
    until: u64,
}

pub fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |elapsed| elapsed.as_secs())
}

/// The file's state, and whether it must be written back. A missing file
/// is no failures, and so is an empty one: the earlier writer did not sync,
/// so a crash could leave one behind. Fails closed: a non-empty file that
/// does not parse is a fresh `LOCKOUT` from `now`, never no failures, so
/// damaging the file can never reset the count. A file that cannot be read
/// is an error naming it: a lock made afresh at every check would never end.
fn read(dir: &Path, now: u64) -> Result<(State, bool)> {
    let file = dir.join(FILE);
    let bytes = match fs::read(&file) {
        Ok(bytes) => bytes,
        Err(err) if err.kind() == io::ErrorKind::NotFound => return Ok((State::default(), false)),
        Err(err) => return Err(named(&file, err)),
    };
    if bytes.is_empty() {
        return Ok((State::default(), false));
    }
    Ok(match serde_json::from_slice(&bytes) {
        Ok(state) => (state, false),
        Err(_) => {
            let fresh = State {
                fails: 0,
                until: now.saturating_add(LOCKOUT.as_secs()),
            };
            (fresh, true)
        }
    })
}

/// Through a synced temporary file and a rename, so a crash leaves the old
/// count or the new one, never a torn file.
fn write(dir: &Path, state: &State) -> Result<()> {
    let file = dir.join(FILE);
    let json = serde_json::to_vec(state).map_err(|err| named(&file, io::Error::from(err)))?;
    crate::store::write_atomically(&file, &json, &|_| true).map_err(|err| named(&file, err))
}

/// `err` as an `Io` error that names the lockout file, so the page says
/// which file to look at.
fn named(file: &Path, err: impl Into<Error>) -> Error {
    let err = err.into();
    let kind = match &err {
        Error::Io(inner) => inner.kind(),
        _ => io::ErrorKind::Other,
    };
    let message = format!(
        "Salted could not use its wrong-attempt count {}: {err}",
        file.display()
    );
    Error::Io(io::Error::new(kind, message))
}

/// The wait left, never more than `LOCKOUT`: a clock set back after the
/// lock (or an edited file) cannot make it hours or years. An `until` in
/// the past is no wait. A count that cannot be read shows none here:
/// `check` reports it.
/// Only reads, so it is safe without the vault's file lock.
pub fn remaining(dir: &Path) -> Option<Duration> {
    let at = now();
    let left = read(dir, at)
        .map_or(0, |(state, _)| state.until)
        .saturating_sub(at);
    (left > 0).then(|| Duration::from_secs(left.min(LOCKOUT.as_secs())))
}

/// Like `remaining`, and an `until` further off than `LOCKOUT` is written
/// back as `now + LOCKOUT`, so the lock really ends when the wait shown says
/// it does. A file that read as a fresh lockout is written back as one.
/// Writes, so call only holding `Store::locked`.
fn clamp_at(dir: &Path, now: u64) -> Result<Option<Duration>> {
    let (mut state, mut changed) = read(dir, now)?;
    let latest = now.saturating_add(LOCKOUT.as_secs());
    if state.until > latest {
        state.until = latest;
        changed = true;
    }
    if changed {
        // A lock that cannot be saved would be made afresh at every check
        // and never end: the error names the file instead.
        write(dir, &state)?;
    }
    let left = state.until.saturating_sub(now);
    Ok((left > 0).then(|| Duration::from_secs(left)))
}

/// Refuses an attempt while the vault is locked out, or while this
/// process's backoff after the last wrong attempt is not over.
/// Call only holding `Store::locked`: it may write the lockout file.
pub fn check(dir: &Path) -> Result<()> {
    let at = now();
    match clamp_at(dir, at)?.max(remembered(dir, at)) {
        Some(remaining) => Err(Error::LockedOut { remaining }),
        None => Ok(()),
    }
}

/// Records one wrong password and returns the error to show for it. The
/// next attempt is refused until its wait is over. A count that cannot be
/// saved still answers `WrongPassword` (or `LockedOut`): the attempt was
/// wrong, and this process keeps counting, and locking, in memory. A count
/// that cannot be read answers that error, as `check` does.
pub fn fail(dir: &Path) -> Error {
    let mut memory = memory();
    let mine = memory.entry(dir.to_path_buf()).or_default();
    let mut state = match read(dir, now()) {
        Ok((state, _)) => state,
        Err(err) => return err,
    };
    if let Some(unsaved) = &mine.unsaved {
        state.fails = state.fails.max(unsaved.fails);
    }
    state.fails = state.fails.saturating_add(1);
    let outcome = if state.fails >= MAX_FAILS {
        state = State {
            fails: 0,
            until: now().saturating_add(LOCKOUT.as_secs()),
        };
        // The long lock is kept by wall-clock `until`, never by `Instant`.
        mine.not_before = None;
        Error::LockedOut { remaining: LOCKOUT }
    } else {
        let wait = backoff(state.fails);
        mine.not_before = Some(Instant::now() + wait);
        Error::WrongPassword {
            attempts_left: MAX_FAILS - state.fails,
            wait,
        }
    };
    mine.unsaved = write(dir, &state).is_err().then_some(state);
    outcome
}

pub fn clear(dir: &Path) -> Result<()> {
    memory().remove(dir);
    Ok(crate::store::remove_if_present(&dir.join(FILE))?)
}

/// 1s, 2s, 4s ... capped at 30s.
fn backoff(fails: u32) -> Duration {
    let exponent = fails.saturating_sub(1).min(16);
    Duration::from_secs((1u64 << exponent).min(BACKOFF_CAP_SECS))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn backoff_doubles_from_one_second() {
        assert_eq!(backoff(1), Duration::from_secs(1));
        assert_eq!(backoff(4), Duration::from_secs(8));
    }

    #[test]
    fn backoff_is_capped_at_thirty_seconds() {
        assert_eq!(backoff(9), Duration::from_secs(30));
    }

    #[test]
    fn a_lock_far_in_the_future_waits_no_longer_than_the_lockout() {
        let dir = tempfile::tempdir().unwrap();
        let state = State {
            fails: 0,
            until: now() + 10 * 365 * 24 * 60 * 60,
        };
        write(dir.path(), &state).unwrap();
        let on_disk = fs::read(dir.path().join(FILE)).unwrap();
        let at = now();

        // Shown clamped, and reading alone never rewrites the file.
        assert_eq!(remaining(dir.path()), Some(LOCKOUT));
        assert_eq!(fs::read(dir.path().join(FILE)).unwrap(), on_disk);
        assert_eq!(clamp_at(dir.path(), at).unwrap(), Some(LOCKOUT));
        // The clamp was saved: once the shown wait is over, unlock is allowed.
        assert_eq!(clamp_at(dir.path(), at + LOCKOUT.as_secs()).unwrap(), None);
    }

    #[test]
    fn an_expired_lock_is_no_wait() {
        let dir = tempfile::tempdir().unwrap();
        let state = State {
            fails: 3,
            until: 1_000,
        };
        write(dir.path(), &state).unwrap();

        assert_eq!(remaining(dir.path()), None);
        assert!(check(dir.path()).is_ok());
    }

    #[test]
    fn a_huge_fail_count_does_not_overflow() {
        let dir = tempfile::tempdir().unwrap();
        let state = State {
            fails: u32::MAX,
            until: 0,
        };
        write(dir.path(), &state).unwrap();

        assert!(matches!(fail(dir.path()), Error::LockedOut { .. }));
    }

    #[test]
    fn an_attempt_before_the_backoff_is_over_is_refused() {
        let dir = tempfile::tempdir().unwrap();

        let Error::WrongPassword { wait, .. } = fail(dir.path()) else {
            panic!("the first wrong attempt is not a lockout");
        };

        assert!(matches!(check(dir.path()), Err(Error::LockedOut { .. })));
        std::thread::sleep(wait);
        assert!(check(dir.path()).is_ok());
    }

    /// A folder the count cannot be saved in: the attempt is still wrong,
    /// and the backoff still holds.
    #[test]
    fn a_count_that_cannot_be_saved_is_still_a_wrong_password() {
        let dir = tempfile::tempdir().unwrap();
        let missing = dir.path().join("missing");

        assert!(matches!(
            fail(&missing),
            Error::WrongPassword {
                attempts_left: 9,
                ..
            }
        ));
        assert!(matches!(check(&missing), Err(Error::LockedOut { .. })));
    }

    /// With nowhere to save the count, the tenth wrong attempt still locks.
    #[test]
    fn unsaved_failures_still_reach_the_lockout() {
        let dir = tempfile::tempdir().unwrap();
        let missing = dir.path().join("missing");

        for _ in 1..MAX_FAILS {
            assert!(matches!(fail(&missing), Error::WrongPassword { .. }));
        }

        assert!(matches!(fail(&missing), Error::LockedOut { .. }));
        assert!(matches!(check(&missing), Err(Error::LockedOut { .. })));
    }

    /// A damaged count fails closed: it locks, and is written back as a
    /// whole lockout, never reset to no failures. Once that lock is over,
    /// the saved count applies as usual.
    #[test]
    fn a_count_that_does_not_parse_locks_once_and_is_written_back() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join(FILE);
        fs::write(&file, b"not json").unwrap();
        let at = now();

        assert_eq!(remaining(dir.path()), Some(LOCKOUT));
        assert_eq!(clamp_at(dir.path(), at).unwrap(), Some(LOCKOUT));
        let saved: State = serde_json::from_slice(&fs::read(&file).unwrap()).unwrap();
        assert_eq!(saved.until, at + LOCKOUT.as_secs());
        assert_eq!(saved.fails, 0);
        assert_eq!(clamp_at(dir.path(), at + LOCKOUT.as_secs()).unwrap(), None);
    }

    /// A count that cannot be read (here a folder in its place) is an error
    /// naming the file, never a lock that could not be saved and would
    /// never end.
    #[test]
    fn a_count_that_cannot_be_read_is_an_error_naming_it() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join(FILE);
        fs::create_dir(&file).unwrap();

        for _ in 0..2 {
            let Err(Error::Io(err)) = check(dir.path()) else {
                panic!("an unreadable count is an Io error, not a lockout");
            };
            assert!(err.to_string().contains(&file.display().to_string()));
        }
        assert_eq!(remaining(dir.path()), None);
    }

    #[test]
    fn a_missing_count_is_no_failures() {
        let dir = tempfile::tempdir().unwrap();

        assert_eq!(remaining(dir.path()), None);
        assert!(check(dir.path()).is_ok());
    }

    /// An empty count, as the earlier unsynced writer could leave after a
    /// crash, is no failures, not a lockout.
    #[test]
    fn an_empty_count_is_no_failures() {
        let dir = tempfile::tempdir().unwrap();
        fs::write(dir.path().join(FILE), b"").unwrap();

        assert_eq!(remaining(dir.path()), None);
        assert!(check(dir.path()).is_ok());
    }

    /// The long lock lives in the file's wall-clock `until` only: once that
    /// has passed (here, set back by hand), attempts are taken again.
    #[test]
    fn the_lock_ends_when_the_file_says_it_does() {
        let dir = tempfile::tempdir().unwrap();
        for _ in 0..MAX_FAILS {
            fail(dir.path());
        }
        assert!(matches!(check(dir.path()), Err(Error::LockedOut { .. })));

        let over = State {
            fails: 0,
            until: now() - 1,
        };
        write(dir.path(), &over).unwrap();

        assert!(check(dir.path()).is_ok());
    }
}
