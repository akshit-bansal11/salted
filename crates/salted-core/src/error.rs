//! Errors shown to the person using the app. No message ever carries a value,
//! a key or a password: a decrypted body that fails to parse is reported as a
//! fixed sentence, never with the parser's message, which can quote input.

use std::{fmt, io, time::Duration};

pub type Result<T> = std::result::Result<T, Error>;

#[derive(Debug)]
pub enum Error {
    NoVault,
    VaultExists,
    /// The master password or recovery key did not open the vault. The caller
    /// sleeps `wait` before answering, which slows guessing at the prompt.
    WrongPassword {
        attempts_left: u32,
        wait: Duration,
    },
    LockedOut {
        remaining: Duration,
    },
    /// The master password was changed by another window, so the key held in
    /// memory no longer opens the file. Unlock again.
    Stale,
    NoRecovery,
    BadRecoveryKey,
    NotFound {
        project: String,
        key: String,
    },
    /// No note has that id: it was deleted, perhaps in another window.
    NoteNotFound,
    /// The note was saved by another window since this one read it.
    NoteConflict,
    InvalidName(String),
    WeakPassword(String),
    TooLarge(String),
    /// The file is not one this build can read, or it was modified.
    Corrupt(String),
    Unsupported(&'static str),
    /// The imported original was written over, at least in part, but not
    /// deleted: it is no longer the file imported, so there is nothing to
    /// retry.
    Emptied(String),
    /// A release signature or checksum did not verify.
    BadSignature(&'static str),
    NoReleaseKey,
    Io(io::Error),
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NoVault => write!(f, "There is no vault yet."),
            Self::VaultExists => write!(f, "A vault already exists here."),
            Self::WrongPassword { attempts_left, .. } => write!(
                f,
                "Wrong password. {attempts_left} attempt(s) left before a 15-minute lock."
            ),
            Self::LockedOut { remaining } => {
                let secs = remaining.as_secs();
                write!(
                    f,
                    "Locked after too many wrong attempts. Try again in {}m {}s.",
                    secs / 60,
                    secs % 60
                )
            }
            Self::Stale => write!(
                f,
                "The master password was changed in another window. Unlock again."
            ),
            Self::NoRecovery => write!(
                f,
                "This vault has no recovery key, so only the master password opens it."
            ),
            Self::BadRecoveryKey => write!(
                f,
                "A recovery key is 52 letters and digits, like ABCD-EFGH-…. Check what you typed."
            ),
            Self::NotFound { project, key } => {
                write!(f, "There is no key '{key}' in project '{project}'.")
            }
            Self::NoteNotFound => write!(
                f,
                "This note no longer exists. It may have been deleted in another window."
            ),
            Self::NoteConflict => write!(f, "This note was changed in another window."),
            Self::InvalidName(why)
            | Self::WeakPassword(why)
            | Self::TooLarge(why)
            | Self::Corrupt(why)
            | Self::Emptied(why) => write!(f, "{why}"),
            Self::Unsupported(what) | Self::BadSignature(what) => write!(f, "{what}"),
            Self::NoReleaseKey => write!(
                f,
                "This build has no release key built in, so it cannot check downloads."
            ),
            Self::Io(err) => write!(f, "{err}"),
        }
    }
}

impl std::error::Error for Error {}

impl From<io::Error> for Error {
    fn from(err: io::Error) -> Self {
        Self::Io(err)
    }
}

pub(crate) fn corrupt(why: &str) -> Error {
    Error::Corrupt(why.to_owned())
}
