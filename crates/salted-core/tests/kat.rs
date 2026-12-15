//! Known-answer tests from the specifications, run against the exact crates
//! and features the vault uses. Each vector is copied from the source named
//! above it; if a crate update changed a primitive's output, this fails.

use aes_gcm::{
    Aes256Gcm,
    aead::{Aead, KeyInit, Nonce, Payload},
};
use argon2::{Algorithm, Argon2, AssociatedData, ParamsBuilder, Version};
// Read-only legacy cipher of format v1, still checked because v1 files open.
use chacha20poly1305::{XChaCha20Poly1305, XNonce};
use hkdf::Hkdf;
use ml_dsa::{EncodedVerifyingKey, MlDsa87, Signature, VerifyingKey};
use sha2::{Digest, Sha512};

fn hex(text: &str) -> Vec<u8> {
    salted_core::release::from_hex(text).expect("test vector is valid hex")
}

/// draft-irtf-cfrg-xchacha-03, Appendix A.3.1.
#[test]
fn xchacha20_poly1305_matches_the_draft_vector() {
    let plaintext = hex(
        "4c616469657320616e642047656e746c656d656e206f662074686520636c617373206f66202739393a204966204920636f756c64206f6666657220796f75206f6e6c79206f6e652074697020666f7220746865206675747572652c2073756e73637265656e20776f756c642062652069742e",
    );
    let aad = hex("50515253c0c1c2c3c4c5c6c7");
    let key: [u8; 32] = hex("808182838485868788898a8b8c8d8e8f909192939495969798999a9b9c9d9e9f")
        .try_into()
        .unwrap();
    let nonce: [u8; 24] = hex("404142434445464748494a4b4c4d4e4f5051525354555657")
        .try_into()
        .unwrap();
    let mut expected = hex(
        "bd6d179d3e83d43b9576579493c0e939572a1700252bfaccbed2902c21396cbb731c7f1b0b4aa6440bf3a82f4eda7e39ae64c6708c54c216cb96b72e1213b4522f8c9ba40db5d945b11b69b982c1bb9e3f3fac2bc369488f76b2383565d3fff921f9664c97637da9768812f615c68b13b52e",
    );
    expected.extend_from_slice(&hex("c0875924c1c7987947deafd8780acf49"));

    let cipher = XChaCha20Poly1305::new(&key.into());
    let sealed = cipher
        .encrypt(
            &XNonce::from(nonce),
            Payload {
                msg: &plaintext,
                aad: &aad,
            },
        )
        .unwrap();

    assert_eq!(sealed, expected);
    let opened = cipher
        .decrypt(
            &XNonce::from(nonce),
            Payload {
                msg: &expected,
                aad: &aad,
            },
        )
        .unwrap();
    assert_eq!(opened, plaintext);
}

/// RFC 9106, section 5.3: Argon2id, m=32 KiB, t=3, p=4, with secret and AD.
#[test]
fn argon2id_matches_rfc_9106() {
    let params = ParamsBuilder::new()
        .m_cost(32)
        .t_cost(3)
        .p_cost(4)
        .output_len(32)
        .data(AssociatedData::new(&[0x04; 12]).unwrap())
        .build()
        .unwrap();
    let argon =
        Argon2::new_with_secret(&[0x03; 8], Algorithm::Argon2id, Version::V0x13, params).unwrap();
    let mut tag = [0u8; 32];
    argon
        .hash_password_into(&[0x01; 32], &[0x02; 16], &mut tag)
        .unwrap();

    assert_eq!(
        tag.to_vec(),
        hex("0d640df58d78766c08c037a34a8b53c9d01ef0452d75b65eb52520e96b01e659")
    );
}

/// RFC 8032, section 7.1, TEST 1 (empty message).
#[test]
fn ed25519_matches_rfc_8032_test_1() {
    let secret: [u8; 32] = hex("9d61b19deffd5a60ba844af492ec2cc44449c5697b326919703bac031cae7f60")
        .try_into()
        .unwrap();
    let key = ed25519_dalek::SigningKey::from_bytes(&secret);
    let signature: ed25519_dalek::Signature = ed25519_dalek::Signer::sign(&key, b"");

    assert_eq!(
        key.verifying_key().as_bytes().to_vec(),
        hex("d75a980182b10ab7d54bfed3c964073a0ee172f3daa62325af021a68f707511a")
    );
    assert_eq!(
        signature.to_bytes().to_vec(),
        hex(
            "e5564300c360ac729086e2cc806e828a84877f1eb8e5d974d873e065224901555fb8821590a33bacc61e39701cf9b46bd25bf5f0595bbe24655141438e7a100b"
        )
    );
}

/// FIPS 180 example (csrc.nist.gov SHA512.pdf, one block): SHA-512("abc").
#[test]
fn sha512_matches_fips_180() {
    let digest: [u8; 64] = Sha512::digest(b"abc").into();

    assert_eq!(
        digest.to_vec(),
        hex(
            "ddaf35a193617abacc417349ae20413112e6fa4e89a97ea20a9eeee64b55d39a2192992a274fc1a836ba3c23a3feebbd454d4423643ce80e2a9ac94fa54ca49f"
        )
    );
}

/// NIST CAVS `gcmEncryptExtIV256.rsp` (as carried in RustCrypto's own
/// aes-gcm tests): AES-256, 96-bit IV, 128-bit AAD and plaintext.
#[test]
fn aes_256_gcm_matches_the_nist_cavs_vector() {
    let key: [u8; 32] = hex("92e11dcdaa866f5ce790fd24501f92509aacf4cb8b1339d50c9c1240935dd08b")
        .try_into()
        .unwrap();
    let nonce: [u8; 12] = hex("ac93a1a6145299bde902f21a").try_into().unwrap();
    let aad = hex("1e0889016f67601c8ebea4943bc23ad6");
    let plaintext = hex("2d71bcfa914e4ac045b2aa60955fad24");
    let mut expected = hex("8995ae2e6df3dbf96fac7b7137bae67f");
    expected.extend_from_slice(&hex("eca5aa77d51d4a0a14d9c51e1da474ab"));

    let cipher = Aes256Gcm::new(&key.into());
    let nonce = Nonce::<Aes256Gcm>::from(nonce);
    let sealed = cipher
        .encrypt(
            &nonce,
            Payload {
                msg: &plaintext,
                aad: &aad,
            },
        )
        .unwrap();

    assert_eq!(sealed, expected);
    let opened = cipher
        .decrypt(
            &nonce,
            Payload {
                msg: &expected,
                aad: &aad,
            },
        )
        .unwrap();
    assert_eq!(opened, plaintext);
}

/// Wycheproof `hkdf_sha512_test.json` (HKDF-SHA-512, RFC 5869), valid cases
/// tcId 1 and 5 (empty salt), 10 and 17:
/// https://github.com/C2SP/wycheproof/blob/main/testvectors_v1/hkdf_sha512_test.json
#[test]
fn hkdf_sha512_matches_wycheproof() {
    // (ikm, salt, info, okm)
    let cases = [
        (
            "24aeff2645e3e0f5494a9a102778c43a",
            "",
            "",
            "dd2599840b09699c6200b5cba79002b3aa75c61b",
        ),
        (
            "c181696a19ab1a32eb6e81b2925d8990",
            "",
            "d8c8de92fe5422c9825996354db1821ba43a81ac",
            "bd646410b4ef179e10369db6d7e4fe841e7915f8ae793b8f49149c05a0cee691b234c8cbb51c8b038b7a",
        ),
        (
            "c360e16084cfd13cb44b0dc02d8665de",
            "685ac7df93701d6c78babd847861bb3c",
            "e0ddfaaaa7afb53f59a007a205c7149b5b5a72be",
            "17408c6f8dd7eb8423758ce39a91b59020f7debe",
        ),
        (
            "f403b6c59bdb751b3f7b9c97fae5226f",
            "9139e549297ee26eae5afea7ee012e683cd7e59b5b8966f55f6d18ded11c",
            "27d06c3a2fdb5c97de4506e1bc1311991660c5f5",
            "1ac0f389936950af705d587295a878693d3496aa81288cccbbb596aeeae678c2e87602beaea14da6e795",
        ),
    ];
    for (ikm, salt, info, okm) in cases {
        let (ikm, salt, info, okm) = (hex(ikm), hex(salt), hex(info), hex(okm));
        let mut out = vec![0u8; okm.len()];
        Hkdf::<Sha512>::new(Some(salt.as_slice()), &ikm)
            .expand(&info, &mut out)
            .unwrap();
        assert_eq!(out, okm);
    }
}

/// NIST ACVP ML-DSA sigVer (FIPS 204), ML-DSA-87, external pure interface
/// (the one `release::verify` uses: `verify_with_context`), test group 5,
/// tcId 63 and 65 (must verify) and 66 (must not):
/// https://github.com/usnistgov/ACVP-Server/tree/master/gen-val/json-files/ML-DSA-sigVer-FIPS204
/// (`prompt.json` for the inputs, `expectedResults.json` for `testPassed`).
/// The cases are in `tests/fixtures/mldsa87-sigver-acvp.txt`.
#[test]
fn ml_dsa_87_verifies_the_acvp_sigver_vectors() {
    let fixture = include_str!("fixtures/mldsa87-sigver-acvp.txt");
    let mut checked = 0;
    for line in fixture.lines().filter(|l| !l.starts_with('#')) {
        let &[id, passed, pk, ctx, message, sig] = &line.split(' ').collect::<Vec<_>>()[..] else {
            panic!("malformed fixture line");
        };
        let (pk, ctx, message, sig) = (hex(pk), hex(ctx), hex(message), hex(sig));
        let key = VerifyingKey::<MlDsa87>::decode(
            &EncodedVerifyingKey::<MlDsa87>::try_from(pk.as_slice()).unwrap(),
        );
        let accepted = Signature::<MlDsa87>::try_from(sig.as_slice())
            .is_ok_and(|sig| key.verify_with_context(&message, &ctx, &sig));
        assert_eq!(accepted, passed == "true", "ACVP tcId {id}");
        checked += 1;
    }
    assert_eq!(checked, 3);
}
