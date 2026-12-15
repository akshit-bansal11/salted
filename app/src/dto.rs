//! What crosses to the page. No value, key or password is ever in here except
//! where a field says so: a revealed value, a generated password, a new
//! recovery key shown once, and the text of the note the page opened.

use std::path::Path;

use salted_core::{Error, IssuedKey, Note, NoteInfo, Session};
use serde::Serialize;

#[derive(Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Status {
    pub vault_path: String,
    pub exists: bool,
    pub unlocked: bool,
    pub lockout_secs: u64,
    pub recovery: bool,
    pub problem: String,
    /// The Saltcellar-era vault copied in at start, shown once; empty if none.
    pub migrated_from: String,
    /// A recovery key was issued that nobody confirmed seeing.
    pub recovery_unconfirmed: bool,
    /// The `.bak` still opens with a retired recovery key; it goes at the next save.
    pub backup_pending: bool,
}

/// One entry, without its value. The value's length is not sent either: the
/// page shows the same mask for every hidden value.
#[derive(Clone, PartialEq, Eq, Serialize)]
pub struct Row {
    pub project: String,
    pub key: String,
    pub updated: u64,
}

#[derive(Clone, PartialEq, Eq, Serialize)]
pub struct Project {
    pub name: String,
    pub count: usize,
}

#[derive(Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Snapshot {
    pub rows: Vec<Row>,
    pub projects: Vec<Project>,
    /// Most recently changed first; never a note's text.
    pub notes: Vec<NoteInfo>,
    pub has_recovery: bool,
    /// After a save: whether the key was new.
    pub saved: Option<bool>,
}

impl Snapshot {
    /// `has_recovery` comes from the caller, which knows it without reading
    /// the vault: reading takes the file lock, which another window may hold
    /// for seconds.
    pub fn new(session: &Session, has_recovery: bool) -> Self {
        Self {
            rows: session
                .entries()
                .iter()
                .map(|entry| Row {
                    project: entry.project.clone(),
                    key: entry.key.clone(),
                    updated: entry.updated,
                })
                .collect(),
            projects: session
                .projects()
                .into_iter()
                .map(|(name, count)| Project { name, count })
                .collect(),
            notes: session.notes(),
            has_recovery,
            saved: None,
        }
    }
}

/// The note the page opened, text included.
#[derive(Serialize)]
pub struct NoteText {
    pub id: String,
    pub title: String,
    pub text: String,
    pub updated: u64,
}

impl From<&Note> for NoteText {
    fn from(note: &Note) -> Self {
        Self {
            id: note.id.clone(),
            title: note.title.clone(),
            text: note.text.clone(),
            updated: note.updated,
        }
    }
}

#[derive(Serialize)]
pub struct Created {
    pub snapshot: Snapshot,
    pub id: String,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Imported {
    pub snapshot: Snapshot,
    pub id: String,
    /// The file's name only, never its folder.
    pub file_name: String,
    /// UTF-8 length of the text imported.
    pub bytes: usize,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Opened {
    pub snapshot: Snapshot,
    /// A new recovery key, shown once.
    pub recovery_key: Option<String>,
    /// Names that key to `confirm_recovery`; not secret.
    pub recovery_token: Option<String>,
    /// The key replaces one the format upgrade retired: the page says so.
    pub upgraded: bool,
    /// After `create` or `restore`: the file name, never the full path, an
    /// orphaned `vault.salted.bak` was renamed to in the data folder.
    pub kept_backup: Option<String>,
}

impl Opened {
    pub fn new(snapshot: Snapshot, issued: Option<IssuedKey>, kept_backup: Option<&Path>) -> Self {
        let issued = issued.map(Issued::from);
        let (recovery_key, recovery_token) = match issued {
            Some(Issued {
                recovery_key,
                recovery_token,
            }) => (Some(recovery_key), Some(recovery_token)),
            None => (None, None),
        };
        Self {
            snapshot,
            recovery_key,
            recovery_token,
            upgraded: false,
            kept_backup: kept_backup.map(file_name),
        }
    }
}

/// A new recovery key, shown once, and the token that confirms it.
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Issued {
    pub recovery_key: String,
    pub recovery_token: String,
}

impl From<IssuedKey> for Issued {
    fn from(issued: IssuedKey) -> Self {
        Self {
            recovery_key: issued.key.as_str().to_owned(),
            recovery_token: issued.token,
        }
    }
}

#[derive(Serialize)]
pub struct Generated {
    /// The generated password, shown before it is used.
    pub value: String,
    pub bits: u32,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Failure {
    pub code: &'static str,
    pub message: String,
    pub wait_ms: u64,
}

impl Failure {
    pub fn new(code: &'static str, message: impl Into<String>) -> Self {
        Self {
            code,
            message: message.into(),
            wait_ms: 0,
        }
    }

    pub fn locked() -> Self {
        Self::new("locked", "The vault is locked. Unlock it to continue.")
    }

    pub fn io(message: impl Into<String>) -> Self {
        Self::new("io", message)
    }
}

impl From<Error> for Failure {
    fn from(err: Error) -> Self {
        let message = err.to_string();
        let code = match &err {
            Error::WrongPassword { wait, .. } => {
                return Self {
                    code: "wrong-password",
                    message,
                    wait_ms: u64::try_from(wait.as_millis()).unwrap_or(u64::MAX),
                };
            }
            Error::LockedOut { .. } => "locked-out",
            Error::Stale => "stale",
            Error::NoRecovery => "no-recovery",
            Error::BadRecoveryKey => "bad-recovery-key",
            Error::NoVault => "no-vault",
            Error::VaultExists => "exists",
            Error::NotFound { .. } => "not-found",
            Error::NoteNotFound => "note-not-found",
            Error::NoteConflict => "note-conflict",
            Error::InvalidName(_) => "invalid-name",
            Error::WeakPassword(_) => "weak-password",
            Error::TooLarge(_) => "too-large",
            Error::Corrupt(_) => "corrupt",
            Error::Unsupported(_) => "unsupported",
            Error::Emptied(_) => "io",
            Error::BadSignature(_) => "bad-signature",
            Error::NoReleaseKey => "no-release-key",
            Error::Io(_) => "io",
        };
        Self::new(code, message)
    }
}

/// The last part of `path`, for a message that must not show the folder.
pub fn file_name(path: &Path) -> String {
    path.file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_default()
}

/// The longest file name, before `.txt`, a note title becomes.
const MAX_NOTE_FILE_CHARS: usize = 100;

/// A note title as the name the Save dialog suggests: `\ / : * ? " < > |`
/// and control characters become `_`, then at most 100 characters, whose
/// trailing dots and spaces (which Windows drops) become `_`, then `.txt`.
/// `note.txt` when nothing is left.
pub fn note_file_name(title: &str) -> String {
    let unsafe_char = |c: char| c.is_control() || r#"\/:*?"<>|"#.contains(c);
    let mut name: Vec<char> = title
        .chars()
        .map(|c| if unsafe_char(c) { '_' } else { c })
        .take(MAX_NOTE_FILE_CHARS)
        .collect();
    for c in name.iter_mut().rev() {
        if !matches!(*c, '.' | ' ') {
            break;
        }
        *c = '_';
    }
    if name.is_empty() {
        return "note.txt".to_owned();
    }
    let name: String = name.into_iter().collect();
    let prefix = if is_device_name(&name) { "_" } else { "" };
    format!("{prefix}{name}.txt")
}

/// CON, PRN, AUX, NUL, COM0-9 and LPT0-9, in any case, alone or before a
/// dot: Windows opens a device for such a name, not a file.
fn is_device_name(name: &str) -> bool {
    let stem = name.split('.').next().unwrap_or(name).to_ascii_uppercase();
    let numbered = |prefix: &str| {
        stem.strip_prefix(prefix)
            .is_some_and(|rest| rest.len() == 1 && rest.as_bytes()[0].is_ascii_digit())
    };
    matches!(stem.as_str(), "CON" | "PRN" | "AUX" | "NUL") || numbered("COM") || numbered("LPT")
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use super::*;

    #[test]
    fn kept_backup_is_shown_as_its_file_name_only() {
        let kept = PathBuf::from("data")
            .join("Salted")
            .join("vault.salted.bak.orphan-1765000000");

        assert_eq!(file_name(&kept), "vault.salted.bak.orphan-1765000000");
    }

    #[test]
    fn a_refused_export_keeps_core_s_message() {
        let refused = "Save the backup outside Salted's data folder.";

        let failure = Failure::from(Error::Unsupported(refused));

        assert_eq!(failure.code, "unsupported");
        assert_eq!(failure.message, Error::Unsupported(refused).to_string());
        assert!(failure.message.contains(refused));
    }

    #[test]
    fn a_note_title_becomes_a_safe_file_name() {
        assert_eq!(note_file_name("Wi-Fi: a/b"), "Wi-Fi_ a_b.txt");
        assert_eq!(note_file_name(r#"a\b*c?d"e<f>g|h"#), "a_b_c_d_e_f_g_h.txt");
        assert_eq!(note_file_name("tab\there\u{7f}"), "tab_here_.txt");
        assert_eq!(note_file_name("ends with. ."), "ends with___.txt");
        assert_eq!(note_file_name(""), "note.txt");
    }

    #[test]
    fn a_windows_device_name_never_becomes_the_file_name() {
        for (title, name) in [
            ("CON", "_CON.txt"),
            ("nul.tar", "_nul.tar.txt"),
            ("Com7", "_Com7.txt"),
            ("lpt0.log", "_lpt0.log.txt"),
            ("aux", "_aux.txt"),
            ("prn", "_prn.txt"),
            ("COM10", "COM10.txt"),
            ("Console", "Console.txt"),
        ] {
            assert_eq!(note_file_name(title), name);
        }
    }

    #[test]
    fn a_long_note_title_is_cut_to_100_characters() {
        let name = note_file_name(&"é".repeat(150));

        assert_eq!(name.chars().count(), MAX_NOTE_FILE_CHARS + 4);
        assert!(name.ends_with("é.txt"));
    }

    #[test]
    fn note_errors_map_to_the_contract_s_codes() {
        let conflict = Failure::from(Error::NoteConflict);
        let message = "This note was changed in another window.";

        assert_eq!(conflict.code, "note-conflict");
        assert_eq!(conflict.message, message);
        assert_eq!(Failure::from(Error::NoteNotFound).code, "note-not-found");
        let codes = [
            (Error::InvalidName("x".into()), "invalid-name"),
            (Error::TooLarge("x".into()), "too-large"),
            (Error::Unsupported("x"), "unsupported"),
            (Error::Io(std::io::Error::other("x")), "io"),
        ];
        for (err, code) in codes {
            assert_eq!(Failure::from(err).code, code);
        }
    }
}
