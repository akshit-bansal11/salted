//! Backoff and lockout for wrong passwords. It lives next to the vault, so
//! every process that opens that vault shares one count.
//!
//! This stops a person or script hammering the prompt. It is not the real
//! defence against a stolen file: anyone holding `vault.salted` can skip this
//! entirely, which is why the key derivation is deliberately expensive.

use std::{
    fs,
    io::Write,
    path::Path,
    time::{Duration, SystemTime, UNIX_EPOCH},
};

use serde::{Deserialize, Serialize};

use crate::{Error, Result};

/// Named after the vault so it never collides with a 1.x `lockout.json` in the same folder.
pub(crate) const FILE: &str = "vault.salted.lockout";
const MAX_FAILS: u32 = 10;
const LOCKOUT: Duration = Duration::from_secs(15 * 60);
const BACKOFF_CAP_SECS: u64 = 30;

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

fn read(dir: &Path) -> State {
    fs::read(dir.join(FILE))
        .ok()
        .and_then(|bytes| serde_json::from_slice(&bytes).ok())
        .unwrap_or_default()
}

fn write(dir: &Path, state: &State) -> Result<()> {
    let json = serde_json::to_vec(state).expect("lockout state serialises");
    crate::store::create_private(&dir.join(FILE))?.write_all(&json)?;
    Ok(())
}

/// The wait left, never more than `LOCKOUT`: a clock set back after the
/// lock (or an edited file) cannot make it hours or years. An `until` in
/// the past is no wait.
/// Only reads, so it is safe without the vault's file lock.
pub fn remaining(dir: &Path) -> Option<Duration> {
    let left = read(dir).until.saturating_sub(now());
    (left > 0).then(|| Duration::from_secs(left.min(LOCKOUT.as_secs())))
}

/// Like `remaining`, and an `until` further off than `LOCKOUT` is written
/// back as `now + LOCKOUT`, so the lock really ends when the wait shown says
/// it does. Writes, so call only holding `Store::locked`. Best effort.
fn clamp_at(dir: &Path, now: u64) -> Option<Duration> {
    let mut state = read(dir);
    let latest = now.saturating_add(LOCKOUT.as_secs());
    if state.until > latest {
        state.until = latest;
        let _ = write(dir, &state);
    }
    let left = state.until.saturating_sub(now);
    (left > 0).then(|| Duration::from_secs(left))
}

/// Call only holding `Store::locked`: it may write the lockout file.
pub fn check(dir: &Path) -> Result<()> {
    match clamp_at(dir, now()) {
        Some(remaining) => Err(Error::LockedOut { remaining }),
        None => Ok(()),
    }
}

/// Records one wrong password and returns the error to show for it.
pub fn fail(dir: &Path) -> Error {
    let mut state = read(dir);
    state.fails = state.fails.saturating_add(1);
    let outcome = if state.fails >= MAX_FAILS {
        state = State {
            fails: 0,
            until: now().saturating_add(LOCKOUT.as_secs()),
        };
        Error::LockedOut { remaining: LOCKOUT }
    } else {
        Error::WrongPassword {
            attempts_left: MAX_FAILS - state.fails,
            wait: backoff(state.fails),
        }
    };
    match write(dir, &state) {
        Ok(()) => outcome,
        Err(err) => err,
    }
}

pub fn clear(dir: &Path) -> Result<()> {
    match fs::remove_file(dir.join(FILE)) {
        Err(err) if err.kind() != std::io::ErrorKind::NotFound => Err(err.into()),
        _ => Ok(()),
    }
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
        assert_eq!(clamp_at(dir.path(), at), Some(LOCKOUT));
        // The clamp was saved: once the shown wait is over, unlock is allowed.
        assert_eq!(clamp_at(dir.path(), at + LOCKOUT.as_secs()), None);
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
}
