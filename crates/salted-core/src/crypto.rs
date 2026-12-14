//! The vault's symmetric primitives, in one file. Nothing here is a new
//! primitive: AES-256-GCM, HKDF-SHA-512, Argon2id and (for reading format v1
//! only) XChaCha20-Poly1305 come from RustCrypto, and the operating system's
//! random number generator from `getrandom`.
//!
//! Why symmetric only: the vault never leaves the device through a key
//! exchange, so there is no public-key step for a quantum computer to break.
//! Grover's algorithm at best halves the strength of a 256-bit key, which
//! leaves about 128 bits. See docs/DESIGN.md, §6 "CNSA 2.0 and post-quantum".

use aes_gcm::{
    Aes256Gcm,
    aead::{Aead, KeyInit, Nonce, Payload},
};
use argon2::{Algorithm, Argon2, Params, Version as ArgonVersion};
// Read-only legacy: XChaCha20-Poly1305 opens format v1 vaults and backups.
// Nothing outside the tests ever seals with it.
use chacha20poly1305::{XChaCha20Poly1305, XNonce};
use hkdf::Hkdf;
use sha2::Sha512;
use zeroize::Zeroizing;

use crate::{Error, Result, format::Version};

pub const KEY_LEN: usize = 32;
/// A key held in memory, zeroed when dropped.
pub type Key = Zeroizing<[u8; KEY_LEN]>;
pub const SALT_LEN: usize = 16;
pub const TAG_LEN: usize = 16;
/// Format v1: XChaCha20-Poly1305's 192-bit nonce.
pub const V1_NONCE_LEN: usize = 24;
/// Format v2: the per-seal HKDF salt, then the 96-bit AES-GCM nonce.
pub const HKDF_SALT_LEN: usize = 32;
pub const GCM_NONCE_LEN: usize = 12;
pub const V2_PARAMS_LEN: usize = HKDF_SALT_LEN + GCM_NONCE_LEN;

/// Argon2id cost, stored in the vault header and bound into every slot's
/// associated data, so it can be raised later without breaking old vaults.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct KdfParams {
    pub m_kib: u32,
    pub t: u32,
    pub p: u32,
}

impl KdfParams {
    /// 256 MiB, 3 passes, 1 lane, for every file written from format v2 on.
    /// A format v1 file keeps the 128 MiB it was written with until it is
    /// upgraded. Never lowered, even in tests.
    pub const DEFAULT: Self = Self {
        m_kib: 256 * 1024,
        t: 3,
        p: 1,
    };

    /// A header asking for less than 64 MiB or 2 passes is a downgraded file;
    /// more than 1 GiB, 10 passes or 4 lanes is a file made to exhaust memory
    /// or time on open. Both are refused before any derivation runs.
    pub fn check(&self) -> Result<()> {
        let sane = (64 * 1024..=1024 * 1024).contains(&self.m_kib)
            && (2..=10).contains(&self.t)
            && (1..=4).contains(&self.p);
        if sane {
            Ok(())
        } else {
            Err(Error::Corrupt(
                "The vault header has unsafe key-derivation settings, so it was not opened.".into(),
            ))
        }
    }
}

pub fn random<const N: usize>() -> [u8; N] {
    let mut bytes = [0u8; N];
    #[cfg(test)]
    if test_rng::fill(&mut bytes) {
        return bytes;
    }
    // An OS RNG failure leaves nothing safe to fall back to.
    getrandom::fill(&mut bytes).expect("the operating system's random number generator failed");
    bytes
}

/// A test-only seam: a deterministic byte stream replacing the OS RNG on the
/// current thread, so a golden file can be rebuilt byte for byte. Never
/// compiled into the app.
#[cfg(test)]
pub mod test_rng {
    use std::cell::Cell;

    use sha2::{Digest, Sha512};

    thread_local! {
        static COUNTER: Cell<Option<u64>> = const { Cell::new(None) };
    }

    /// From now on, this thread's `random` returns block i of
    /// SHA-512("salted test rng" ‖ i), i = 0, 1, 2, … (each call takes the
    /// first N bytes of the next block).
    pub fn start() {
        COUNTER.with(|c| c.set(Some(0)));
    }

    pub fn stop() {
        COUNTER.with(|c| c.set(None));
    }

    pub(super) fn fill(out: &mut [u8]) -> bool {
        COUNTER.with(|c| {
            let Some(i) = c.get() else {
                return false;
            };
            c.set(Some(i + 1));
            let block = Sha512::new()
                .chain_update(b"salted test rng")
                .chain_update(i.to_le_bytes())
                .finalize();
            // Every caller asks for at most 64 bytes.
            out.copy_from_slice(&block[..out.len()]);
            true
        })
    }
}

pub fn new_key() -> Key {
    Zeroizing::new(random())
}

/// Argon2id with the vault's checked parameters.
pub fn derive_key(secret: &[u8], salt: &[u8; SALT_LEN], params: KdfParams) -> Result<Key> {
    params.check()?;
    argon2id(secret, salt, params.m_kib, params.t, params.p)
}

/// Argon2id v1.3 with the given cost and no bounds check: the importer reads
/// 1.x backups, whose floor (19 MiB) was lower, and checks them itself.
pub(crate) fn argon2id(secret: &[u8], salt: &[u8], m_kib: u32, t: u32, p: u32) -> Result<Key> {
    let params = Params::new(m_kib, t, p, Some(KEY_LEN))
        .map_err(|_| Error::Corrupt("The key-derivation settings were rejected.".into()))?;
    let mut key = Zeroizing::new([0u8; KEY_LEN]);
    Argon2::new(Algorithm::Argon2id, ArgonVersion::V0x13, params)
        .hash_password_into(secret, salt, key.as_mut())
        .map_err(|_| Error::Corrupt("Key derivation failed.".into()))?;
    Ok(key)
}

/// HKDF-SHA-512 (RFC 5869): the 256-bit key for one seal, from `key`, that
/// seal's fresh salt and a label naming what it seals.
///
/// The output key (OKM) is `Zeroizing`. The pseudorandom key (PRK) lives only
/// inside the HKDF value's HMAC state. sha2's `zeroize` feature (on in
/// Cargo.toml) turns on `digest/zeroize`, the same switch hmac's own `zeroize`
/// feature flips (hmac 0.13 has no other); hkdf offers no API to wipe more.
fn subkey(key: &[u8; KEY_LEN], salt: &[u8], info: &[u8]) -> Key {
    let mut out = Zeroizing::new([0u8; KEY_LEN]);
    Hkdf::<Sha512>::new(Some(salt), key)
        .expand(info, out.as_mut())
        .expect("32 bytes is a valid HKDF-SHA-512 output length");
    out
}

/// AES-256-GCM keyed from a wiped buffer, with no unwiped copy of the key
/// made on the way.
fn gcm(key: &Key) -> Aes256Gcm {
    Aes256Gcm::new_from_slice(&key[..]).expect("a 32-byte key is AES-256's key length")
}

/// Format v2: AES-256-GCM under `HKDF-SHA-512(key, salt, info)`, with a fresh
/// random 32-byte salt and 96-bit nonce. Returns the seal parameters (salt ‖
/// nonce, stored beside the ciphertext) and the ciphertext with its tag.
///
/// Every seal has its own key, so a key never meets a second nonce and GCM's
/// limit on random nonces under one key (about 2³² messages) never applies.
pub fn seal(key: &[u8; KEY_LEN], info: &[u8], plaintext: &[u8], aad: &[u8]) -> (Vec<u8>, Vec<u8>) {
    let salt: [u8; HKDF_SALT_LEN] = random();
    let nonce: [u8; GCM_NONCE_LEN] = random();
    let ct = gcm(&subkey(key, &salt, info))
        .encrypt(
            &Nonce::<Aes256Gcm>::from(nonce),
            Payload {
                msg: plaintext,
                aad,
            },
        )
        // Fails only past 64 GiB of input; the 64 MiB file cap rules it out.
        .expect("AES-256-GCM input within size limits");
    let mut params = Vec::with_capacity(V2_PARAMS_LEN);
    params.extend_from_slice(&salt);
    params.extend_from_slice(&nonce);
    (params, ct)
}

/// Opens a seal of either format. `params` is what the seal stored beside
/// its ciphertext: in v1 the 24-byte nonce, in v2 the salt and the nonce.
/// `info` is read by v2 only. `None` when authentication fails: a wrong key
/// or a modified file. The tag cannot tell those apart; callers decide which
/// one it means.
pub fn open(
    version: Version,
    key: &[u8; KEY_LEN],
    info: &[u8],
    params: &[u8],
    ciphertext: &[u8],
    aad: &[u8],
) -> Option<Zeroizing<Vec<u8>>> {
    let payload = Payload {
        msg: ciphertext,
        aad,
    };
    let plain = match version {
        Version::V1 => {
            let nonce: [u8; V1_NONCE_LEN] = params.try_into().ok()?;
            // Keyed from the slice, like `gcm`: `(*key).into()` would copy
            // the key into a stack array that is never wiped.
            XChaCha20Poly1305::new_from_slice(&key[..])
                .expect("a 32-byte key is XChaCha20-Poly1305's key length")
                .decrypt(&XNonce::from(nonce), payload)
        }
        Version::V2 => {
            let (salt, nonce) = params.split_at_checked(HKDF_SALT_LEN)?;
            let nonce: [u8; GCM_NONCE_LEN] = nonce.try_into().ok()?;
            gcm(&subkey(key, salt, info)).decrypt(&Nonce::<Aes256Gcm>::from(nonce), payload)
        }
    };
    plain.ok().map(Zeroizing::new)
}

/// The format v1 writer, kept only so tests can build v1 fixtures:
/// XChaCha20-Poly1305 under a fresh random 192-bit nonce.
#[cfg(test)]
pub fn seal_v1(key: &[u8; KEY_LEN], plaintext: &[u8], aad: &[u8]) -> (Vec<u8>, Vec<u8>) {
    let nonce: [u8; V1_NONCE_LEN] = random();
    let ct = XChaCha20Poly1305::new(&(*key).into())
        .encrypt(
            &XNonce::from(nonce),
            Payload {
                msg: plaintext,
                aad,
            },
        )
        .expect("XChaCha20-Poly1305 input within size limits");
    (nonce.to_vec(), ct)
}

/// 256 random bits, so a recovery key keeps about 128 bits of strength even
/// against Grover's algorithm. Written as 52 Crockford base32 characters.
pub const RECOVERY_BYTES: usize = 32;
const RECOVERY_CHARS: usize = 52;
const CROCKFORD: &[u8; 32] = b"0123456789ABCDEFGHJKMNPQRSTVWXYZ";

/// A new recovery key, as bytes and as the text the owner writes down:
/// `ABCD-EFGH-…`, 13 groups of four.
pub fn new_recovery_key() -> (Zeroizing<[u8; RECOVERY_BYTES]>, Zeroizing<String>) {
    let bytes = Zeroizing::new(random::<RECOVERY_BYTES>());
    let text = encode_recovery_key(&bytes);
    (bytes, text)
}

fn encode_recovery_key(bytes: &[u8; RECOVERY_BYTES]) -> Zeroizing<String> {
    fn push(text: &mut String, written: &mut usize, value: u32) {
        if *written > 0 && (*written).is_multiple_of(4) {
            text.push('-');
        }
        text.push(char::from(CROCKFORD[(value & 31) as usize]));
        *written += 1;
    }
    let mut text = Zeroizing::new(String::with_capacity(RECOVERY_CHARS + RECOVERY_CHARS / 4));
    let (mut acc, mut bits, mut written) = (0u32, 0u32, 0usize);
    for &byte in bytes {
        // At most 4 bits are left over before this byte, so 12 bits suffice.
        acc = ((acc << 8) | u32::from(byte)) & 0xFFF;
        bits += 8;
        while bits >= 5 {
            bits -= 5;
            push(&mut text, &mut written, acc >> bits);
        }
    }
    if bits > 0 {
        // 256 = 51 × 5 + 1: the last character carries one bit and four zeros.
        push(&mut text, &mut written, acc << (5 - bits));
    }
    text
}

/// Reads a recovery key as a person types it: any case, with or without
/// dashes and spaces, O read as 0 and I or L as 1. `None` unless it is
/// exactly 52 such characters whose four padding bits are zero.
pub fn parse_recovery_key(text: &str) -> Option<Zeroizing<[u8; RECOVERY_BYTES]>> {
    let mut out = Zeroizing::new([0u8; RECOVERY_BYTES]);
    let (mut acc, mut bits, mut len, mut chars) = (0u32, 0u32, 0usize, 0usize);
    for c in text.chars() {
        let c = match c.to_ascii_uppercase() {
            '-' => continue,
            c if c.is_whitespace() => continue,
            'O' => '0',
            'I' | 'L' => '1',
            c => c,
        };
        let value = CROCKFORD.iter().position(|&known| char::from(known) == c)?;
        chars += 1;
        if chars > RECOVERY_CHARS {
            return None;
        }
        acc = ((acc << 5) | u32::try_from(value).ok()?) & 0x1FFF;
        bits += 5;
        if bits >= 8 {
            bits -= 8;
            *out.get_mut(len)? = ((acc >> bits) & 0xFF) as u8;
            len += 1;
        }
    }
    (chars == RECOVERY_CHARS && len == RECOVERY_BYTES && bits == 4 && acc & 0xF == 0).then_some(out)
}

#[cfg(test)]
mod tests {
    use proptest::prelude::*;

    use super::*;

    const AAD: &[u8] = b"header";
    const INFO: &[u8] = b"salted vault v2 file key";

    #[test]
    fn seal_then_open_returns_the_plaintext() {
        let key = [7u8; KEY_LEN];
        let (params, ct) = seal(&key, INFO, b"postgres://db", AAD);

        assert_eq!(
            open(Version::V2, &key, INFO, &params, &ct, AAD)
                .unwrap()
                .as_slice(),
            b"postgres://db"
        );
        assert_eq!(params.len(), V2_PARAMS_LEN);
        assert_eq!(ct.len(), b"postgres://db".len() + TAG_LEN);
    }

    #[test]
    fn open_with_another_key_aad_label_or_format_fails() {
        let key = [7u8; KEY_LEN];
        let (params, ct) = seal(&key, INFO, b"secret", AAD);

        assert!(open(Version::V2, &[8u8; KEY_LEN], INFO, &params, &ct, AAD).is_none());
        assert!(open(Version::V2, &key, INFO, &params, &ct, b"downgraded").is_none());
        assert!(open(Version::V2, &key, b"another label", &params, &ct, AAD).is_none());
        assert!(open(Version::V1, &key, INFO, &params, &ct, AAD).is_none());
    }

    /// Two seals under one key use two different derived keys: the salt
    /// changes, and so does the nonce.
    #[test]
    fn every_seal_draws_a_fresh_salt_and_nonce() {
        let key = [7u8; KEY_LEN];
        let (first, _) = seal(&key, INFO, b"same", AAD);
        let (second, _) = seal(&key, INFO, b"same", AAD);

        assert_ne!(first[..HKDF_SALT_LEN], second[..HKDF_SALT_LEN]);
        assert_ne!(first[HKDF_SALT_LEN..], second[HKDF_SALT_LEN..]);
    }

    /// The draft-irtf-cfrg-xchacha-03 A.3.1 vector through this module's own
    /// `open`, proving the v1 reader passes key, nonce and AAD in the right order.
    #[test]
    fn open_reads_the_xchacha_draft_vector() {
        let hex = |t: &str| crate::release::from_hex(t).unwrap();
        let key: [u8; KEY_LEN] =
            hex("808182838485868788898a8b8c8d8e8f909192939495969798999a9b9c9d9e9f")
                .try_into()
                .unwrap();
        let nonce = hex("404142434445464748494a4b4c4d4e4f5051525354555657");
        let mut ct = hex(
            "bd6d179d3e83d43b9576579493c0e939572a1700252bfaccbed2902c21396cbb731c7f1b0b4aa6440bf3a82f4eda7e39ae64c6708c54c216cb96b72e1213b4522f8c9ba40db5d945b11b69b982c1bb9e3f3fac2bc369488f76b2383565d3fff921f9664c97637da9768812f615c68b13b52e",
        );
        ct.extend_from_slice(&hex("c0875924c1c7987947deafd8780acf49"));

        let plain = open(
            Version::V1,
            &key,
            b"",
            &nonce,
            &ct,
            &hex("50515253c0c1c2c3c4c5c6c7"),
        )
        .unwrap();

        assert!(plain.starts_with(b"Ladies and Gentlemen of the class of '99"));
    }

    #[test]
    fn the_v1_test_writer_round_trips_through_the_v1_reader() {
        let key = [7u8; KEY_LEN];
        let (nonce, ct) = seal_v1(&key, b"legacy", AAD);

        assert_eq!(
            open(Version::V1, &key, b"", &nonce, &ct, AAD)
                .unwrap()
                .as_slice(),
            b"legacy"
        );
        assert!(open(Version::V2, &key, b"", &nonce, &ct, AAD).is_none());
    }

    #[test]
    fn recovery_key_round_trips_and_reads_back_as_typed_carelessly() {
        let (bytes, text) = new_recovery_key();
        let sloppy = text.to_lowercase().replace('-', " ").replace('0', "o");

        assert_eq!(text.len(), 52 + 12);
        assert_eq!(*parse_recovery_key(&sloppy).unwrap(), *bytes);
    }

    #[test]
    fn recovery_key_of_the_wrong_length_or_padding_is_refused() {
        let (_, text) = new_recovery_key();

        assert!(parse_recovery_key(&text[1..]).is_none());
        assert!(parse_recovery_key(&format!("{}A", text.as_str())).is_none());
        // The last character's low four bits are padding and must be zero.
        let mut bad = text.to_string();
        bad.pop();
        bad.push('1');
        assert!(parse_recovery_key(&bad).is_none());
        assert!(parse_recovery_key("not a recovery key at all").is_none());
    }

    #[test]
    fn kdf_settings_outside_the_bounds_are_refused() {
        let weak = KdfParams {
            m_kib: 19 * 1024,
            t: 2,
            p: 1,
        };
        let huge = KdfParams {
            m_kib: 4 * 1024 * 1024,
            t: 3,
            p: 1,
        };

        assert_eq!(KdfParams::DEFAULT.m_kib, 256 * 1024);
        assert!(KdfParams::DEFAULT.check().is_ok());
        assert!(matches!(weak.check(), Err(Error::Corrupt(_))));
        assert!(matches!(huge.check(), Err(Error::Corrupt(_))));
    }

    proptest! {
        #[test]
        fn seal_open_round_trips(plain in proptest::collection::vec(any::<u8>(), 0..4096),
                                 aad in proptest::collection::vec(any::<u8>(), 0..64),
                                 key in any::<[u8; KEY_LEN]>()) {
            let (params, ct) = seal(&key, INFO, &plain, &aad);
            let opened = open(Version::V2, &key, INFO, &params, &ct, &aad).unwrap();
            prop_assert_eq!(opened.as_slice(), plain.as_slice());
        }

        #[test]
        fn any_flipped_bit_fails_authentication(plain in proptest::collection::vec(any::<u8>(), 1..512),
                                                bit in any::<usize>()) {
            let key = [9u8; KEY_LEN];
            let (mut params, mut ct) = seal(&key, INFO, &plain, AAD);
            let bit = bit % ((params.len() + ct.len()) * 8);
            let (byte, mask) = (bit / 8, 1u8 << (bit % 8));
            match byte.checked_sub(params.len()) {
                None => params[byte] ^= mask,
                Some(at) => ct[at] ^= mask,
            }
            prop_assert!(open(Version::V2, &key, INFO, &params, &ct, AAD).is_none());
        }

        #[test]
        fn recovery_key_parse_never_panics(text in ".{0,80}") {
            let _ = parse_recovery_key(&text);
        }

        #[test]
        fn recovery_key_encoding_round_trips(bytes in any::<[u8; RECOVERY_BYTES]>()) {
            let text = encode_recovery_key(&bytes);
            prop_assert_eq!(*parse_recovery_key(&text).unwrap(), bytes);
        }
    }
}
