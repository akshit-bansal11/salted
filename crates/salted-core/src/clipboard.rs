//! Copying a secret to the clipboard, and clearing it afterwards.
//!
//! The copy carries the formats Windows reads to keep content out of Win+V
//! clipboard history and cloud clipboard sync. Clearing is conditional on the
//! clipboard sequence number: if anything else was copied in the meantime, the
//! user's newer copy is left alone.
//!
//! On macOS the copy is kept on this Mac (out of Universal Clipboard), marked
//! with the nspasteboard.org Concealed and Transient types that clipboard
//! managers skip, and the clear compares NSPasteboard's `changeCount`.
//!
//! On Linux (X11 and Wayland) the copy carries KDE's password-manager hint,
//! which Klipper and some other managers honour. Neither protocol exposes a
//! change counter, so the clear compares the clipboard's text with what was
//! copied: a newer copy of different text is left alone; a newer copy of the
//! same text is cleared too.

use std::time::Duration;

use crate::Result;

pub const CLEAR_AFTER: Duration = Duration::from_secs(30);

/// Copies `text` and returns the clipboard sequence number afterwards, which
/// `clear_if_unchanged` compares against.
pub fn copy_secret(text: &str) -> Result<u32> {
    imp::copy_secret(text)
}

/// Empties the clipboard if nothing was copied since `sequence`. Returns
/// whether it cleared.
pub fn clear_if_unchanged(sequence: u32) -> Result<bool> {
    imp::clear_if_unchanged(sequence)
}

#[cfg(windows)]
mod imp {
    use std::{iter, ptr, thread, time::Duration};

    use windows_sys::Win32::{
        Foundation::GlobalFree,
        System::{
            DataExchange::{
                CloseClipboard, EmptyClipboard, GetClipboardSequenceNumber, OpenClipboard,
                RegisterClipboardFormatW, SetClipboardData,
            },
            Memory::{GMEM_MOVEABLE, GlobalAlloc, GlobalLock, GlobalUnlock},
            Ole::CF_UNICODETEXT,
        },
    };
    use zeroize::Zeroizing;

    use crate::{Error, Result};

    /// An open clipboard; closed on drop so no path leaves it locked for
    /// every other program on the machine.
    struct Opened;

    impl Opened {
        fn new() -> Result<Self> {
            // Another program may hold the clipboard for a moment; retry briefly.
            for _ in 0..20 {
                // SAFETY: a null owner window is allowed; the call has no other inputs.
                if unsafe { OpenClipboard(ptr::null_mut()) } != 0 {
                    return Ok(Self);
                }
                thread::sleep(Duration::from_millis(10));
            }
            Err(Error::Io(std::io::Error::other(
                "the clipboard is busy in another program",
            )))
        }
    }

    impl Drop for Opened {
        fn drop(&mut self) {
            // SAFETY: only reachable after a successful OpenClipboard.
            unsafe { CloseClipboard() };
        }
    }

    fn register(name: &str) -> u32 {
        let wide: Vec<u16> = name.encode_utf16().chain(iter::once(0)).collect();
        // SAFETY: `wide` is a NUL-terminated UTF-16 string alive for the call.
        unsafe { RegisterClipboardFormatW(wide.as_ptr()) }
    }

    /// Hands a copy of `bytes` to the clipboard under `format`. The clipboard
    /// must be open (the `_opened` witness).
    fn put(_opened: &Opened, format: u32, bytes: &[u8]) -> Result<()> {
        let failed = || Error::Io(std::io::Error::last_os_error());
        // SAFETY: standard clipboard hand-off. The allocation is filled while
        // locked, unlocked, then owned by the system once SetClipboardData
        // succeeds; on failure it is freed here instead.
        unsafe {
            let handle = GlobalAlloc(GMEM_MOVEABLE, bytes.len().max(1));
            if handle.is_null() {
                return Err(failed());
            }
            let target = GlobalLock(handle).cast::<u8>();
            if target.is_null() {
                GlobalFree(handle);
                return Err(failed());
            }
            ptr::copy_nonoverlapping(bytes.as_ptr(), target, bytes.len());
            GlobalUnlock(handle);
            if SetClipboardData(format, handle).is_null() {
                GlobalFree(handle);
                return Err(failed());
            }
        }
        Ok(())
    }

    /// Empties the clipboard and puts the value on it. The exclusion formats
    /// go first, so the text is never on the clipboard without them.
    fn fill(opened: &Opened, utf16: &[u8]) -> Result<()> {
        // SAFETY: the clipboard is open (held by `opened`).
        if unsafe { EmptyClipboard() } == 0 {
            return Err(Error::Io(std::io::Error::last_os_error()));
        }
        // Windows 10+: keep the value out of clipboard history, cloud sync and
        // clipboard-monitoring tools.
        put(
            opened,
            register("ExcludeClipboardContentFromMonitorProcessing"),
            &[0],
        )?;
        put(
            opened,
            register("CanIncludeInClipboardHistory"),
            &0u32.to_le_bytes(),
        )?;
        put(
            opened,
            register("CanUploadToCloudClipboard"),
            &0u32.to_le_bytes(),
        )?;
        put(opened, u32::from(CF_UNICODETEXT), utf16)
    }

    pub fn copy_secret(text: &str) -> Result<u32> {
        let utf16: Zeroizing<Vec<u8>> = Zeroizing::new(
            text.encode_utf16()
                .chain(iter::once(0))
                .flat_map(u16::to_le_bytes)
                .collect(),
        );
        let opened = Opened::new()?;
        if let Err(err) = fill(&opened, &utf16) {
            // Never leave part of a copy behind, such as the text without
            // the formats that keep it out of history.
            // SAFETY: the clipboard is open (held by `opened`).
            unsafe { EmptyClipboard() };
            return Err(err);
        }
        drop(opened);
        // Read after closing: Windows moves the sequence on when the
        // clipboard closes after a change, so a value read while it is open is
        // already stale and the clear would never match. Another program's
        // copy in the instant between the close and this read would be taken
        // as ours; that window is accepted.
        // SAFETY: no inputs; reads a counter.
        let sequence = unsafe { GetClipboardSequenceNumber() };
        Ok(sequence)
    }

    pub fn clear_if_unchanged(sequence: u32) -> Result<bool> {
        let _opened = Opened::new()?;
        // Compared while the clipboard is open, so a copy made between the
        // check and the clear is never emptied.
        // SAFETY: no inputs; reads a counter.
        if unsafe { GetClipboardSequenceNumber() } != sequence {
            return Ok(false);
        }
        // SAFETY: the clipboard is open (held by `_opened`).
        if unsafe { EmptyClipboard() } == 0 {
            return Err(Error::Io(std::io::Error::last_os_error()));
        }
        Ok(true)
    }

    #[cfg(test)]
    mod tests {
        use windows_sys::Win32::System::DataExchange::IsClipboardFormatAvailable;

        use super::*;

        /// Uses the real clipboard: the CI runner's, or that of whoever runs
        /// the tests.
        #[test]
        fn a_copy_carries_every_exclusion_format_and_clears_by_its_sequence() {
            let sequence = copy_secret("salted clipboard test").unwrap();

            for name in [
                "ExcludeClipboardContentFromMonitorProcessing",
                "CanIncludeInClipboardHistory",
                "CanUploadToCloudClipboard",
            ] {
                // SAFETY: no pointers; asks about one format.
                let there = unsafe { IsClipboardFormatAvailable(register(name)) };
                assert_ne!(there, 0, "{name}");
            }
            assert!(clear_if_unchanged(sequence).unwrap());
            // The clear moved the sequence on: there is nothing to clear twice.
            assert!(!clear_if_unchanged(sequence).unwrap());
        }
    }
}

#[cfg(target_os = "macos")]
mod imp {
    use objc2::runtime::ProtocolObject;
    use objc2_app_kit::{
        NSPasteboard, NSPasteboardContentsOptions, NSPasteboardItem, NSPasteboardWriting,
    };
    use objc2_foundation::{NSArray, NSString};

    use crate::{Error, Result};

    /// Plain text's type (`NSPasteboardTypeString`), spelled out so no extern
    /// static has to be read.
    const TEXT: &str = "public.utf8-plain-text";
    /// http://nspasteboard.org markers: Concealed asks clipboard managers not
    /// to show or keep the value, Transient not to record it at all.
    const MARKERS: [&str; 2] = [
        "org.nspasteboard.ConcealedType",
        "org.nspasteboard.TransientType",
    ];

    // `changeCount` is an NSInteger; only its low 32 bits fit the sequence
    // slot, which is plenty to tell one copy from the next.
    fn count(board: &NSPasteboard) -> u32 {
        board.changeCount() as u32
    }

    pub fn copy_secret(text: &str) -> Result<u32> {
        let board = NSPasteboard::generalPasteboard();
        // Clears the pasteboard and keeps what follows on this Mac, out of
        // Universal Clipboard (Handoff).
        board.prepareForNewContentsWithOptions(NSPasteboardContentsOptions::CurrentHostOnly);
        // One item holds the text and both markers and is written in one
        // call, so no clipboard manager sees the text without them.
        // NOTE: the NSString copy is released, not wiped; AppKit keeps its
        // own copy on the pasteboard anyway until the clear.
        let item = NSPasteboardItem::new();
        let empty = NSString::from_str("");
        let filled = item.setString_forType(&NSString::from_str(text), &NSString::from_str(TEXT))
            && MARKERS
                .iter()
                .all(|marker| item.setString_forType(&empty, &NSString::from_str(marker)));
        let writer = ProtocolObject::<dyn NSPasteboardWriting>::from_ref(&*item);
        if !filled || !board.writeObjects(&NSArray::from_slice(&[writer])) {
            board.clearContents();
            return Err(Error::Io(std::io::Error::other(
                "macOS refused to put the value on the clipboard",
            )));
        }
        Ok(count(&board))
    }

    pub fn clear_if_unchanged(sequence: u32) -> Result<bool> {
        let board = NSPasteboard::generalPasteboard();
        if count(&board) != sequence {
            return Ok(false);
        }
        board.clearContents();
        Ok(true)
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        /// Uses the real pasteboard: the CI runner's, or that of whoever
        /// runs the tests.
        #[test]
        fn a_copy_carries_both_markers_and_clears_by_its_change_count() {
            let sequence = copy_secret("salted clipboard test").unwrap();
            let board = NSPasteboard::generalPasteboard();
            let has = |kind: &str| board.stringForType(&NSString::from_str(kind)).is_some();

            assert!(has(TEXT));
            for marker in MARKERS {
                assert!(has(marker), "{marker}");
            }
            assert!(clear_if_unchanged(sequence).unwrap());
            assert!(!has(TEXT));
        }
    }
}

#[cfg(all(unix, not(target_os = "macos")))]
mod imp {
    use std::{
        hash::{DefaultHasher, Hash, Hasher},
        sync::{Mutex, PoisonError},
    };

    use arboard::Clipboard;
    #[cfg(target_os = "linux")]
    use arboard::SetExtLinux;
    use zeroize::Zeroizing;

    use crate::{Error, Result};

    /// Kept for the life of the app: on Linux the copied text is served by this
    /// process, so dropping the clipboard would take the copy away with it.
    static CLIPBOARD: Mutex<Option<Clipboard>> = Mutex::new(None);

    fn failed(err: arboard::Error) -> Error {
        Error::Io(std::io::Error::other(err.to_string()))
    }

    /// X11 and Wayland hand out no clipboard sequence number, so the "sequence"
    /// is a fingerprint of the copied text: the clear empties the clipboard only
    /// while it still holds that same text.
    fn fingerprint(text: &str) -> u32 {
        let mut hasher = DefaultHasher::new();
        text.hash(&mut hasher);
        // Only the low 32 bits fit the sequence slot; that is enough to tell copies apart.
        hasher.finish() as u32
    }

    fn with_clipboard<T>(
        work: impl FnOnce(&mut Clipboard) -> std::result::Result<T, arboard::Error>,
    ) -> Result<T> {
        let mut slot = CLIPBOARD.lock().unwrap_or_else(PoisonError::into_inner);
        let clipboard = match slot.take() {
            Some(clipboard) => slot.insert(clipboard),
            None => slot.insert(Clipboard::new().map_err(failed)?),
        };
        let result = work(clipboard);
        if result.is_err() {
            // A broken connection stays broken: open a fresh clipboard next time.
            *slot = None;
        }
        result.map_err(failed)
    }

    pub fn copy_secret(text: &str) -> Result<u32> {
        with_clipboard(|clipboard| {
            // Asks clipboard managers not to keep it: the KDE password-manager
            // hint (x-kde-passwordManagerHint = secret). arboard offers it on Linux only.
            #[cfg(target_os = "linux")]
            let set = clipboard.set().exclude_from_history();
            #[cfg(not(target_os = "linux"))]
            let set = clipboard.set();
            set.text(text)
        })?;
        Ok(fingerprint(text))
    }

    pub fn clear_if_unchanged(sequence: u32) -> Result<bool> {
        with_clipboard(|clipboard| match clipboard.get_text() {
            Ok(text) => {
                let text = Zeroizing::new(text);
                if fingerprint(&text) == sequence {
                    clipboard.clear().map(|()| true)
                } else {
                    Ok(false)
                }
            }
            // There is no text on the clipboard: not ours to clear.
            Err(_) => Ok(false),
        })
    }
}
