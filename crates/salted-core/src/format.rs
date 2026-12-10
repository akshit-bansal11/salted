//! The vault file, `vault.salted`, byte by byte. All integers little-endian.
//! Version 2 is written; versions 1 and 2 are read.
//!
//! ```text
//! offset  size   field
//!      0     8   magic "SALTCELR"
//!      8     2   format version (2)
//!     10     4   Argon2id memory, KiB
//!     14     4   Argon2id passes
//!     18     4   Argon2id lanes
//!     22     1   slot count n (1 or 2)
//!     23  109·n  slots: kind (1 password, 2 recovery) | Argon2id salt 16 |
//!                HKDF salt 32 | GCM nonce 12 | data key sealed with
//!                AES-256-GCM: 32 + tag 16
//!      …    32   body HKDF salt
//!      …    12   body GCM nonce
//!      …     4   body length L
//!      …     L   body: the entries, sealed under the data key
//! ```
//!
//! Every seal in v2 uses its own AES-256-GCM key, `HKDF-SHA-512(key, its
//! salt, a label)`, so no key ever meets a second nonce.
//!
//! Version 1 (read only) is the same with XChaCha20-Poly1305: each slot is
//! kind | salt 16 | nonce 24 | sealed key 48 (89 bytes), and the body has a
//! 24-byte nonce in place of salt and nonce.
//!
//! Each slot's associated data is the 22-byte fixed header (version
//! included), its kind and its Argon2id salt, so lowering a cost, swapping a
//! salt or changing the version makes the slot fail to open. The body's
//! associated data is every byte before the body's seal parameters: the whole
//! header and every slot. Any edit anywhere fails authentication; nothing
//! ever opens weakened. Any version other than 1 or 2 is refused before a
//! key is derived.

use crate::{
    Error, Result,
    crypto::{KEY_LEN, KdfParams, SALT_LEN, TAG_LEN, V1_NONCE_LEN, V2_PARAMS_LEN},
    error::corrupt,
};

/// Frozen format identifier: predates the rename to Salted and stays, so every v1 file opens.
pub const MAGIC: &[u8; 8] = b"SALTCELR";
const FIXED_LEN: usize = 22;
pub const WRAPPED_LEN: usize = KEY_LEN + TAG_LEN;
/// Far beyond any real vault (each value is capped at 64 KiB). A bigger file
/// is not a vault, and is never read into memory.
pub const MAX_FILE_BYTES: u64 = 64 * 1024 * 1024;

/// The file format. Only `V2` is ever written.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Version {
    /// XChaCha20-Poly1305, read only. Upgraded to v2 on the first unlock.
    V1 = 1,
    /// AES-256-GCM under per-seal HKDF-SHA-512 keys.
    V2 = 2,
}

impl Version {
    /// The bytes each seal stores beside its ciphertext.
    pub const fn params_len(self) -> usize {
        match self {
            Self::V1 => V1_NONCE_LEN,
            Self::V2 => V2_PARAMS_LEN,
        }
    }

    fn slot_len(self) -> usize {
        1 + SALT_LEN + self.params_len() + WRAPPED_LEN
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SlotKind {
    Password = 1,
    Recovery = 2,
}

/// The data key, sealed under one key that may open the vault.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Slot {
    pub kind: SlotKind,
    /// Argon2id salt.
    pub salt: [u8; SALT_LEN],
    /// The seal's parameters: `version.params_len()` bytes.
    pub params: Vec<u8>,
    pub wrapped: [u8; WRAPPED_LEN],
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct VaultFile {
    pub version: Version,
    pub kdf: KdfParams,
    pub slots: Vec<Slot>,
    /// The body seal's parameters: `version.params_len()` bytes.
    pub body_params: Vec<u8>,
    pub body: Vec<u8>,
}

fn fixed_header(version: Version, kdf: KdfParams) -> [u8; FIXED_LEN] {
    let mut out = [0u8; FIXED_LEN];
    out[..8].copy_from_slice(MAGIC);
    out[8..10].copy_from_slice(&(version as u16).to_le_bytes());
    out[10..14].copy_from_slice(&kdf.m_kib.to_le_bytes());
    out[14..18].copy_from_slice(&kdf.t.to_le_bytes());
    out[18..22].copy_from_slice(&kdf.p.to_le_bytes());
    out
}

/// Associated data for a slot: the fixed header, its kind and its salt.
pub fn slot_aad(
    version: Version,
    kdf: KdfParams,
    kind: SlotKind,
    salt: &[u8; SALT_LEN],
) -> Vec<u8> {
    let mut aad = fixed_header(version, kdf).to_vec();
    aad.push(kind as u8);
    aad.extend_from_slice(salt);
    aad
}

impl VaultFile {
    pub fn slot(&self, kind: SlotKind) -> Option<&Slot> {
        self.slots.iter().find(|slot| slot.kind == kind)
    }

    /// Every byte before the body's seal parameters, which is also the
    /// body's associated data.
    pub fn prefix(&self) -> Vec<u8> {
        let mut out =
            Vec::with_capacity(FIXED_LEN + 1 + self.version.slot_len() * self.slots.len());
        out.extend_from_slice(&fixed_header(self.version, self.kdf));
        // At most two slots, enforced by every constructor and by `parse`.
        out.push(self.slots.len() as u8);
        for slot in &self.slots {
            out.push(slot.kind as u8);
            out.extend_from_slice(&slot.salt);
            out.extend_from_slice(&slot.params);
            out.extend_from_slice(&slot.wrapped);
        }
        out
    }

    pub fn encode(&self) -> Vec<u8> {
        let mut out = self.prefix();
        out.extend_from_slice(&self.body_params);
        // The body is bounded by the 64 MiB cap, so it fits in a u32.
        out.extend_from_slice(&(self.body.len() as u32).to_le_bytes());
        out.extend_from_slice(&self.body);
        out
    }

    /// Reads a vault file of version 1 or 2. Never panics: every length is
    /// checked first, and this is the target the fuzzer drives.
    pub fn parse(bytes: &[u8]) -> Result<Self> {
        let mut r = Reader(bytes);
        if r.take(8)? != MAGIC {
            return Err(corrupt("This file is not a Salted vault."));
        }
        let version = match u16::from_le_bytes(r.array()?) {
            1 => Version::V1,
            2 => Version::V2,
            other => {
                return Err(Error::Corrupt(format!(
                    "This vault is format version {other}; this build reads versions 1 and 2."
                )));
            }
        };
        let kdf = KdfParams {
            m_kib: u32::from_le_bytes(r.array()?),
            t: u32::from_le_bytes(r.array()?),
            p: u32::from_le_bytes(r.array()?),
        };
        kdf.check()?;
        let count = r.array::<1>()?[0];
        if !(1..=2).contains(&count) {
            return Err(corrupt("The vault file has a damaged key table."));
        }
        let mut slots = Vec::with_capacity(usize::from(count));
        for _ in 0..count {
            let kind = match r.array::<1>()?[0] {
                1 => SlotKind::Password,
                2 => SlotKind::Recovery,
                _ => return Err(corrupt("The vault file has a damaged key table.")),
            };
            if slots.iter().any(|slot: &Slot| slot.kind == kind) {
                return Err(corrupt("The vault file has a damaged key table."));
            }
            slots.push(Slot {
                kind,
                salt: r.array()?,
                params: r.take(version.params_len())?.to_vec(),
                wrapped: r.array()?,
            });
        }
        if !slots.iter().any(|slot| slot.kind == SlotKind::Password) {
            return Err(corrupt("The vault file has no password slot."));
        }
        let body_params = r.take(version.params_len())?.to_vec();
        let len = u32::from_le_bytes(r.array()?) as usize;
        let body = r.take(len)?.to_vec();
        if !r.0.is_empty() || body.len() < TAG_LEN {
            return Err(corrupt("The vault file is damaged."));
        }
        Ok(Self {
            version,
            kdf,
            slots,
            body_params,
            body,
        })
    }
}

struct Reader<'a>(&'a [u8]);

impl<'a> Reader<'a> {
    fn take(&mut self, n: usize) -> Result<&'a [u8]> {
        if self.0.len() < n {
            return Err(corrupt("The vault file is cut short."));
        }
        let (head, rest) = self.0.split_at(n);
        self.0 = rest;
        Ok(head)
    }

    fn array<const N: usize>(&mut self) -> Result<[u8; N]> {
        self.take(N)?
            .try_into()
            .map_err(|_| corrupt("The vault file is cut short."))
    }
}

#[cfg(test)]
mod tests {
    use proptest::prelude::*;

    use super::*;

    fn sample(version: Version) -> VaultFile {
        let params = |byte: u8| vec![byte; version.params_len()];
        VaultFile {
            version,
            kdf: KdfParams::DEFAULT,
            slots: vec![
                Slot {
                    kind: SlotKind::Password,
                    salt: [1; SALT_LEN],
                    params: params(2),
                    wrapped: [3; WRAPPED_LEN],
                },
                Slot {
                    kind: SlotKind::Recovery,
                    salt: [4; SALT_LEN],
                    params: params(5),
                    wrapped: [6; WRAPPED_LEN],
                },
            ],
            body_params: params(7),
            body: vec![8; 40],
        }
    }

    #[test]
    fn encode_then_parse_is_identity_for_both_versions() {
        for version in [Version::V1, Version::V2] {
            let file = sample(version);

            assert_eq!(VaultFile::parse(&file.encode()).unwrap(), file);
        }
    }

    #[test]
    fn layout_matches_the_documented_offsets() {
        let v2 = sample(Version::V2).encode();
        let v1 = sample(Version::V1).encode();

        assert_eq!(&v2[..8], MAGIC);
        assert_eq!(&v2[8..10], &[2, 0]);
        assert_eq!(v2[22], 2);
        assert_eq!(v2.len(), 23 + 2 * 109 + 32 + 12 + 4 + 40);
        assert_eq!(&v1[8..10], &[1, 0]);
        assert_eq!(v1.len(), 23 + 2 * 89 + 24 + 4 + 40);
    }

    #[test]
    fn other_magic_or_version_is_refused() {
        let mut bytes = sample(Version::V2).encode();
        bytes[0] = b'X';
        assert!(VaultFile::parse(&bytes).is_err());

        for version in [0u16, 3, u16::MAX] {
            let mut bytes = sample(Version::V2).encode();
            bytes[8..10].copy_from_slice(&version.to_le_bytes());
            assert!(matches!(VaultFile::parse(&bytes), Err(Error::Corrupt(_))));
        }
    }

    /// A v2 file relabelled as v1 is read with v1's lengths, which do not
    /// fit, so it is refused before any key is derived.
    #[test]
    fn a_v2_file_relabelled_as_v1_does_not_parse() {
        let mut bytes = sample(Version::V2).encode();
        bytes[8..10].copy_from_slice(&1u16.to_le_bytes());

        assert!(VaultFile::parse(&bytes).is_err());
    }

    #[test]
    fn weakened_kdf_settings_are_refused_before_derivation() {
        let mut bytes = sample(Version::V2).encode();
        bytes[10..14].copy_from_slice(&(19u32 * 1024).to_le_bytes());

        assert!(matches!(VaultFile::parse(&bytes), Err(Error::Corrupt(_))));
    }

    #[test]
    fn slot_tables_without_a_password_slot_or_with_duplicates_are_refused() {
        let mut no_password = sample(Version::V2);
        no_password.slots.remove(0);
        let mut twice = sample(Version::V2);
        twice.slots[1].kind = SlotKind::Password;

        assert!(VaultFile::parse(&no_password.encode()).is_err());
        assert!(VaultFile::parse(&twice.encode()).is_err());
    }

    #[test]
    fn trailing_bytes_or_any_truncation_are_refused() {
        for version in [Version::V1, Version::V2] {
            let good = sample(version).encode();
            let mut long = good.clone();
            long.push(0);

            assert!(VaultFile::parse(&long).is_err());
            for len in 0..good.len() {
                assert!(
                    VaultFile::parse(&good[..len]).is_err(),
                    "{version:?} cut to {len} bytes parsed"
                );
            }
        }
    }

    #[test]
    fn slot_aad_changes_with_version_cost_kind_and_salt() {
        let base = slot_aad(
            Version::V2,
            KdfParams::DEFAULT,
            SlotKind::Password,
            &[1; SALT_LEN],
        );
        let cheaper = KdfParams {
            t: 2,
            ..KdfParams::DEFAULT
        };

        assert_ne!(
            base,
            slot_aad(
                Version::V1,
                KdfParams::DEFAULT,
                SlotKind::Password,
                &[1; SALT_LEN]
            )
        );
        assert_ne!(
            base,
            slot_aad(Version::V2, cheaper, SlotKind::Password, &[1; SALT_LEN])
        );
        assert_ne!(
            base,
            slot_aad(
                Version::V2,
                KdfParams::DEFAULT,
                SlotKind::Recovery,
                &[1; SALT_LEN]
            )
        );
        assert_ne!(
            base,
            slot_aad(
                Version::V2,
                KdfParams::DEFAULT,
                SlotKind::Password,
                &[2; SALT_LEN]
            )
        );
    }

    proptest! {
        #[test]
        fn parse_never_panics(bytes in proptest::collection::vec(any::<u8>(), 0..512)) {
            let _ = VaultFile::parse(&bytes);
        }

        #[test]
        fn parse_never_panics_on_a_mutated_valid_file(v2 in any::<bool>(),
                                                      index in any::<usize>(),
                                                      byte in any::<u8>()) {
            let version = if v2 { Version::V2 } else { Version::V1 };
            let mut bytes = sample(version).encode();
            let index = index % bytes.len();
            bytes[index] = byte;
            let _ = VaultFile::parse(&bytes);
        }
    }
}
