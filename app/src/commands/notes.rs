//! Notes: reading, writing, importing a text file and deleting the original.

use std::path::Path;

use salted_core::{Error, MAX_TITLE_CHARS, Session, read_text_file};
use tauri::{AppHandle, State, WebviewWindow};

use crate::{
    AppState, Pending, blocking, dialog,
    dto::{self, Created, Failure, Imported, NoteText, Snapshot},
    file_dialog::Purpose,
    mutate, mutate_with, verified,
};

const NOTHING_TO_SHRED: &str = "Nothing to delete: the imported file is no longer remembered.";
const FROM_DATA_FOLDER: &str =
    "This file is in Salted's own data folder, so it was not imported. Choose a file elsewhere.";

/// A note's text, sent only for the note the page opens.
#[tauri::command(async)]
pub fn read_note(state: State<'_, AppState>, id: String) -> Result<NoteText, Failure> {
    let mut inner = state.lock();
    Ok(NoteText::from(inner.session()?.note(&id)?))
}

#[tauri::command(async)]
pub fn create_note(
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
pub fn update_note(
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
pub fn delete_note(state: State<'_, AppState>, id: String) -> Result<Snapshot, Failure> {
    mutate(&state, |session| session.delete_note(&id))
}

/// Ids of the matching notes; every id for an empty query.
#[tauri::command(async)]
pub fn search_notes(state: State<'_, AppState>, query: String) -> Result<Vec<String>, Failure> {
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
pub async fn import_text_file(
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
        let has_recovery = match read_back(session, &id, &text) {
            Ok(has_recovery) => has_recovery,
            Err(failure) => {
                // Taken out again, so another try does not add a second
                // copy. Best effort: should this fail too, a retry leaves a
                // duplicate note, never a lost one.
                let _ = session.delete_note(&id);
                return Err(failure);
            }
        };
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

/// Re-reads the vault from disk and checks that note `id` holds `text`.
/// Whether the vault has a recovery key, when it does.
fn read_back(session: &mut Session, id: &str, text: &str) -> Result<bool, Failure> {
    let has_recovery = session.refresh()?;
    if session.note(id)?.text != text {
        return Err(Failure::io(
            "The note did not read back from the vault as imported, so keep the original.",
        ));
    }
    Ok(has_recovery)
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
pub fn shred_imported(state: State<'_, AppState>) -> Result<(), Failure> {
    let mut inner = state.lock();
    inner.session()?;
    let Some(pending) = inner.imported.take() else {
        return Err(Failure::new("unsupported", NOTHING_TO_SHRED));
    };
    let session = inner.session()?;
    let shredded = session.shred_imported(&pending.path, &pending.stamp, &pending.note);
    // Its refresh may have read another window's save that the page has not
    // been sent, so the watcher is made to look again and emit what differs.
    inner.seen = None;
    // An emptied original is no longer the file imported: forgotten, since
    // another try could only refuse it.
    if shredded
        .as_ref()
        .is_err_and(|err| !matches!(err, Error::Emptied(_)))
    {
        inner.imported = Some(pending);
    }
    Ok(shredded?)
}

/// The person chose to keep the original file.
#[tauri::command(async)]
pub fn forget_imported(state: State<'_, AppState>) {
    state.lock().imported = None;
}

/// Asks for the master password again, then where to save, then writes the
/// note's text unencrypted; the page has warned first. `false` when
/// cancelled. A place inside the data folder is refused, as for a backup.
#[tauri::command]
pub async fn export_note_plain(
    app: AppHandle,
    window: WebviewWindow,
    id: String,
    master: String,
) -> Result<bool, Failure> {
    let handle = app.clone();
    blocking(app, move |state| {
        verified(state, &master)?;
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

#[cfg(test)]
mod tests {
    use super::*;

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
}
