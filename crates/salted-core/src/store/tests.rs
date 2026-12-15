use super::*;

fn vars(
    pairs: &'static [(&'static str, &'static str)],
) -> impl Fn(&'static str) -> Option<OsString> {
    move |name| {
        pairs
            .iter()
            .find(|(key, _)| *key == name)
            .map(|(_, value)| OsString::from(value))
    }
}

#[test]
fn the_override_wins() {
    let env = vars(&[("SALTED_DIR", "/x"), ("LOCALAPPDATA", "/y")]);

    assert_eq!(locate(&env), Some(PathBuf::from("/x")));
    assert_eq!(locate_old(&env), None);
}

#[test]
fn an_empty_or_relative_data_folder_is_refused() {
    for env in [
        vars(&[("SALTED_DIR", "")]),
        vars(&[("SALTED_DIR", "relative/salted")]),
        vars(&[("HOME", ""), ("LOCALAPPDATA", ""), ("XDG_DATA_HOME", "")]),
    ] {
        assert!(matches!(data_dir(&env), Err(Error::Unsupported(_))));
    }
    let none = vars(&[]);
    assert!(matches!(data_dir(&none), Err(Error::Unsupported(_))));
}

#[cfg(windows)]
#[test]
fn windows_uses_local_app_data() {
    let env = vars(&[("LOCALAPPDATA", "/local"), ("HOME", "/home/a")]);

    assert_eq!(locate(&env), Some(PathBuf::from("/local/Salted")));
    assert_eq!(locate_old(&env), Some(PathBuf::from("/local/saltcellar")));
}

#[cfg(target_os = "macos")]
#[test]
fn macos_uses_application_support() {
    let env = vars(&[
        ("HOME", "/Users/a"),
        ("XDG_DATA_HOME", "/xdg"),
        ("LOCALAPPDATA", "/local"),
    ]);

    assert_eq!(
        locate(&env),
        Some(PathBuf::from("/Users/a/Library/Application Support/Salted"))
    );
    assert_eq!(
        locate_old(&env),
        Some(PathBuf::from(
            "/Users/a/Library/Application Support/saltcellar"
        ))
    );
}

#[cfg(target_os = "linux")]
#[test]
fn linux_uses_xdg_data_home() {
    let env = vars(&[
        ("XDG_DATA_HOME", "/xdg"),
        ("HOME", "/home/a"),
        ("LOCALAPPDATA", "/local"),
    ]);

    assert_eq!(locate(&env), Some(PathBuf::from("/xdg/salted")));
    assert_eq!(locate_old(&env), Some(PathBuf::from("/xdg/saltcellar")));
}

#[cfg(target_os = "linux")]
#[test]
fn linux_falls_back_to_local_share() {
    let env = vars(&[("XDG_DATA_HOME", "relative/data"), ("HOME", "/home/a")]);

    assert_eq!(
        locate(&env),
        Some(PathBuf::from("/home/a/.local/share/salted"))
    );
    assert_eq!(
        locate_old(&env),
        Some(PathBuf::from("/home/a/.local/share/saltcellar"))
    );
}

#[cfg(unix)]
fn mode(path: &Path) -> u32 {
    use std::os::unix::fs::PermissionsExt;
    fs::metadata(path).unwrap().permissions().mode() & 0o777
}

#[cfg(unix)]
#[test]
fn unix_files_and_folder_are_private() {
    let (_base, old, mut store) = old_and_new();

    store.migrate_from(&old).unwrap();
    let vault = store.vault_path();
    let backup = store.dir().join(BACKUP);
    replace(&temp_beside(&vault), &vault, &backup, b"new", &|_| true).unwrap();
    crate::lockout::fail(store.dir());

    assert_eq!(mode(store.dir()), 0o700);
    for file in [
        vault,
        backup,
        store.dir().join(LOCK),
        store.dir().join(crate::lockout::FILE),
    ] {
        assert_eq!(mode(&file), 0o600, "{}", file.display());
    }
}

/// A pre-rename folder holding `vault.saltcellar` (and its `.bak`), and an
/// empty new folder beside it.
fn old_and_new() -> (tempfile::TempDir, PathBuf, Store) {
    let base = tempfile::tempdir().unwrap();
    let old = base.path().join(OLD_DIR);
    fs::create_dir(&old).unwrap();
    fs::write(old.join(OLD_VAULT), old_vault()).unwrap();
    fs::write(old.join(OLD_BACKUP), old_backup()).unwrap();
    let store = Store::at(base.path().join(DIR));
    (base, old, store)
}

/// Two different files that parse as vaults: the old vault and its `.bak`.
fn old_vault() -> Vec<u8> {
    a_file_to_write().encode()
}

fn old_backup() -> Vec<u8> {
    let mut file = a_file_to_write();
    file.body = vec![6; 32];
    file.encode()
}

/// The `.bak.orphan-` files in `dir`.
fn orphans(dir: &Path) -> Vec<PathBuf> {
    fs::read_dir(dir)
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .filter(|path| path.to_string_lossy().contains(".bak.orphan-"))
        .collect()
}

/// A damaged old vault is an error naming it, never a folder that looks
/// empty; its good `.bak` is kept aside once, however often the app starts.
#[test]
fn a_damaged_old_vault_is_an_error_and_its_good_backup_is_kept_aside() {
    let (_base, old, mut store) = old_and_new();
    fs::write(old.join(OLD_VAULT), b"not a vault").unwrap();

    let Err(Error::Corrupt(why)) = store.migrate_from(&old) else {
        panic!("a damaged old vault is a Corrupt error");
    };
    assert!(matches!(store.migrate_from(&old), Err(Error::Corrupt(_))));

    let kept = orphans(store.dir());
    assert_eq!(kept.len(), 1);
    assert_eq!(fs::read(&kept[0]).unwrap(), old_backup());
    assert!(why.contains(&old.join(OLD_VAULT).display().to_string()));
    assert!(why.contains(&kept[0].display().to_string()));
    assert!(!store.exists());
    assert!(!store.dir().join(BACKUP).exists());
    assert!(!store.dir().join(MIGRATED).exists());
    assert_eq!(store.migrated_from(), None);
}

#[test]
fn a_damaged_old_vault_with_no_backup_is_an_error_that_keeps_nothing() {
    let (_base, old, mut store) = old_and_new();
    fs::write(old.join(OLD_VAULT), b"not a vault").unwrap();
    fs::remove_file(old.join(OLD_BACKUP)).unwrap();

    let Err(Error::Corrupt(why)) = store.migrate_from(&old) else {
        panic!("a damaged old vault is a Corrupt error");
    };

    assert!(why.contains(&old.join(OLD_VAULT).display().to_string()));
    assert!(orphans(store.dir()).is_empty());
    assert!(!store.exists());
    assert!(!store.dir().join(BACKUP).exists());
    assert!(!store.dir().join(MIGRATED).exists());
    assert_eq!(store.migrated_from(), None);
}

#[test]
fn an_old_backup_that_does_not_parse_is_skipped() {
    let (_base, old, mut store) = old_and_new();
    fs::write(old.join(OLD_BACKUP), b"not a vault").unwrap();

    store.migrate_from(&old).unwrap();

    assert_eq!(fs::read(store.vault_path()).unwrap(), old_vault());
    assert!(!store.dir().join(BACKUP).exists());
}

#[test]
fn a_deleted_vault_is_not_copied_in_again_from_the_old_folder() {
    let (_base, old, mut store) = old_and_new();
    store.migrate_from(&old).unwrap();
    fs::remove_file(store.vault_path()).unwrap();

    let mut again = Store::at(store.dir().to_path_buf());
    again.migrate_from(&old).unwrap();

    assert!(!again.exists());
    assert_eq!(again.migrated_from(), None);
}

#[test]
fn an_existing_vault_marks_the_migration_done() {
    let (_base, old, mut store) = old_and_new();
    fs::create_dir_all(store.dir()).unwrap();
    fs::write(store.vault_path(), b"current").unwrap();

    store.migrate_from(&old).unwrap();
    fs::remove_file(store.vault_path()).unwrap();
    store.migrate_from(&old).unwrap();

    assert!(!store.exists());
}

/// Migrated by a build without the marker, then the vault went but its
/// `.bak` stayed: migrating again keeps that `.bak` aside, byte for byte.
#[test]
fn migrating_keeps_an_orphaned_backup_aside() {
    let (_base, old, mut store) = old_and_new();
    fs::create_dir_all(store.dir()).unwrap();
    fs::write(store.dir().join(BACKUP), b"newer orphaned backup").unwrap();

    store.migrate_from(&old).unwrap();

    let orphans = orphans(store.dir());
    assert_eq!(orphans.len(), 1);
    assert_eq!(fs::read(&orphans[0]).unwrap(), b"newer orphaned backup");
    assert_eq!(fs::read(store.dir().join(BACKUP)).unwrap(), old_backup());
}

#[test]
fn migrates_when_only_the_old_vault_exists() {
    let (_base, old, mut store) = old_and_new();

    store.migrate_from(&old).unwrap();

    assert_eq!(fs::read(store.vault_path()).unwrap(), old_vault());
    assert_eq!(fs::read(store.dir().join(BACKUP)).unwrap(), old_backup());
    assert_eq!(store.migrated_from(), Some(old.join(OLD_VAULT).as_path()));
}

#[test]
fn does_nothing_when_the_new_vault_exists() {
    let (_base, old, mut store) = old_and_new();
    fs::create_dir(store.dir()).unwrap();
    fs::write(store.vault_path(), b"new vault bytes").unwrap();

    store.migrate_from(&old).unwrap();

    assert_eq!(fs::read(store.vault_path()).unwrap(), b"new vault bytes");
    assert!(!store.dir().join(BACKUP).exists());
    assert_eq!(store.migrated_from(), None);
}

#[test]
fn leaves_the_old_files_byte_identical() {
    let (_base, old, mut store) = old_and_new();

    store.migrate_from(&old).unwrap();

    assert_eq!(fs::read(old.join(OLD_VAULT)).unwrap(), old_vault());
    assert_eq!(fs::read(old.join(OLD_BACKUP)).unwrap(), old_backup());
    let mut left: Vec<_> = fs::read_dir(&old)
        .unwrap()
        .map(|entry| entry.unwrap().file_name())
        .collect();
    left.sort();
    assert_eq!(left, [OLD_VAULT, OLD_BACKUP].map(OsString::from));
}

#[test]
fn a_missing_old_folder_is_fine() {
    let base = tempfile::tempdir().unwrap();
    let mut store = Store::at(base.path().join(DIR));

    store.migrate_from(&base.path().join(OLD_DIR)).unwrap();

    assert!(!store.exists());
    assert_eq!(store.migrated_from(), None);
}

#[test]
fn no_folder_at_all_is_none() {
    assert_eq!(locate(vars(&[])), None);
}

fn a_file_to_write() -> VaultFile {
    use crate::{
        crypto::{KdfParams, SALT_LEN, V2_PARAMS_LEN},
        format::{Slot, SlotKind, Version, WRAPPED_LEN},
    };
    VaultFile {
        version: Version::V2,
        kdf: KdfParams::DEFAULT,
        slots: vec![Slot {
            kind: SlotKind::Password,
            salt: [1; SALT_LEN],
            params: vec![2; V2_PARAMS_LEN],
            wrapped: [3; WRAPPED_LEN],
        }],
        body_params: vec![4; V2_PARAMS_LEN],
        body: vec![5; 32],
    }
}

/// A write whose read-back fails (here: a check that refuses whatever
/// reached the disk, standing in for a corrupting disk) leaves the vault
/// and its .bak byte for byte as they were, and no temporary file.
#[test]
fn a_write_that_does_not_read_back_changes_nothing() {
    let dir = tempfile::tempdir().unwrap();
    let store = Store::at(dir.path());
    fs::write(store.vault_path(), b"current vault").unwrap();
    fs::write(dir.path().join(BACKUP), b"current backup").unwrap();

    for history in [History::Keep, History::Forget] {
        let written = store.write(&a_file_to_write(), history, &|_| false);

        assert!(matches!(written, Err(Error::Corrupt(_))));
        assert_eq!(fs::read(store.vault_path()).unwrap(), b"current vault");
        assert_eq!(
            fs::read(dir.path().join(BACKUP)).unwrap(),
            b"current backup"
        );
        let mut left: Vec<_> = fs::read_dir(dir.path())
            .unwrap()
            .map(|entry| entry.unwrap().file_name())
            .collect();
        left.sort();
        assert_eq!(left, [VAULT, BACKUP].map(OsString::from));
    }
}

/// The check sees exactly the bytes that were written, and a passing
/// check lets the write land.
#[test]
fn the_read_back_sees_the_written_bytes() {
    let dir = tempfile::tempdir().unwrap();
    let store = Store::at(dir.path());
    let file = a_file_to_write();
    let expected = file.encode();

    store
        .write(&file, History::Keep, &|bytes| bytes == expected.as_slice())
        .unwrap();

    assert_eq!(fs::read(store.vault_path()).unwrap(), expected);
}

#[test]
fn a_pending_backup_drop_happens_at_the_next_write() {
    let dir = tempfile::tempdir().unwrap();
    let store = Store::at(dir.path());
    fs::write(store.vault_path(), b"old vault").unwrap();
    fs::write(dir.path().join(BACKUP), b"retired backup").unwrap();
    store.flag_forget_backup().unwrap();
    assert!(store.backup_forget_pending());

    store
        .write(&a_file_to_write(), History::Keep, &|_| true)
        .unwrap();

    assert!(!store.backup_forget_pending());
    assert_eq!(
        fs::read(dir.path().join(BACKUP)).unwrap(),
        fs::read(store.vault_path()).unwrap()
    );
}

#[test]
fn the_unconfirmed_recovery_flag_sets_and_clears() {
    let dir = tempfile::tempdir().unwrap();
    let store = Store::at(dir.path());

    assert!(store.confirm_recovery("aa").unwrap());
    store.mark_recovery_unconfirmed("bb").unwrap();
    assert!(store.recovery_unconfirmed());
    assert!(store.confirm_recovery("bb").unwrap());
    assert!(!store.recovery_unconfirmed());
}

/// A flag that cannot be written (here a folder in its place) is an error,
/// and leaves no temporary file behind.
#[test]
fn a_recovery_flag_that_cannot_be_written_fails_cleanly() {
    let dir = tempfile::tempdir().unwrap();
    let store = Store::at(dir.path());
    fs::create_dir(dir.path().join(UNCONFIRMED)).unwrap();

    assert!(store.mark_recovery_unconfirmed("aa").is_err());
    assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 1);
}

/// A token for another key, or none, never clears the flag.
#[test]
fn only_the_token_of_the_pending_key_confirms_it() {
    let dir = tempfile::tempdir().unwrap();
    let store = Store::at(dir.path());
    store.mark_recovery_unconfirmed("newer").unwrap();

    assert!(!store.confirm_recovery("older").unwrap());
    assert!(!store.confirm_recovery("").unwrap());
    assert!(store.recovery_unconfirmed());
    assert!(store.confirm_recovery("newer").unwrap());
    assert!(!store.recovery_unconfirmed());
}

/// A hard link to the old `.bak` still reads the old bytes afterwards:
/// the `.bak` was replaced by a rename, never rewritten in place.
#[test]
fn the_backup_is_replaced_whole_never_rewritten_in_place() {
    for history in [History::Keep, History::Forget] {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::at(dir.path());
        fs::write(store.vault_path(), b"current vault").unwrap();
        fs::write(dir.path().join(BACKUP), b"older backup").unwrap();
        let held = dir.path().join("held");
        fs::hard_link(dir.path().join(BACKUP), &held).unwrap();

        store.write(&a_file_to_write(), history, &|_| true).unwrap();

        let expected = match history {
            History::Keep => b"current vault".to_vec(),
            History::Forget => a_file_to_write().encode(),
        };
        assert_eq!(fs::read(dir.path().join(BACKUP)).unwrap(), expected);
        assert_eq!(fs::read(&held).unwrap(), b"older backup");
        let mut left: Vec<_> = fs::read_dir(dir.path())
            .unwrap()
            .map(|entry| entry.unwrap().file_name())
            .collect();
        left.sort();
        assert_eq!(left, ["held", VAULT, BACKUP].map(OsString::from));
    }
}

/// The flag is on disk before anything replaces the vault (the read-back
/// check runs just before the rename), so a crash between the rename and
/// the overwrite of the `.bak` leaves the `.bak` flagged.
#[test]
fn a_forgetting_write_flags_the_backup_before_the_vault_changes() {
    let dir = tempfile::tempdir().unwrap();
    let store = Store::at(dir.path());
    fs::write(store.vault_path(), b"old vault").unwrap();
    fs::write(dir.path().join(BACKUP), b"retired backup").unwrap();
    let flagged_first = std::cell::Cell::new(false);

    store
        .write(&a_file_to_write(), History::Forget, &|_| {
            flagged_first.set(store.backup_forget_pending());
            true
        })
        .unwrap();

    assert!(flagged_first.get());
    assert!(!store.backup_forget_pending());
    assert_eq!(
        fs::read(dir.path().join(BACKUP)).unwrap(),
        fs::read(store.vault_path()).unwrap()
    );
}

/// Once the rename has landed, a `.bak` that cannot be overwritten (here
/// a folder in its place) does not fail the write: the drop is deferred.
#[test]
fn a_failed_forget_after_the_rename_still_reports_the_write() {
    let dir = tempfile::tempdir().unwrap();
    let store = Store::at(dir.path());
    fs::create_dir(dir.path().join(BACKUP)).unwrap();
    let file = a_file_to_write();

    store.write(&file, History::Forget, &|_| true).unwrap();

    assert_eq!(fs::read(store.vault_path()).unwrap(), file.encode());
    assert!(store.backup_forget_pending());
}

#[test]
fn taking_the_lock_sweeps_only_orphan_vault_temp_files() {
    let dir = tempfile::tempdir().unwrap();
    let store = Store::at(dir.path());
    let orphans = [
        "vault.salted.0123456789abcdef.tmp",
        "vault.salted.bak.1123456789abcdef.tmp",
        "vault.salted.lockout.2123456789abcdef.tmp",
    ];
    let kept = [
        "vault.salted.FEDCBA9876543210.tmp", // upper case; different digits, since Windows and macOS file names ignore case
        "vault.salted.0123.tmp",
        "vault.saltedx.3123456789abcdef.tmp",
        "notes.0123456789abcdef.tmp",
    ];
    for name in orphans {
        fs::write(dir.path().join(name), b"old ciphertext").unwrap();
    }
    for name in kept {
        fs::write(dir.path().join(name), b"keep").unwrap();
    }

    store.locked(|_| Ok(())).unwrap();

    for name in orphans {
        assert!(!dir.path().join(name).exists(), "{name}");
    }
    for name in kept {
        assert!(dir.path().join(name).exists(), "{name}");
    }
}

#[test]
fn an_orphan_backup_is_renamed_never_overwritten() {
    let dir = tempfile::tempdir().unwrap();
    let store = Store::at(dir.path());
    fs::write(dir.path().join(BACKUP), b"second").unwrap();
    let earlier = dir
        .path()
        .join(format!("{BACKUP}.orphan-{}", lockout::now()));
    fs::write(&earlier, b"first").unwrap();

    let kept = store.keep_orphan_backup().unwrap().unwrap();

    assert_ne!(kept, earlier);
    assert_eq!(fs::read(&earlier).unwrap(), b"first");
    assert_eq!(fs::read(&kept).unwrap(), b"second");
    assert!(!dir.path().join(BACKUP).exists());
}

#[test]
fn an_export_into_the_data_folder_is_refused() {
    let dir = tempfile::tempdir().unwrap();
    let store = Store::at(dir.path());
    fs::write(store.vault_path(), a_file_to_write().encode()).unwrap();
    fs::write(dir.path().join(BACKUP), b"backup").unwrap();

    for dest in [
        store.vault_path(),
        dir.path().join(BACKUP),
        dir.path().join(LOCK),
        dir.path().join("copy.salted"),
    ] {
        assert!(matches!(store.copy_to(&dest), Err(Error::Unsupported(_))));
    }
    assert_eq!(fs::read(dir.path().join(BACKUP)).unwrap(), b"backup");
}

/// An existing destination is replaced whole through a temporary file,
/// never truncated in place, and no temporary file is left.
#[test]
fn an_export_replaces_the_destination_whole() {
    let dir = tempfile::tempdir().unwrap();
    let store = Store::at(dir.path());
    let vault = a_file_to_write().encode();
    fs::write(store.vault_path(), &vault).unwrap();
    let out = tempfile::tempdir().unwrap();
    let dest = out.path().join("backup.salted");
    fs::write(&dest, b"an older, longer backup that must be replaced").unwrap();

    store.copy_to(&dest).unwrap();

    assert_eq!(fs::read(&dest).unwrap(), vault);
    assert_eq!(fs::read_dir(out.path()).unwrap().count(), 1);
}

#[test]
fn an_export_of_a_file_that_is_not_a_vault_leaves_the_destination() {
    let dir = tempfile::tempdir().unwrap();
    let store = Store::at(dir.path());
    fs::write(store.vault_path(), b"not a vault").unwrap();
    let out = tempfile::tempdir().unwrap();
    let dest = out.path().join("backup.salted");
    fs::write(&dest, b"previous backup").unwrap();

    assert!(matches!(store.copy_to(&dest), Err(Error::Corrupt(_))));
    assert_eq!(fs::read(&dest).unwrap(), b"previous backup");
    assert_eq!(fs::read_dir(out.path()).unwrap().count(), 1);
}

#[test]
fn a_file_over_the_cap_is_never_read() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("big");
    let file = File::create(&path).unwrap();
    file.set_len(MAX_FILE_BYTES + 1).unwrap();

    assert!(matches!(read_vault_file(&path), Err(Error::TooLarge(_))));
}
