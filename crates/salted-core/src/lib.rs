//! salted-core: the only code that touches cryptography, randomness or
//! the vault file. The desktop app is a thin shell over this crate.
//!
//! No primitive is implemented here. AES-256-GCM, HKDF-SHA-512, Argon2id,
//! Ed25519, ML-DSA-87, SHA-512 and (to read format v1 only)
//! XChaCha20-Poly1305 come from their crates; this crate only decides what is
//! sealed under which key, with which associated data. See docs/DESIGN.md.

pub mod clipboard;
mod crypto;
mod error;
mod format;
mod generator;
mod lockout;
mod names;
mod notes;
mod password;
pub mod release;
mod shred;
mod store;
mod vault;

pub use error::{Error, Result};
pub use generator::{Charsets, MAX_LENGTH, MIN_LENGTH, generate as generate_password};
pub use notes::{MAX_TEXT_BYTES, MAX_TITLE_CHARS, Note, NoteInfo};
pub use password::MAX_PASSWORD_CHARS;
pub use shred::{FileStamp, read_text_file};
pub use store::Store;
pub use vault::{ChangeKind, Entry, IssuedKey, NewVault, RecoveryKey, Session, check_new_master};

/// Entry points for the fuzz targets and benchmarks. Not part of the app's API.
#[doc(hidden)]
pub mod testing {
    /// Parses a vault file of format v1 or v2; must never panic, whatever the bytes.
    pub fn parse_vault(bytes: &[u8]) -> bool {
        crate::format::VaultFile::parse(bytes).is_ok()
    }

    /// Parses a recovery key as typed; must never panic.
    pub fn parse_recovery(text: &str) -> bool {
        crate::crypto::parse_recovery_key(text).is_some()
    }

    /// Verifies a release signature against a public key; must never panic.
    pub fn verify_release(public_key: &[u8], message: &[u8], signature: &[u8]) -> bool {
        crate::release::verify(public_key, message, signature).is_ok()
    }
}
