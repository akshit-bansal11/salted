//! The native Save and Open dialogs, called directly: the page keeps no
//! filesystem access, and the path chosen stays on this side.

use std::path::PathBuf;

use tauri::WebviewWindow;

/// What a dialog is for, which sets its file filter.
#[derive(Clone, Copy)]
pub enum Purpose {
    /// Where to save a backup of this vault.
    SaveBackup,
    /// A backup of this vault to restore.
    OpenBackup,
    /// A downloaded release file to check.
    OpenDownload,
    /// Where to save a note as plain text.
    SaveNote,
    /// A plain text file to import as a note.
    OpenText,
}

impl Purpose {
    /// Filter label and extensions, the first one the default; `None` for
    /// any file. Restore still accepts backups saved before the rename.
    fn filter(self) -> Option<(&'static str, &'static [&'static str])> {
        match self {
            Self::SaveBackup => Some(("Salted backup", &["salted"])),
            Self::OpenBackup => Some(("Salted backup", &["salted", "saltcellar"])),
            Self::OpenDownload => None,
            Self::SaveNote | Self::OpenText => Some(("Text", &["txt"])),
        }
    }

    fn saves(self) -> bool {
        matches!(self, Self::SaveBackup | Self::SaveNote)
    }
}

/// `Ok(None)` when the person cancels. `Err` says why the dialog could not
/// open, so a failure never looks like a cancel.
pub fn choose(
    window: &WebviewWindow,
    purpose: Purpose,
    suggested: &str,
) -> Result<Option<PathBuf>, String> {
    imp::run(window, purpose, suggested)
}

#[cfg(windows)]
mod imp {
    use std::{ffi::OsString, os::windows::ffi::OsStringExt, path::PathBuf, ptr};

    use tauri::WebviewWindow;
    use windows_sys::Win32::UI::Controls::Dialogs::{
        CommDlgExtendedError, FNERR_BUFFERTOOSMALL, GetOpenFileNameW, GetSaveFileNameW,
        OFN_DONTADDTORECENT, OFN_EXPLORER, OFN_FILEMUSTEXIST, OFN_NOCHANGEDIR, OFN_OVERWRITEPROMPT,
        OFN_PATHMUSTEXIST, OPENFILENAMEW,
    };

    use super::Purpose;

    /// Long paths are allowed on Windows 10 and later.
    const MAX_PATH_UNITS: usize = 32 * 1024;

    fn wide(text: &str) -> Vec<u16> {
        text.encode_utf16().collect()
    }

    pub fn run(
        window: &WebviewWindow,
        purpose: Purpose,
        initial: &str,
    ) -> Result<Option<PathBuf>, String> {
        let save = purpose.saves();
        // "Label (*.a;*.b)\0*.a;*.b\0All files\0*.*\0\0"
        let filter_text = match purpose.filter() {
            Some((label, exts)) => {
                let patterns = exts
                    .iter()
                    .map(|ext| format!("*.{ext}"))
                    .collect::<Vec<_>>()
                    .join(";");
                format!("{label} ({patterns})\0{patterns}\0All files\0*.*\0\0")
            }
            None => "All files\0*.*\0\0".to_owned(),
        };
        let filter = wide(&filter_text);
        let extension = wide(&format!(
            "{}\0",
            purpose
                .filter()
                .and_then(|(_, exts)| exts.first())
                .unwrap_or(&"")
        ));
        let mut buffer = vec![0u16; MAX_PATH_UNITS];
        for (slot, unit) in buffer.iter_mut().zip(initial.encode_utf16()) {
            *slot = unit;
        }
        // Owned by the app window, so the dialog is modal to it.
        let owner = window.hwnd().map_or(ptr::null_mut(), |hwnd| hwnd.0);

        // SAFETY: every field of OPENFILENAMEW is an integer, a pointer or an
        // optional function pointer, for all of which zero is valid.
        let mut dialog: OPENFILENAMEW = unsafe { std::mem::zeroed() };
        dialog.lStructSize = size_of::<OPENFILENAMEW>() as u32;
        dialog.hwndOwner = owner;
        dialog.lpstrFilter = filter.as_ptr();
        dialog.lpstrFile = buffer.as_mut_ptr();
        dialog.nMaxFile = MAX_PATH_UNITS as u32;
        if save {
            dialog.lpstrDefExt = extension.as_ptr();
        }
        // OFN_DONTADDTORECENT: vault and backup names stay out of Recent.
        dialog.Flags = OFN_EXPLORER
            | OFN_NOCHANGEDIR
            | OFN_DONTADDTORECENT
            | OFN_PATHMUSTEXIST
            | if save {
                OFN_OVERWRITEPROMPT
            } else {
                OFN_FILEMUSTEXIST
            };

        // SAFETY: `dialog` points at buffers that outlive the call, and
        // `nMaxFile` is the length of `buffer`.
        let chosen = unsafe {
            if save {
                GetSaveFileNameW(&mut dialog)
            } else {
                GetOpenFileNameW(&mut dialog)
            }
        };
        if chosen == 0 {
            // Zero is both a cancel and a failure; only a failure sets this.
            // SAFETY: no inputs; reads this thread's last dialog error.
            return match unsafe { CommDlgExtendedError() } {
                0 => Ok(None),
                FNERR_BUFFERTOOSMALL => Err("the chosen path is too long.".to_owned()),
                code => Err(format!("Windows reported error {code:#06x}.")),
            };
        }
        let len = buffer
            .iter()
            .position(|&unit| unit == 0)
            .ok_or_else(|| "the chosen path is too long.".to_owned())?;
        Ok(Some(PathBuf::from(OsString::from_wide(&buffer[..len]))))
    }
}

#[cfg(not(windows))]
mod imp {
    use std::path::PathBuf;

    use rfd::FileDialog;
    use tauri::WebviewWindow;

    use super::Purpose;

    /// On Linux rfd uses GTK 3 (its `gtk3` feature), which Tauri already
    /// links: no portal or zenity to install. GTK's file chooser goes
    /// through the portal by itself inside Flatpak.
    ///
    /// Thread: rfd runs every GTK dialog, sync or async, on its own GTK
    /// thread and blocks the caller until it closes. So on Linux this is
    /// called from the blocking pool, never from the main thread, whose
    /// event loop must keep running meanwhile (see `dialog` in main.rs).
    /// macOS needs the main thread for its panel.
    pub fn run(
        window: &WebviewWindow,
        purpose: Purpose,
        initial: &str,
    ) -> Result<Option<PathBuf>, String> {
        // Owned by the app window, so the dialog is modal to it.
        let mut dialog = FileDialog::new().set_parent(window);
        if let Some((label, exts)) = purpose.filter() {
            dialog = dialog.add_filter(label, exts);
        }
        // "All files" too: a file saved without its extension must still
        // open. rfd turns "*" into the pattern "*", which matches every name.
        dialog = dialog.add_filter("All files", &["*"]);
        Ok(if purpose.saves() {
            dialog.set_file_name(initial).save_file()
        } else {
            dialog.pick_file()
        })
    }
}
