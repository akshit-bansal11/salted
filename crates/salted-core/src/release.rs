//! Release signatures: the one place Salted uses public-key cryptography.
//!
//! Each release's `SHA512SUMS.txt` is signed twice, with Ed25519 (RFC 8032)
//! and with ML-DSA-87 (FIPS 204), and a signature is accepted only when both
//! verify. A forger must break both: Ed25519 falls to a large quantum
//! computer, and ML-DSA is new and its crate unaudited, so neither is trusted
//! alone. ML-DSA-87 is the parameter set CNSA 2.0 names for all signatures,
//! software signing included. The two are not combined into one key: there is no combiner, only
//! two independent checks of the same message.
//!
//! Both sign `CONTEXT || message`, so a signature made for anything else can
//! never pass as a release signature. ML-DSA's own context string is left
//! empty; the prefix does the same job in both schemes.
//!
//! The app has no network code and no updater. A person downloads a release,
//! and the app they already trust checks it ("Check a download" in Settings)
//! against the public key built into it.

use ed25519_dalek::{
    Signature as EdSignature, SigningKey as EdSigningKey, VerifyingKey as EdVerifyingKey,
};
use ml_dsa::{
    EncodedVerifyingKey, MlDsa87, Signature as MlSignature, SigningKey as MlSigningKey,
    VerifyingKey as MlVerifyingKey,
};
use sha2::{Digest, Sha512};
use zeroize::Zeroizing;

use crate::{Error, Result, crypto};

/// v2 since the move to ML-DSA-87. Nothing was ever signed under v1: the
/// built-in public key was still empty when it changed.
const CONTEXT: &[u8] = b"salted release signature v2\0";
/// Key and signature files say which generation they are, so a v1 file
/// (ML-DSA-65 sizes) is refused by its magic before any length is read.
const SECRET_MAGIC: &[u8; 6] = b"SCSK2\0";
const PUBLIC_MAGIC: &[u8; 6] = b"SCPK2\0";
const SIGNATURE_MAGIC: &[u8; 6] = b"SCSG2\0";
const ED_PUBLIC_LEN: usize = 32;
const ED_SIGNATURE_LEN: usize = 64;
/// FIPS 204, Table 2: ML-DSA-87 public key and signature sizes.
const ML_PUBLIC_LEN: usize = 2592;
const ML_SIGNATURE_LEN: usize = 4627;
const SEED_LEN: usize = 32;
pub const SECRET_LEN: usize = 6 + 2 * SEED_LEN;
pub const PUBLIC_LEN: usize = 6 + ED_PUBLIC_LEN + ML_PUBLIC_LEN;
pub const SIGNATURE_LEN: usize = 6 + ED_SIGNATURE_LEN + ML_SIGNATURE_LEN;

/// The release public key, as hex text. Empty until the maintainer has made
/// a key pair; a build without one says so instead of checking anything.
const BUILT_IN_KEY_HEX: &str = include_str!("../release-key.pub");

/// A new key pair: the secret (an Ed25519 seed and an ML-DSA seed, both from
/// the OS random number generator) and the public key, both as hex text.
pub fn generate() -> (Zeroizing<String>, String) {
    let mut secret = Zeroizing::new(Vec::with_capacity(SECRET_LEN));
    secret.extend_from_slice(SECRET_MAGIC);
    secret.extend_from_slice(&*Zeroizing::new(crypto::random::<SEED_LEN>()));
    secret.extend_from_slice(&*Zeroizing::new(crypto::random::<SEED_LEN>()));
    let public = public_key(&secret).expect("a freshly made secret key is well formed");
    (Zeroizing::new(to_hex(&secret)), to_hex(&public))
}

/// A wiped 32-byte seed.
type Seed = Zeroizing<[u8; SEED_LEN]>;

fn seeds(secret: &[u8]) -> Result<(Seed, Seed)> {
    if secret.len() != SECRET_LEN || &secret[..6] != SECRET_MAGIC {
        return Err(Error::BadSignature(
            "That is not a Salted release secret key.",
        ));
    }
    let mut ed = Zeroizing::new([0u8; SEED_LEN]);
    let mut ml = Zeroizing::new([0u8; SEED_LEN]);
    ed.copy_from_slice(&secret[6..6 + SEED_LEN]);
    ml.copy_from_slice(&secret[6 + SEED_LEN..]);
    Ok((ed, ml))
}

fn ml_signing_key(seed: &[u8; SEED_LEN]) -> MlSigningKey<MlDsa87> {
    MlSigningKey::<MlDsa87>::from_seed(&ml_dsa::B32::from(*seed))
}

fn public_key(secret: &[u8]) -> Result<Vec<u8>> {
    let (ed, ml) = seeds(secret)?;
    let mut out = Vec::with_capacity(PUBLIC_LEN);
    out.extend_from_slice(PUBLIC_MAGIC);
    out.extend_from_slice(EdSigningKey::from_bytes(&ed).verifying_key().as_bytes());
    out.extend_from_slice(&ml_dsa::Keypair::verifying_key(&ml_signing_key(&ml)).encode());
    Ok(out)
}

fn framed(message: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(CONTEXT.len() + message.len());
    out.extend_from_slice(CONTEXT);
    out.extend_from_slice(message);
    out
}

/// Signs `message` with both keys in `secret_hex`; returns the signature file.
pub fn sign(secret_hex: &str, message: &[u8]) -> Result<Vec<u8>> {
    let secret = Zeroizing::new(from_hex(secret_hex.trim()).ok_or(Error::BadSignature(
        "The release secret key is not valid hex.",
    ))?);
    let (ed, ml) = seeds(&secret)?;
    let framed = framed(message);
    let ed_sig: EdSignature = ed25519_dalek::Signer::sign(&EdSigningKey::from_bytes(&ed), &framed);
    let ml_sig: MlSignature<MlDsa87> = ml_dsa::Signer::sign(&ml_signing_key(&ml), &framed);
    let mut out = Vec::with_capacity(SIGNATURE_LEN);
    out.extend_from_slice(SIGNATURE_MAGIC);
    out.extend_from_slice(&ed_sig.to_bytes());
    out.extend_from_slice(&ml_sig.encode());
    Ok(out)
}

/// Accepts only when the Ed25519 and the ML-DSA-87 signatures both verify.
/// Never panics, whatever the bytes: the fuzzer drives it.
pub fn verify(public: &[u8], message: &[u8], signature: &[u8]) -> Result<()> {
    let bad = Error::BadSignature("The signature does not match. Do not run this file.");
    if public.len() != PUBLIC_LEN || &public[..6] != PUBLIC_MAGIC {
        return Err(Error::BadSignature("The release public key is malformed."));
    }
    if signature.len() != SIGNATURE_LEN || &signature[..6] != SIGNATURE_MAGIC {
        return Err(bad);
    }
    let (ed_public, ml_public) = public[6..].split_at(ED_PUBLIC_LEN);
    let (ed_sig, ml_sig) = signature[6..].split_at(ED_SIGNATURE_LEN);
    let framed = framed(message);

    let ed_public: [u8; ED_PUBLIC_LEN] = ed_public
        .try_into()
        .map_err(|_| Error::BadSignature("The release public key is malformed."))?;
    let ed_sig: [u8; ED_SIGNATURE_LEN] = ed_sig
        .try_into()
        .map_err(|_| Error::BadSignature("The signature does not match. Do not run this file."))?;
    let ed_ok = EdVerifyingKey::from_bytes(&ed_public)
        .and_then(|key| key.verify_strict(&framed, &EdSignature::from_bytes(&ed_sig)))
        .is_ok();

    let ml_ok = EncodedVerifyingKey::<MlDsa87>::try_from(ml_public)
        .ok()
        .map(|encoded| MlVerifyingKey::<MlDsa87>::decode(&encoded))
        .zip(MlSignature::<MlDsa87>::try_from(ml_sig).ok())
        .is_some_and(|(key, sig)| ml_dsa::Verifier::verify(&key, &framed, &sig).is_ok());

    if ed_ok && ml_ok { Ok(()) } else { Err(bad) }
}

/// Checks `file` against its line in a verified `SHA512SUMS.txt`:
/// `<128 hex digits>  <file name>`, as `sha512sum` writes it.
pub fn check_sums(sums: &[u8], file_name: &str, file: &[u8]) -> Result<()> {
    let digest: [u8; 64] = Sha512::digest(file).into();
    let want = to_hex(&digest);
    let sums = std::str::from_utf8(sums)
        .map_err(|_| Error::BadSignature("SHA512SUMS.txt is not text."))?;
    let listed = sums.lines().find_map(|line| {
        let (hash, name) = line.split_once("  ")?;
        (name.trim_start_matches('*') == file_name).then_some(hash)
    });
    match listed {
        Some(hash) if hash.eq_ignore_ascii_case(&want) => Ok(()),
        Some(_) => Err(Error::BadSignature(
            "This file does not match the signed checksum. Do not run it.",
        )),
        None => Err(Error::BadSignature(
            "This file is not listed in the signed SHA512SUMS.txt.",
        )),
    }
}

/// Checks a downloaded release file with the key built into this app:
/// the signature over `SHA512SUMS.txt` first, then the file's own checksum.
pub fn verify_download(sums: &[u8], signature: &[u8], file_name: &str, file: &[u8]) -> Result<()> {
    let key_hex = BUILT_IN_KEY_HEX.trim();
    if key_hex.is_empty() {
        return Err(Error::NoReleaseKey);
    }
    let key = from_hex(key_hex).ok_or(Error::NoReleaseKey)?;
    verify(&key, sums, signature)?;
    check_sums(sums, file_name, file)
}

pub fn to_hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

/// Hex digits only: `from_str_radix` alone would also take a leading `+`.
pub fn from_hex(text: &str) -> Option<Vec<u8>> {
    if !text.len().is_multiple_of(2) || !text.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    (0..text.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(&text[i..i + 2], 16).ok())
        .collect()
}

#[cfg(test)]
mod tests {
    use proptest::prelude::*;

    use super::*;

    fn pair() -> (Zeroizing<String>, Vec<u8>) {
        let (secret, public) = generate();
        (secret, from_hex(&public).unwrap())
    }

    #[test]
    fn sizes_match_the_documented_layout() {
        let (secret, public) = pair();
        let sig = sign(&secret, b"sums").unwrap();

        assert_eq!(public.len(), PUBLIC_LEN);
        assert_eq!(sig.len(), SIGNATURE_LEN);
        assert_eq!(from_hex(&secret).unwrap().len(), SECRET_LEN);
    }

    #[test]
    fn a_signature_verifies_and_signing_is_deterministic() {
        let (secret, public) = pair();
        let sig = sign(&secret, b"abc  file.exe\n").unwrap();

        assert!(verify(&public, b"abc  file.exe\n", &sig).is_ok());
        assert_eq!(sig, sign(&secret, b"abc  file.exe\n").unwrap());
    }

    #[test]
    fn another_message_or_key_fails() {
        let (secret, public) = pair();
        let (_, other) = pair();
        let sig = sign(&secret, b"sums").unwrap();

        assert!(verify(&public, b"sumz", &sig).is_err());
        assert!(verify(&other, b"sums", &sig).is_err());
    }

    /// Each half alone is not enough: a valid Ed25519 signature next to a
    /// broken ML-DSA one fails, and the reverse.
    #[test]
    fn both_halves_must_verify() {
        let (secret, public) = pair();
        let sig = sign(&secret, b"sums").unwrap();

        let mut ed_broken = sig.clone();
        ed_broken[6] ^= 1;
        let mut ml_broken = sig.clone();
        ml_broken[6 + ED_SIGNATURE_LEN + 10] ^= 1;

        assert!(verify(&public, b"sums", &ed_broken).is_err());
        assert!(verify(&public, b"sums", &ml_broken).is_err());
    }

    #[test]
    fn a_bare_signature_over_the_message_without_the_context_fails() {
        let (secret, public) = pair();
        let (ed, _) = seeds(&from_hex(&secret).unwrap()).unwrap();
        let bare: EdSignature =
            ed25519_dalek::Signer::sign(&EdSigningKey::from_bytes(&ed), b"sums");
        let mut sig = sign(&secret, b"sums").unwrap();
        sig[6..6 + ED_SIGNATURE_LEN].copy_from_slice(&bare.to_bytes());

        assert!(verify(&public, b"sums", &sig).is_err());
    }

    #[test]
    fn checksums_match_only_the_listed_file() {
        let digest: [u8; 64] = Sha512::digest(b"exe bytes").into();
        let sums = format!("{}  Salted-1.0.0.exe\n", to_hex(&digest));

        assert!(check_sums(sums.as_bytes(), "Salted-1.0.0.exe", b"exe bytes").is_ok());
        assert!(check_sums(sums.as_bytes(), "Salted-1.0.0.exe", b"tampered").is_err());
        assert!(check_sums(sums.as_bytes(), "other.exe", b"exe bytes").is_err());
    }

    #[test]
    fn hex_with_a_sign_or_other_characters_is_refused() {
        assert_eq!(from_hex("+1"), None);
        assert_eq!(from_hex("+1+2"), None);
        assert_eq!(from_hex("0g"), None);
        assert_eq!(from_hex("aB09"), Some(vec![0xab, 0x09]));
    }

    /// A 64-digit (SHA-256 length) line never matches: only SHA-512 is read.
    #[test]
    fn a_sha256_length_checksum_line_does_not_match() {
        let digest: [u8; 64] = Sha512::digest(b"exe bytes").into();
        let short = format!("{}  Salted-1.0.0.exe\n", &to_hex(&digest)[..64]);

        assert!(check_sums(short.as_bytes(), "Salted-1.0.0.exe", b"exe bytes").is_err());
    }

    /// Key and signature files of the ML-DSA-65 generation are refused by
    /// their magic.
    #[test]
    fn first_generation_files_are_refused() {
        let (secret, public) = pair();
        let mut old_public = public.clone();
        old_public[..6].copy_from_slice(b"SCPK1\0");
        let mut old_sig = sign(&secret, b"sums").unwrap();
        old_sig[..6].copy_from_slice(b"SCSG1\0");
        let mut old_secret = from_hex(&secret).unwrap();
        old_secret[..6].copy_from_slice(b"SCSK1\0");

        assert!(verify(&old_public, b"sums", &sign(&secret, b"sums").unwrap()).is_err());
        assert!(verify(&public, b"sums", &old_sig).is_err());
        assert!(sign(&to_hex(&old_secret), b"sums").is_err());
    }

    /// `release-key.pub` is committed: it must be a well-formed public key,
    /// and checking a download must use it rather than report no key.
    #[test]
    fn the_built_in_key_is_a_release_public_key() {
        let key = from_hex(BUILT_IN_KEY_HEX.trim()).expect("release-key.pub is hex");

        assert_eq!(key.len(), PUBLIC_LEN);
        assert_eq!(&key[..6], PUBLIC_MAGIC);
        // Past the key check: the key is accepted, the empty signature is not.
        assert!(matches!(
            verify_download(b"", b"", "x", b""),
            Err(Error::BadSignature(why)) if why.starts_with("The signature does not match")
        ));
    }

    proptest! {
        #![proptest_config(ProptestConfig::with_cases(32))]

        #[test]
        fn verify_never_panics(public in proptest::collection::vec(any::<u8>(), 0..2700),
                               sig in proptest::collection::vec(any::<u8>(), 0..4800)) {
            let _ = verify(&public, b"m", &sig);
        }

        #[test]
        fn hex_round_trips(bytes in proptest::collection::vec(any::<u8>(), 0..64)) {
            prop_assert_eq!(from_hex(&to_hex(&bytes)).unwrap(), bytes);
        }
    }
}
