//! Files the person picks: backups and release downloads.

use std::{
    fs::File,
    io::ErrorKind,
    path::{Path, PathBuf},
};

use salted_core::{read_capped, release};
use tauri::{AppHandle, WebviewWindow};

use crate::{
    blocking, dialog,
    dto::{self, Failure},
    file_dialog::Purpose,
    verified,
};

/// What the Save dialog suggests for a backup.
const BACKUP_NAME: &str = "salted-backup.salted";
/// A release file larger than this is not one of ours.
const MAX_DOWNLOAD_BYTES: u64 = 1024 * 1024 * 1024;
/// `SHA512SUMS.txt` and its signature are a few KiB.
const MAX_SUMS_BYTES: u64 = 1024 * 1024;
const SUMS: &str = "SHA512SUMS.txt";
const SUMS_SIG: &str = "SHA512SUMS.txt.sig";

/// Shows an Open dialog and remembers the file. `purpose` is `backup`.
/// Returns the path to display, or `None` when cancelled.
#[tauri::command]
pub async fn choose_file(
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

/// Asks for the master password again, then where to save, then writes the
/// encrypted backup. Returns the path written, or `None` when cancelled.
/// A place inside the data folder is refused with core's message.
#[tauri::command]
pub async fn export_backup(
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
    let mut bytes = read_capped(File::open(path).map_err(failed)?, cap).map_err(failed)?;
    if bytes.len() as u64 > cap {
        return Err(Failure::new(
            "bad-signature",
            format!("{} is too large to be part of a release.", path.display()),
        ));
    }
    Ok(std::mem::take(&mut *bytes))
}

/// Checks a downloaded release file against the signed `SHA512SUMS.txt`
/// beside it, with the release key built into this app. Needs no vault.
/// Returns the file name checked, or `None` when cancelled.
#[tauri::command]
pub async fn verify_download(
    app: AppHandle,
    window: WebviewWindow,
) -> Result<Option<String>, Failure> {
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

#[cfg(test)]
mod tests {
    use std::{fs, process};

    use super::*;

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
}
