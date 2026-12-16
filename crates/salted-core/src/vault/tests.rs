use std::fs;

use proptest::prelude::*;

use super::*;

const MASTER: &str = "correct horse battery staple";
const OTHER: &str = "a different long passphrase";

fn store() -> (tempfile::TempDir, Store) {
    let dir = tempfile::tempdir().unwrap();
    let store = Store::at(dir.path());
    (dir, store)
}

fn body_with(entries: &[(&str, &str, &str)]) -> Body {
    Body {
        entries: entries
            .iter()
            .map(|(project, key, value)| Entry {
                project: (*project).into(),
                key: (*key).into(),
                value: (*value).into(),
                updated: 1,
            })
            .collect(),
        notes: Vec::new(),
    }
}

#[test]
fn create_put_lock_unlock_keeps_the_value() {
    let (_dir, store) = store();
    store.create(MASTER, false).unwrap();
    let mut session = store.unlock(MASTER).unwrap().0;
    session.put("web", "API_KEY", "sk-live-1").unwrap();
    drop(session);

    let session = store.unlock(MASTER).unwrap().0;

    assert_eq!(session.get("WEB", "api_key").unwrap().value, "sk-live-1");
}

#[test]
fn a_wrong_password_counts_toward_the_lockout() {
    let (_dir, store) = store();
    store.create(MASTER, false).unwrap();

    let wrong = store.unlock(OTHER);

    assert!(matches!(
        wrong,
        Err(Error::WrongPassword {
            attempts_left: 9,
            ..
        })
    ));
    let Err(Error::WrongPassword { wait, .. }) = wrong else {
        unreachable!("checked just above");
    };
    // Even the right password waits out the backoff.
    assert!(matches!(store.unlock(MASTER), Err(Error::LockedOut { .. })));
    std::thread::sleep(wait);
    assert!(store.unlock(MASTER).is_ok());
}

/// The same password, with "é" composed (NFC) and decomposed (NFD).
const ACCENT_NFC: &str = "caf\u{e9} velvet otter plumbing";
const ACCENT_NFD: &str = "cafe\u{301} velvet otter plumbing";

#[test]
fn an_nfd_password_unlocks_a_vault_made_with_its_nfc_form() {
    let (_dir, store) = store();
    store.create(ACCENT_NFC, false).unwrap();

    let (session, _) = store.unlock(ACCENT_NFD).unwrap();
    assert!(session.master_check().verify(ACCENT_NFD).is_ok());
}

/// 1,200 characters as typed (decomposed accents), 600 in NFC: within
/// the 1,024 limit in the form the key is derived from, so the live
/// check and the save agree.
#[test]
fn a_new_master_is_checked_in_the_form_its_key_comes_from() {
    let nfd = "e\u{301}a\u{301}".repeat(300);
    assert!(nfd.chars().count() > 1024);

    assert!(check_new_master(&nfd).is_ok());
    assert!(password::check_new("master", &nfd).is_err());
    // And a vault made with it opens with it, as typed.
    let (_dir, store) = store();
    store.create(&nfd, false).unwrap();
    assert!(store.unlock(&nfd).is_ok());
}

/// The re-ask runs apart from the session it was taken from, and a wrong
/// password counts toward the lockout.
#[test]
fn the_master_password_is_verified_apart_from_the_session() {
    let (_dir, store) = store();
    store.create(MASTER, false).unwrap();
    let check = store.unlock(MASTER).unwrap().0.master_check();

    assert!(check.verify(MASTER).is_ok());
    assert!(matches!(
        check.verify(OTHER),
        Err(Error::WrongPassword {
            attempts_left: 9,
            ..
        })
    ));
}

/// A vault swapped in on disk, with a password the swapper knows, is
/// `Stale` to the re-ask: its own password never passes it.
#[test]
fn a_swapped_vault_is_stale_to_the_master_password_check() {
    let (_other_dir, other) = store();
    other.create(OTHER, false).unwrap();
    let (_dir, store) = store();
    store.create(MASTER, false).unwrap();
    let check = store.unlock(MASTER).unwrap().0.master_check();
    fs::copy(other.vault_path(), store.vault_path()).unwrap();

    assert!(matches!(check.verify(OTHER), Err(Error::Stale)));
}

#[test]
fn a_vault_keyed_with_raw_nfd_bytes_opens_and_is_rewrapped_under_nfc() {
    let (_dir, store) = store();
    // A vault from before normalization: keyed with the bytes as typed.
    let salt: [u8; SALT_LEN] = crypto::random();
    let raw = crypto::derive_key(ACCENT_NFD.as_bytes(), &salt, KdfParams::DEFAULT).unwrap();
    let body = body_with(&[("web", "K", "v")]);
    let (file, _, _) = seal_new(KdfParams::DEFAULT, &raw, salt, &body, false).unwrap();
    let write = |store: &Store| write_slots(store, &file, History::Keep, &raw, None);
    store.locked(write).unwrap();

    let mut session = store.unlock(ACCENT_NFD).unwrap().0;

    assert_eq!(session.get("web", "K").unwrap().value, "v");
    let file = store.read().unwrap();
    let slot = file.slot(SlotKind::Password).unwrap();
    let nfc_kek = crypto::derive_key(ACCENT_NFC.as_bytes(), &slot.salt, file.kdf).unwrap();
    assert!(unwrap_slot(&file, slot, &nfc_kek).unwrap().is_some());
    // The session follows the rewrapped file.
    session.put("web", "K2", "v2").unwrap();
    assert!(store.unlock(ACCENT_NFC).is_ok());
}

#[test]
fn a_wrong_password_not_in_nfc_counts_one_failed_attempt() {
    let (_dir, store) = store();
    store.create(MASTER, false).unwrap();

    // Not NFC, so both the NFC form and the raw bytes are tried.
    let wrong = store.unlock(ACCENT_NFD);

    assert!(matches!(
        wrong,
        Err(Error::WrongPassword {
            attempts_left: 9,
            ..
        })
    ));
}

#[test]
fn the_file_never_holds_a_value_in_the_clear() {
    let (_dir, store) = store();
    store.create(MASTER, false).unwrap();
    let mut session = store.unlock(MASTER).unwrap().0;
    session
        .put("web", "TOKEN", "plain-text-marker-123")
        .unwrap();

    let bytes = fs::read(store.vault_path()).unwrap();

    assert!(!bytes.windows(21).any(|w| w == b"plain-text-marker-123"));
    assert!(!bytes.windows(5).any(|w| w == b"TOKEN"));
}

#[test]
fn every_flipped_byte_of_the_file_stops_it_opening() {
    let (_dir, store) = store();
    store.create(MASTER, true).unwrap();
    let session = store.unlock(MASTER).unwrap().0;
    let good = fs::read(store.vault_path()).unwrap();

    assert_eq!(VaultFile::parse(&good).unwrap().version, Version::V2);
    assert_every_flip_fails(&good, &session.kek);
}

#[test]
fn every_flipped_byte_of_a_v1_file_stops_it_opening() {
    let (v1, _) = v1_file(MASTER, &body_with(&[("web", "A", "1")]), true);
    let good = v1.encode();
    let slot = v1.slot(SlotKind::Password).unwrap();
    let kek = crypto::derive_key(MASTER.as_bytes(), &slot.salt, v1.kdf).unwrap();

    assert_every_flip_fails(&good, &kek);
}

/// One derivation, then every byte of the file flipped in turn: none may
/// open both the password slot and the body.
fn assert_every_flip_fails(good: &[u8], kek: &Key) {
    let parsed = VaultFile::parse(good).unwrap();
    let slot = parsed.slot(SlotKind::Password).unwrap();
    let dek = unwrap_slot(&parsed, slot, kek).unwrap().unwrap();
    assert!(
        open_body(&parsed, &dek).is_ok(),
        "the unmodified file opens"
    );
    for index in 0..good.len() {
        let mut bad = good.to_vec();
        bad[index] ^= 0x01;
        let Ok(parsed) = VaultFile::parse(&bad) else {
            continue;
        };
        let opened = parsed
            .slot(SlotKind::Password)
            .and_then(|slot| unwrap_slot(&parsed, slot, kek).ok().flatten())
            .and_then(|dek| open_body(&parsed, &dek).ok());
        assert!(
            opened.is_none(),
            "flipping byte {index} still opened the vault"
        );
    }
}

/// The format v1 writer of 1.0's pre-releases, kept only to make
/// fixtures: XChaCha20-Poly1305, Argon2id 128 MiB, t=3, p=1. Returns the
/// file and, with `recovery`, its recovery key.
fn v1_file(master: &str, body: &Body, recovery: bool) -> (VaultFile, Option<RecoveryKey>) {
    let kdf = KdfParams {
        m_kib: 128 * 1024,
        t: 3,
        p: 1,
    };
    let dek = crypto::new_key();
    let slot = |kind: SlotKind, secret: &[u8]| {
        let salt: [u8; SALT_LEN] = crypto::random();
        let kek = crypto::derive_key(secret, &salt, kdf).unwrap();
        let aad = slot_aad(Version::V1, kdf, kind, &salt);
        let (params, ct) = crypto::seal_v1(&kek, &dek[..], &aad);
        Slot {
            kind,
            salt,
            params,
            wrapped: ct.try_into().unwrap(),
        }
    };
    let mut slots = vec![slot(SlotKind::Password, master.as_bytes())];
    let mut recovery_key = None;
    if recovery {
        let (secret, text) = crypto::new_recovery_key();
        slots.push(slot(SlotKind::Recovery, &secret[..]));
        recovery_key = Some(text);
    }
    let mut file = VaultFile {
        version: Version::V1,
        kdf,
        slots,
        body_params: Vec::new(),
        body: Vec::new(),
    };
    let (params, ct) = crypto::seal_v1(&dek, &pack(body).unwrap(), &file.prefix());
    file.body_params = params;
    file.body = ct;
    (file, recovery_key)
}

fn version_on_disk(path: &Path) -> Version {
    VaultFile::parse(&fs::read(path).unwrap()).unwrap().version
}

#[test]
fn a_v1_vault_opens_and_is_upgraded_with_the_v1_file_kept_as_bak() {
    let (dir, store) = store();
    let (v1, _) = v1_file(MASTER, &body_with(&[("web", "A", "old value")]), false);
    fs::write(store.vault_path(), v1.encode()).unwrap();

    let (session, recovery_key) = store.unlock(MASTER).unwrap();

    assert_eq!(session.get("web", "A").unwrap().value, "old value");
    assert!(recovery_key.is_none());
    let upgraded = store.locked(Store::read).unwrap();
    assert_eq!(upgraded.version, Version::V2);
    assert_eq!(upgraded.kdf, KdfParams::DEFAULT);
    assert_eq!(
        fs::read(dir.path().join("vault.salted.bak")).unwrap(),
        v1.encode()
    );
    drop(session);
    let (mut again, none) = store.unlock(MASTER).unwrap();
    assert!(none.is_none());
    again.put("web", "B", "new").unwrap();
    assert_eq!(version_on_disk(&store.vault_path()), Version::V2);
    assert_eq!(store.unlock(MASTER).unwrap().0.entries().len(), 2);
}

#[test]
fn upgrading_a_v1_vault_with_a_recovery_key_issues_a_new_one() {
    let (dir, store) = store();
    let (v1, old_key) = v1_file(MASTER, &body_with(&[("web", "A", "1")]), true);
    let old_key = old_key.unwrap();
    fs::write(store.vault_path(), v1.encode()).unwrap();

    let (_, new_key) = store.unlock(MASTER).unwrap();
    let new_key = new_key.unwrap().key;
    // Unconfirmed until the page reports the key typed back.
    assert!(store.recovery_unconfirmed());
    assert!(!store.backup_forget_pending());

    // No file left in the data folder opens with the retired key: the
    // .bak was overwritten with the v2 vault once it read back.
    let secret = crypto::parse_recovery_key(&old_key).unwrap();
    for entry in fs::read_dir(dir.path()).unwrap() {
        let path = entry.unwrap().path();
        let Ok(file) = VaultFile::parse(&fs::read(&path).unwrap()) else {
            continue;
        };
        assert_eq!(file.version, Version::V2, "{}", path.display());
        let slot = file.slot(SlotKind::Recovery).unwrap();
        let rkek = crypto::derive_key(&secret[..], &slot.salt, file.kdf).unwrap();
        assert!(
            unwrap_slot(&file, slot, &rkek).unwrap().is_none(),
            "{} opens with the old recovery key",
            path.display()
        );
    }
    assert_eq!(
        fs::read(dir.path().join("vault.salted.bak")).unwrap(),
        fs::read(store.vault_path()).unwrap()
    );
    let Err(Error::WrongPassword { wait, .. }) = store.recover(&old_key, OTHER) else {
        panic!("the retired recovery key was not refused");
    };
    // The next attempt is taken once the backoff is over.
    std::thread::sleep(wait);
    // The new key opens the upgraded vault.
    let (session, _) = store.recover(&new_key, OTHER).unwrap();
    // Recovery issued another key: unconfirmed until it is typed back.
    assert!(store.recovery_unconfirmed());
    assert_eq!(session.get("web", "A").unwrap().value, "1");
}

#[test]
fn a_wrong_password_on_a_v1_vault_fails_and_leaves_it_untouched() {
    let (_dir, store) = store();
    let (v1, _) = v1_file(MASTER, &Body::default(), false);
    fs::write(store.vault_path(), v1.encode()).unwrap();

    assert!(matches!(
        store.unlock(OTHER),
        Err(Error::WrongPassword { .. })
    ));
    assert_eq!(fs::read(store.vault_path()).unwrap(), v1.encode());
}

#[test]
fn a_v1_vault_opens_with_its_recovery_key_and_is_written_as_v2() {
    let (_dir, store) = store();
    let (v1, key) = v1_file(MASTER, &body_with(&[("web", "A", "1")]), true);
    fs::write(store.vault_path(), v1.encode()).unwrap();

    let (session, _) = store.recover(&key.unwrap(), OTHER).unwrap();

    assert_eq!(session.get("web", "A").unwrap().value, "1");
    assert_eq!(version_on_disk(&store.vault_path()), Version::V2);
}

#[test]
fn a_v1_backup_restores_as_v2_and_exports_as_v2() {
    let (dir, _) = store();
    let (v1, _) = v1_file(MASTER, &body_with(&[("web", "A", "1")]), true);
    let backup = dir.path().join("old-backup.salted");
    fs::write(&backup, v1.encode()).unwrap();

    let other = tempfile::tempdir().unwrap();
    let store = Store::at(other.path());
    let restored = store.restore(&backup, MASTER).unwrap();
    let (mut restored, recovery) = (restored.session, restored.recovery);

    assert_eq!(restored.get("web", "A").unwrap().value, "1");
    assert!(recovery.is_some());
    assert_eq!(version_on_disk(&store.vault_path()), Version::V2);
    let exported = dir.path().join("export.salted");
    restored.export(&exported).unwrap();
    let exported = VaultFile::parse(&fs::read(&exported).unwrap()).unwrap();
    assert_eq!(exported.version, Version::V2);
    assert_eq!(exported.kdf, KdfParams::DEFAULT);
}

/// Downgrade: a v2 vault with its version field set to 1 never opens.
#[test]
fn a_v2_vault_relabelled_as_v1_does_not_open() {
    let (_dir, store) = store();
    store.create(MASTER, true).unwrap();
    let mut bytes = fs::read(store.vault_path()).unwrap();
    bytes[8..10].copy_from_slice(&1u16.to_le_bytes());
    fs::write(store.vault_path(), &bytes).unwrap();

    assert!(store.unlock(MASTER).is_err());
    assert_eq!(fs::read(store.vault_path()).unwrap(), bytes);
}

#[test]
fn a_truncated_vault_does_not_open() {
    let (_dir, store) = store();
    store.create(MASTER, false).unwrap();
    let good = fs::read(store.vault_path()).unwrap();

    for len in [0, 8, 22, 23, good.len() / 2, good.len() - 1] {
        fs::write(store.vault_path(), &good[..len]).unwrap();
        assert!(
            matches!(store.unlock(MASTER), Err(Error::Corrupt(_))),
            "cut to {len} bytes"
        );
    }
}

/// Passwords of `tests/fixtures/v1.salted` (made at d52e2d1 by
/// `.github/workflows/fixtures.yml`) and of `v2-golden.salted`.
const V1_MASTER: &str = "fixture-password-not-secret-1";
const GOLDEN_MASTER: &str = "golden-password-not-secret-2";

fn fixture(name: &str) -> std::path::PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures")
        .join(name)
}

fn golden_body() -> Body {
    body_with(&[("web", "GOLDEN_KEY", "golden value")])
}

/// Format v2 byte for byte, written with the deterministic test RNG: the
/// writer is checked against a file, not against its own reader. A missing
/// file fails the test, unless
/// `SALTED_WRITE_GOLDEN=1`, which writes it (the fixtures workflow does).
#[test]
fn format_v2_matches_the_golden_file() {
    crypto::test_rng::start();
    let (kek, salt) = password_key(GOLDEN_MASTER, KdfParams::DEFAULT).unwrap();
    let made = seal_new(KdfParams::DEFAULT, &kek, salt, &golden_body(), true);
    crypto::test_rng::stop();
    let (file, _, recovery_key) = made.unwrap();
    let bytes = file.encode();
    let path = fixture("v2-golden.salted");

    match fs::read(&path) {
        Ok(golden) => assert!(
            bytes == golden,
            "format v2 output differs from {}",
            path.display()
        ),
        Err(_) if std::env::var_os("SALTED_WRITE_GOLDEN").is_some_and(|v| v == "1") => {
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(&path, &bytes).unwrap();
            fs::write(
                fixture("v2-golden-recovery-key.txt"),
                recovery_key.unwrap().key.as_bytes(),
            )
            .unwrap();
        }
        Err(err) => panic!(
            "{} is missing ({err}); the fixtures workflow writes it",
            path.display()
        ),
    }
}

/// Reads a committed fixture into a fresh data folder as its vault.
fn store_with_fixture(name: &str) -> (tempfile::TempDir, Store) {
    let (dir, store) = store();
    fs::write(store.vault_path(), fs::read(fixture(name)).unwrap()).unwrap();
    (dir, store)
}

fn fixture_text(name: &str) -> String {
    fs::read_to_string(fixture(name)).unwrap().trim().to_owned()
}

// The four tests below read the fixtures the fixtures workflow made
// (CI run 47637935186): v1 from the d52e2d1 writer, v2 the golden file.

#[test]
fn the_v1_fixture_opens_with_its_password_and_upgrades() {
    let (dir, store) = store_with_fixture("v1.salted");
    let v1 = fs::read(store.vault_path()).unwrap();

    let (session, new_key) = store.unlock(V1_MASTER).unwrap();

    assert_eq!(
        session.get("web", "FIXTURE_KEY").unwrap().value,
        "fixture value"
    );
    assert!(new_key.is_some(), "the fixture has a recovery slot");
    assert_eq!(version_on_disk(&store.vault_path()), Version::V2);
    assert_ne!(fs::read(dir.path().join("vault.salted.bak")).unwrap(), v1);
}

#[test]
fn the_v1_fixture_opens_with_its_recovery_key() {
    let (_dir, store) = store_with_fixture("v1.salted");

    let (session, _) = store
        .recover(&fixture_text("v1-recovery-key.txt"), OTHER)
        .unwrap();

    assert_eq!(
        session.get("web", "FIXTURE_KEY").unwrap().value,
        "fixture value"
    );
    assert_eq!(version_on_disk(&store.vault_path()), Version::V2);
}

#[test]
fn the_v2_golden_file_opens_with_its_password() {
    let (_dir, store) = store_with_fixture("v2-golden.salted");

    let (session, new_key) = store.unlock(GOLDEN_MASTER).unwrap();

    assert_eq!(
        session.get("web", "GOLDEN_KEY").unwrap().value,
        "golden value"
    );
    assert!(new_key.is_none());
}

#[test]
fn the_v2_golden_file_opens_with_its_recovery_key() {
    let (_dir, store) = store_with_fixture("v2-golden.salted");

    let (session, _) = store
        .recover(&fixture_text("v2-golden-recovery-key.txt"), OTHER)
        .unwrap();

    assert_eq!(
        session.get("web", "GOLDEN_KEY").unwrap().value,
        "golden value"
    );
}

#[test]
fn a_session_whose_file_is_put_back_to_v1_goes_stale() {
    let (_dir, store) = store();
    store.create(MASTER, false).unwrap();
    let (mut session, _) = store.unlock(MASTER).unwrap();
    let (v1, _) = v1_file(MASTER, &Body::default(), false);
    fs::write(store.vault_path(), v1.encode()).unwrap();

    assert!(matches!(session.put("web", "A", "x"), Err(Error::Stale)));
    assert_eq!(fs::read(store.vault_path()).unwrap(), v1.encode());
}

/// The key-encryption key is fixed here, not derived: a real password
/// would derive a different key at the lowered cost and fail for that
/// reason alone. With the same key, only the AAD can catch the edit.
#[test]
fn a_header_with_a_weaker_but_legal_cost_does_not_open() {
    let kek: Key = Zeroizing::new([0x42; KEY_LEN]);
    let (file, _, _) = seal_new(
        KdfParams::DEFAULT,
        &kek,
        [1; SALT_LEN],
        &body_with(&[("web", "A", "1")]),
        false,
    )
    .unwrap();
    let slot = file.slot(SlotKind::Password).unwrap();
    assert!(unwrap_slot(&file, slot, &kek).unwrap().is_some());

    let mut bytes = file.encode();
    // 256 MiB → 64 MiB: still inside the bounds, so only the AAD catches it.
    bytes[10..14].copy_from_slice(&(64u32 * 1024).to_le_bytes());
    let weakened = VaultFile::parse(&bytes).unwrap();
    let slot = weakened.slot(SlotKind::Password).unwrap();

    assert!(unwrap_slot(&weakened, slot, &kek).unwrap().is_none());
}

#[test]
fn recovery_opens_and_issues_a_new_key_the_old_one_stops_working() {
    let (_dir, store) = store();
    let first = store.create(MASTER, true).unwrap().recovery.unwrap().key;

    let second = store.recover(&first, OTHER).unwrap().1.key;

    assert!(store.unlock(OTHER).is_ok());
    let Err(Error::WrongPassword { wait, .. }) = store.recover(&first, MASTER) else {
        panic!("the used recovery key was not refused");
    };
    std::thread::sleep(wait);
    assert!(store.recover(&second, MASTER).is_ok());
}

#[test]
fn changing_the_password_leaves_an_old_copy_opening_only_the_old_contents() {
    let (_dir, store) = store();
    store.create(MASTER, false).unwrap();
    let mut session = store.unlock(MASTER).unwrap().0;
    session.put("web", "A", "old").unwrap();
    let out = tempfile::tempdir().unwrap();
    let old_copy = out.path().join("old.salted");
    session.export(&old_copy).unwrap();

    session.change_master(OTHER).unwrap();
    session.put("web", "A", "new").unwrap();

    assert!(matches!(
        store.unlock(MASTER),
        Err(Error::WrongPassword { .. })
    ));
    let old = VaultFile::parse(&fs::read(&old_copy).unwrap()).unwrap();
    let slot = old.slot(SlotKind::Password).unwrap();
    let kek = crypto::derive_key(MASTER.as_bytes(), &slot.salt, old.kdf).unwrap();
    let dek = unwrap_slot(&old, slot, &kek).unwrap().unwrap();
    assert_eq!(open_body(&old, &dek).unwrap().entries[0].value, "old");
}

#[test]
fn another_window_changing_the_password_makes_this_session_stale() {
    let (_dir, store) = store();
    store.create(MASTER, false).unwrap();
    let mut first = store.unlock(MASTER).unwrap().0;
    let mut second = store.unlock(MASTER).unwrap().0;

    second.change_master(OTHER).unwrap();

    assert!(matches!(first.put("web", "A", "x"), Err(Error::Stale)));
}

/// Two sessions, each on its own thread, released at once by a barrier,
/// save at the same moment: the file lock makes one wait for the other.
#[test]
fn two_windows_saving_at_once_merge_instead_of_overwriting() {
    let (_dir, store) = store();
    store.create(MASTER, false).unwrap();
    let barrier = std::sync::Barrier::new(2);

    std::thread::scope(|scope| {
        for key in ["A", "B"] {
            let mut session = store.unlock(MASTER).unwrap().0;
            let barrier = &barrier;
            scope.spawn(move || {
                barrier.wait();
                session.put("web", key, "1").unwrap();
            });
        }
    });

    let session = store.unlock(MASTER).unwrap().0;
    assert_eq!(session.entries().len(), 2);
}

#[test]
fn export_then_restore_on_an_empty_folder() {
    let (_dir, store) = store();
    store.create(MASTER, true).unwrap();
    let mut session = store.unlock(MASTER).unwrap().0;
    session.put("web", "A", "1").unwrap();
    let out = tempfile::tempdir().unwrap();
    let backup = out.path().join("backup.salted");
    session.export(&backup).unwrap();

    let other_dir = tempfile::tempdir().unwrap();
    let restored = Store::at(other_dir.path())
        .restore(&backup, MASTER)
        .unwrap();

    assert_eq!(restored.session.get("web", "A").unwrap().value, "1");
    assert!(restored.recovery.is_some());
    assert!(matches!(
        store.restore(&backup, MASTER),
        Err(Error::VaultExists)
    ));
}

#[test]
fn deleting_and_truncating_rewrite_the_bak_file() {
    let (dir, store) = store();
    store.create(MASTER, false).unwrap();
    let mut session = store.unlock(MASTER).unwrap().0;
    session.put("web", "A", "1").unwrap();
    session.put("web", "B", "2").unwrap();

    session.delete_key("web", "a").unwrap();
    assert_eq!(
        fs::read(dir.path().join("vault.salted.bak")).unwrap(),
        fs::read(store.vault_path()).unwrap()
    );
    assert_eq!(session.truncate().unwrap(), 1);
    assert!(session.entries().is_empty());
}

#[test]
fn projects_count_entries_with_default_first() {
    let (_dir, store) = store();
    store.create(MASTER, false).unwrap();
    let mut session = store.unlock(MASTER).unwrap().0;
    session.put("zeta", "A", "1").unwrap();
    session.put("default", "B", "2").unwrap();
    session.put("alpha", "C", "3").unwrap();
    session.put("Alpha", "D", "4").unwrap();

    assert_eq!(
        session.projects(),
        vec![
            (String::from("default"), 1),
            (String::from("alpha"), 2),
            (String::from("zeta"), 1)
        ]
    );
}

fn orphans_in(dir: &Path) -> Vec<std::path::PathBuf> {
    fs::read_dir(dir)
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .filter(|path| path.to_string_lossy().contains("vault.salted.bak.orphan-"))
        .collect()
}

/// The vault is gone but its `.bak` is not: a new vault and two saves
/// (the second copies the vault over `.bak`) leave the old `.bak` intact.
#[test]
fn an_orphaned_backup_survives_create_and_save() {
    let (dir, store) = store();
    fs::write(dir.path().join("vault.salted.bak"), b"the only copy left").unwrap();

    let created = store.create(MASTER, false).unwrap();
    let mut session = created.session;
    session.put("web", "A", "1").unwrap();
    session.put("web", "A", "2").unwrap();

    let kept = created.kept_backup.unwrap();
    assert_eq!(orphans_in(dir.path()), std::slice::from_ref(&kept));
    assert_eq!(fs::read(&kept).unwrap(), b"the only copy left");
}

#[test]
fn restore_keeps_an_orphaned_backup_aside() {
    let (_dir, store) = store();
    store.create(MASTER, false).unwrap();
    let out = tempfile::tempdir().unwrap();
    let backup = out.path().join("backup.salted");
    store.unlock(MASTER).unwrap().0.export(&backup).unwrap();
    let other = tempfile::tempdir().unwrap();
    fs::write(other.path().join("vault.salted.bak"), b"the only copy left").unwrap();

    let mut restored = Store::at(other.path())
        .restore(&backup, MASTER)
        .unwrap()
        .session;
    restored.put("web", "A", "1").unwrap();
    restored.put("web", "A", "2").unwrap();

    let kept = orphans_in(other.path());
    assert_eq!(kept.len(), 1);
    assert_eq!(fs::read(&kept[0]).unwrap(), b"the only copy left");
}

#[test]
fn create_while_locked_out_returns_the_open_vault_and_its_key() {
    let (dir, store) = store();
    let until = lockout::now() + 600;
    fs::write(
        dir.path().join(lockout::FILE),
        format!(r#"{{"fails":0,"until":{until}}}"#),
    )
    .unwrap();
    assert!(store.lockout_remaining().is_some());

    let created = store.create(MASTER, true).unwrap();

    assert!(created.recovery.is_some());
    assert!(created.session.entries().is_empty());
    assert!(store.lockout_remaining().is_none());
    assert!(store.unlock(MASTER).is_ok());
}

#[test]
fn create_clears_flags_left_by_a_vault_that_is_gone() {
    let (dir, store) = store();
    fs::write(dir.path().join("vault.salted.bak-pending-delete"), b"").unwrap();
    fs::write(dir.path().join("vault.salted.recovery-unconfirmed"), b"").unwrap();

    store.create(MASTER, false).unwrap();

    assert!(!store.backup_forget_pending());
    assert!(!store.recovery_unconfirmed());
}

/// A write that fails after `apply` changed the body (here: a folder
/// where a deletion's forget flag goes) leaves the session serving what
/// is saved.
#[test]
fn a_failed_save_does_not_change_what_the_session_serves() {
    let (dir, store) = store();
    let mut session = store.create(MASTER, false).unwrap().session;
    session.put("web", "A", "saved").unwrap();
    fs::create_dir(dir.path().join("vault.salted.bak-pending-delete")).unwrap();

    assert!(session.delete_key("web", "A").is_err());
    assert!(session.delete_project("web").is_err());
    assert!(session.truncate().is_err());

    assert_eq!(session.get("web", "A").unwrap().value, "saved");
    assert_eq!(session.entries().len(), 1);
}

/// Each one sets the flag, naming its own key, before its write; only
/// `confirm_recovery` with that key's token (or removing the slot)
/// clears it.
#[test]
fn every_operation_that_issues_a_recovery_key_marks_it_unconfirmed() {
    let (_dir, store) = store();
    let created = store.create(MASTER, true).unwrap();
    let mut session = created.session;
    assert!(store.recovery_unconfirmed(), "create");
    assert!(
        store
            .confirm_recovery(&created.recovery.unwrap().token)
            .unwrap()
    );
    assert!(!store.recovery_unconfirmed());

    let changed = session.change_master(OTHER).unwrap().unwrap();
    assert!(store.recovery_unconfirmed(), "change_master");
    assert!(store.confirm_recovery(&changed.token).unwrap());

    let set = session.set_recovery(true).unwrap().unwrap();
    assert!(store.recovery_unconfirmed(), "set_recovery(true)");
    assert!(store.confirm_recovery(&set.token).unwrap());

    let (mut session, recovered) = store.recover(&set.key, MASTER).unwrap();
    assert!(store.recovery_unconfirmed(), "recover");
    assert!(
        !store.confirm_recovery(&set.token).unwrap(),
        "a retired key"
    );
    assert!(store.recovery_unconfirmed());
    assert_ne!(recovered.token, set.token);

    session.set_recovery(false).unwrap();
    assert!(!store.recovery_unconfirmed(), "set_recovery(false)");
}

#[test]
fn restore_with_a_recovery_key_marks_it_unconfirmed() {
    let (_dir, store) = store();
    let token = store.create(MASTER, true).unwrap().recovery.unwrap().token;
    store.confirm_recovery(&token).unwrap();
    let out = tempfile::tempdir().unwrap();
    let backup = out.path().join("backup.salted");
    store.unlock(MASTER).unwrap().0.export(&backup).unwrap();
    let other = Store::at(out.path().join("restored"));

    let issued = other.restore(&backup, MASTER).unwrap().recovery.unwrap();

    assert!(other.recovery_unconfirmed());
    assert!(other.confirm_recovery(&issued.token).unwrap());
    assert!(!other.recovery_unconfirmed());
}

/// A write of a newly issued recovery key that fails (here: a folder
/// where the vault goes, so the rename fails) puts the flag back as it
/// was: the previous key's token, or no flag at all.
#[test]
fn a_failed_write_of_an_issued_key_puts_the_previous_flag_back() {
    let (_dir, store) = store();
    fs::create_dir(store.vault_path()).unwrap();
    let (kek, salt) = password_key(MASTER, KdfParams::DEFAULT).unwrap();
    let (file, _, issued) =
        seal_new(KdfParams::DEFAULT, &kek, salt, &Body::default(), true).unwrap();
    let issued = issued.unwrap();
    let write = |store: &Store| write_slots(store, &file, History::Keep, &kek, Some(&issued));

    store.mark_recovery_unconfirmed("older").unwrap();
    assert!(store.locked(write).is_err());
    assert_eq!(store.unconfirmed_token().as_deref(), Some("older"));

    store.drop_recovery_flag().unwrap();
    assert!(store.locked(write).is_err());
    assert!(!store.recovery_unconfirmed());
}

/// The token is the recovery slot's salt, in hex.
#[test]
fn the_token_names_the_recovery_slot_on_disk() {
    let (_dir, store) = store();
    let token = store.create(MASTER, true).unwrap().recovery.unwrap().token;

    let file = store.read().unwrap();
    let slot = file.slot(SlotKind::Recovery).unwrap();
    assert_eq!(token, crate::release::to_hex(&slot.salt));
}

#[test]
fn refresh_reports_a_recovery_key_removed_by_another_window() {
    let (_dir, store) = store();
    let mut first = store.create(MASTER, true).unwrap().session;
    let mut second = store.unlock(MASTER).unwrap().0;
    assert!(first.refresh().unwrap());

    second.set_recovery(false).unwrap();

    assert!(!first.refresh().unwrap());
}

/// The JSON goes straight into one buffer of the final size: a buffer
/// that grew would have been reallocated, leaving freed copies behind.
#[test]
fn pack_writes_into_one_buffer_of_the_final_size() {
    let long = "v".repeat(5000);
    let body = body_with(&[
        (
            "web",
            "A",
            "quote \" backslash \\ newline \n accent é key 🔑",
        ),
        ("web", "B", &long),
    ]);

    let packed = pack(&body).unwrap();

    assert_eq!(packed.len() % PAD_TO, 0);
    assert_eq!(packed.capacity(), packed.len());
    assert_eq!(
        unpack(&packed).unwrap().entries[0].value,
        body.entries[0].value
    );
}

#[test]
fn a_body_parse_error_never_quotes_the_contents() {
    let mut plain = 20u32.to_le_bytes().to_vec();
    plain.extend_from_slice(br#"{"entries":"secret"}"#);

    let message = unpack(&plain).err().unwrap().to_string();

    assert!(!message.contains("secret"));
}

#[test]
fn entry_debug_output_hides_the_value() {
    let printed = format!("{:?}", body_with(&[("web", "K", "sk-live-123")]).entries[0]);

    assert!(!printed.contains("sk-live-123"));
}

fn open_vault() -> (tempfile::TempDir, Store, Session) {
    let (dir, store) = store();
    let session = store.create(MASTER, false).unwrap().session;
    (dir, store, session)
}

fn note_with(text: &str) -> Note {
    Note {
        id: notes::new_id(),
        title: "T".into(),
        text: text.into(),
        created: 1,
        updated: 1,
    }
}

#[test]
fn a_body_saved_before_notes_existed_opens_with_none() {
    let json = br#"{"entries":[{"project":"web","key":"A","value":"1","updated":1}]}"#;
    let mut plain = u32::try_from(json.len()).unwrap().to_le_bytes().to_vec();
    plain.extend_from_slice(json);

    let body = unpack(&plain).unwrap();

    assert_eq!(body.entries.len(), 1);
    assert!(body.notes.is_empty());
}

#[test]
fn a_body_with_a_field_this_build_does_not_know_is_refused() {
    for json in [
        br#"{"entries":[],"future":1}"#.as_slice(),
        br#"{"entries":[{"project":"p","key":"K","value":"v","updated":1,"tag":2}]}"#,
        br#"{"entries":[],"notes":[{"id":"a","title":"T","text":"","created":1,"updated":1,"pinned":true}]}"#,
    ] {
        let mut plain = u32::try_from(json.len()).unwrap().to_le_bytes().to_vec();
        plain.extend_from_slice(json);

        let refused = unpack(&plain).err().unwrap();

        assert!(matches!(refused, Error::Corrupt(_)));
        assert!(refused.to_string().contains("newer version"));
    }
}

#[test]
fn a_body_without_notes_is_written_as_before() {
    let packed = pack(&body_with(&[("web", "A", "1")])).unwrap();
    let len = u32::from_le_bytes(packed[..4].try_into().unwrap()) as usize;
    let json = String::from_utf8_lossy(&packed[4..4 + len]);

    assert!(!json.contains("notes"));
}

#[test]
fn notes_are_padded_like_entries() {
    let mut short = body_with(&[]);
    short.notes.push(note_with("hi"));
    let mut longer = body_with(&[]);
    longer.notes.push(note_with(&"x".repeat(1000)));

    let (a, b) = (pack(&short).unwrap(), pack(&longer).unwrap());

    assert_eq!(a.len() % PAD_TO, 0);
    assert_eq!(a.len(), b.len());
    assert_eq!(unpack(&b).unwrap().notes[0].text, longer.notes[0].text);
}

#[test]
fn a_vault_over_the_file_cap_is_not_sealed() {
    let dek = crypto::new_key();
    let cap = usize::try_from(MAX_FILE_BYTES).unwrap();
    let mut body = body_with(&[]);
    body.notes.push(note_with(&"x".repeat(cap)));
    let slot = wrap(
        KdfParams::DEFAULT,
        SlotKind::Password,
        [1; SALT_LEN],
        &dek,
        &dek,
    );
    let mut file = VaultFile {
        version: Version::V2,
        kdf: KdfParams::DEFAULT,
        slots: vec![slot],
        body_params: Vec::new(),
        body: Vec::new(),
    };

    assert!(matches!(
        reseal(&dek, &body, &mut file),
        Err(Error::TooLarge(_))
    ));
}

#[test]
fn a_note_is_saved_trimmed_and_listed_without_its_text() {
    let (_dir, store, mut session) = open_vault();
    let id = session.create_note("  Wi-Fi ", "pw: hunter2").unwrap();
    drop(session);

    let session = store.unlock(MASTER).unwrap().0;
    let note = session.note(&id).unwrap();

    assert_eq!(note.title, "Wi-Fi");
    assert_eq!(note.text, "pw: hunter2");
    assert_eq!(
        session.notes(),
        [NoteInfo {
            id: id.clone(),
            title: "Wi-Fi".into(),
            updated: note.updated,
            bytes: 11,
        }]
    );
}

#[test]
fn a_note_over_a_limit_is_refused_and_nothing_is_saved() {
    let (_dir, _store, mut session) = open_vault();
    let too_long = "x".repeat(notes::MAX_TEXT_BYTES + 1);

    assert!(matches!(
        session.create_note(" ", "x"),
        Err(Error::InvalidName(_))
    ));
    assert!(matches!(
        session.create_note("T", &too_long),
        Err(Error::TooLarge(_))
    ));
    assert!(session.notes().is_empty());
    let title = "t".repeat(notes::MAX_TITLE_CHARS);
    let full = "x".repeat(notes::MAX_TEXT_BYTES);
    let id = session.create_note(&title, &full).unwrap();
    let updated = session.note(&id).unwrap().updated;
    assert!(matches!(
        session.update_note(&id, "T", &too_long, updated),
        Err(Error::TooLarge(_))
    ));
    assert_eq!(session.note(&id).unwrap().text, full);
}

#[test]
fn an_update_from_a_stale_read_is_a_conflict() {
    let (_dir, _store, mut session) = open_vault();
    let id = session.create_note("T", "").unwrap();
    let read = session.note(&id).unwrap().updated;
    session.update_note(&id, "T", "first", read).unwrap();
    let after = session.note(&id).unwrap().updated;

    let stale = session.update_note(&id, "T", "second", read);

    assert!(after > read);
    assert!(matches!(stale, Err(Error::NoteConflict)));
    assert_eq!(session.note(&id).unwrap().text, "first");
    session.update_note(&id, "T", "second", after).unwrap();
}

#[test]
fn a_missing_note_is_not_found() {
    let (dir, _store, mut session) = open_vault();

    assert!(matches!(session.note("nope"), Err(Error::NoteNotFound)));
    assert!(matches!(
        session.update_note("nope", "T", "", 0),
        Err(Error::NoteNotFound)
    ));
    assert!(matches!(
        session.delete_note("nope"),
        Err(Error::NoteNotFound)
    ));
    assert!(matches!(
        session.export_note("nope", &dir.path().join("out.txt")),
        Err(Error::NoteNotFound)
    ));
}

#[test]
fn search_finds_notes_by_title_or_text() {
    let (_dir, _store, mut session) = open_vault();
    let wifi = session.create_note("Wi-Fi", "hunter2").unwrap();
    let door = session
        .create_note("Door", "code 1234, not the WI-FI")
        .unwrap();

    let mut found = session.search_notes("wi-fi");
    found.sort();
    let mut both = vec![wifi.clone(), door];
    both.sort();

    assert_eq!(found, both);
    assert_eq!(session.search_notes("HUNTER"), [wifi]);
    assert_eq!(session.search_notes("").len(), 2);
}

#[test]
fn editing_a_note_keeps_the_bak_and_deleting_it_rewrites_the_bak() {
    let (dir, store, mut session) = open_vault();
    let id = session.create_note("T", "v1").unwrap();
    let updated = session.note(&id).unwrap().updated;
    let before_edit = fs::read(store.vault_path()).unwrap();
    let bak = dir.path().join("vault.salted.bak");

    session.update_note(&id, "T", "v2", updated).unwrap();
    assert_eq!(fs::read(&bak).unwrap(), before_edit);
    session.delete_note(&id).unwrap();

    assert_eq!(
        fs::read(&bak).unwrap(),
        fs::read(store.vault_path()).unwrap()
    );
    assert!(session.notes().is_empty());
}

#[test]
fn a_note_exports_as_plain_text_but_never_into_the_data_folder() {
    let (dir, _store, mut session) = open_vault();
    let id = session.create_note("T", "line 1\r\nline 2").unwrap();
    let out = tempfile::tempdir().unwrap();
    let dest = out.path().join("T.txt");

    session.export_note(&id, &dest).unwrap();

    assert_eq!(fs::read(&dest).unwrap(), b"line 1\r\nline 2");
    assert_eq!(fs::read_dir(out.path()).unwrap().count(), 1);
    assert!(matches!(
        session.export_note(&id, &dir.path().join("T.txt")),
        Err(Error::Unsupported(_))
    ));
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(64))]

    #[test]
    fn pack_unpack_round_trips_and_pads(entries in proptest::collection::vec(
        ("[a-z]{1,8}", "[A-Z_]{1,12}", ".{0,200}"), 0..30)) {
        let body = Body {
            entries: entries.iter().map(|(p, k, v)| Entry {
                project: p.clone(), key: k.clone(), value: v.clone(), updated: 7,
            }).collect(),
            notes: Vec::new(),
        };
        let packed = pack(&body).unwrap();
        prop_assert_eq!(packed.len() % PAD_TO, 0);
        let back = unpack(&packed).unwrap();
        prop_assert_eq!(back.entries.len(), body.entries.len());
        for (a, b) in back.entries.iter().zip(body.entries.iter()) {
            prop_assert_eq!(&a.value, &b.value);
        }
    }

    #[test]
    fn reseal_open_round_trips_under_any_data_key(dek in any::<[u8; KEY_LEN]>(),
                                                  value in ".{0,500}") {
        let dek = Zeroizing::new(dek);
        let body = body_with(&[("p", "K", &value)]);
        let mut file = VaultFile {
            version: Version::V2,
            kdf: KdfParams::DEFAULT,
            slots: vec![wrap(KdfParams::DEFAULT, SlotKind::Password, [1; SALT_LEN], &dek, &dek)],
            body_params: Vec::new(),
            body: Vec::new(),
        };
        reseal(&dek, &body, &mut file).unwrap();
        let parsed = VaultFile::parse(&file.encode()).unwrap();
        prop_assert_eq!(&open_body(&parsed, &dek).unwrap().entries[0].value, &value);
    }
}

#[test]
fn upsert_moves_updated_past_a_save_in_the_same_second() {
    let mut entries = Vec::new();
    upsert(&mut entries, "p", "K", "v1", 100);

    let kind = upsert(&mut entries, "p", "k", "v2", 100);

    assert!(matches!(kind, ChangeKind::Replaced));
    assert_eq!(entries[0].updated, 101);
}
