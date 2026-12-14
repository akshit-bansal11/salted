//! Copying to the clipboard, and clearing it again.

use std::{
    thread,
    time::{Duration, Instant},
};

use salted_core::clipboard;
use tauri::State;

use crate::{AppState, Inner, dto::Failure};

/// How long the timed clipboard clear keeps trying while another program
/// holds the clipboard.
const CLEAR_RETRY_FOR: Duration = Duration::from_secs(3);
/// The most `copy_text` copies: far past any password or key, and a cap on
/// what the page can make this side encode and hold.
const MAX_COPY_BYTES: usize = 64 * 1024;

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
pub fn copy(state: State<'_, AppState>, project: String, key: String) -> Result<u64, Failure> {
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
pub fn copy_text(state: State<'_, AppState>, value: String) -> Result<u64, Failure> {
    copyable(&value)?;
    let mut inner = state.lock();
    inner.session()?;
    let sequence = clipboard::copy_secret(&value)?;
    Ok(clear_later(&mut inner, sequence))
}

#[cfg(test)]
mod tests {
    use super::*;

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

    #[test]
    fn text_over_the_copy_limit_is_refused() {
        assert!(copyable(&"x".repeat(MAX_COPY_BYTES)).is_ok());

        let refused = copyable(&"x".repeat(MAX_COPY_BYTES + 1)).unwrap_err();

        assert_eq!(refused.code, "too-large");
    }
}
