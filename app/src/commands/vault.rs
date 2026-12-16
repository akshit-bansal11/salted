//! The vault itself: opening, closing, the entries and the master password.

use salted_core::{ChangeKind, Charsets, Store, check_new_master, generate_password};
use tauri::{AppHandle, State};

use crate::{
    Activity, AppState, blocking, bounded,
    dto::{Failure, Generated, Issued, Opened, Snapshot, Status},
    mutate, verified,
};

#[tauri::command(async)]
pub fn status(state: State<'_, AppState>) -> Status {
    let mut inner = state.lock();
    // "Try again" on the problem screen lands here: look at the disk again.
    if inner.store.is_none() {
        match Store::open_default() {
            Ok(store) => {
                inner.store = Some(store);
                inner.problem.clear();
            }
            Err(err) => inner.problem = err.to_string(),
        }
    }
    match &inner.store {
        Some(store) => Status {
            vault_path: store.vault_path().display().to_string(),
            exists: store.exists(),
            unlocked: inner.session.is_some(),
            lockout_secs: store.lockout_remaining().map_or(0, |left| left.as_secs()),
            recovery: inner.session.is_some() && inner.has_recovery,
            problem: String::new(),
            migrated_from: store
                .migrated_from()
                .map(|path| path.display().to_string())
                .unwrap_or_default(),
            recovery_unconfirmed: store.recovery_unconfirmed(),
            backup_pending: store.backup_forget_pending(),
        },
        None => Status {
            problem: inner.problem.clone(),
            ..Status::default()
        },
    }
}

/// Checks a new password against the policy without deriving anything, so
/// the form can say what is wrong before a slow submit.
#[tauri::command]
pub fn check_password(password: String) -> Result<(), Failure> {
    bounded(&password)?;
    Ok(check_new_master(&password)?)
}

/// Returned open: no unlock follows, so a lockout left from a vault that is
/// gone cannot drop the new recovery key.
#[tauri::command]
pub async fn create(app: AppHandle, master: String, recovery: bool) -> Result<Opened, Failure> {
    bounded(&master)?;
    blocking(app, move |state| {
        let store = state.store()?;
        let before = store.modified();
        let created = store.create(&master, recovery)?;
        let snapshot = state.lock().enter(created.session, recovery, before);
        Ok(Opened::new(
            snapshot,
            created.recovery,
            created.kept_backup.as_deref(),
        ))
    })
    .await
}

/// Upgrading a format v1 vault that had a recovery key issues a new one,
/// shown once like any other.
#[tauri::command]
pub async fn unlock(app: AppHandle, master: String) -> Result<Opened, Failure> {
    bounded(&master)?;
    blocking(app, move |state| {
        let store = state.store()?;
        let before = store.modified();
        let (session, recovery_key) = store.unlock(&master)?;
        let has_recovery = session.has_recovery();
        let upgraded = recovery_key.is_some();
        let snapshot = state.lock().enter(session, has_recovery, before);
        Ok(Opened {
            upgraded,
            ..Opened::new(snapshot, recovery_key, None)
        })
    })
    .await
}

/// Opens the vault with its recovery key and sets a new master password.
#[tauri::command]
pub async fn recover(
    app: AppHandle,
    recovery_key: String,
    new_master: String,
) -> Result<Opened, Failure> {
    bounded(&new_master)?;
    blocking(app, move |state| {
        let store = state.store()?;
        let before = store.modified();
        let (session, fresh) = store.recover(&recovery_key, &new_master)?;
        let snapshot = state.lock().enter(session, true, before);
        Ok(Opened::new(snapshot, Some(fresh), None))
    })
    .await
}

/// Restores the backup chosen in `choose_file`, if its password opens it.
/// The restored vault has a recovery key exactly when a new one is issued.
#[tauri::command]
pub async fn restore(app: AppHandle, master: String) -> Result<Opened, Failure> {
    bounded(&master)?;
    blocking(app, move |state| {
        let (store, backup) = {
            let inner = state.lock();
            (inner.store()?.clone(), inner.chosen()?)
        };
        let before = store.modified();
        let restored = store.restore(&backup, &master)?;
        let mut inner = state.lock();
        inner.chosen = None;
        let has_recovery = restored.recovery.is_some();
        let snapshot = inner.enter(restored.session, has_recovery, before);
        Ok(Opened::new(
            snapshot,
            restored.recovery,
            restored.kept_backup.as_deref(),
        ))
    })
    .await
}

#[tauri::command(async)]
pub fn lock(state: State<'_, AppState>) {
    state.lock().lock_vault();
}

/// Activity in the page. Ignored past the idle limit, so waking the
/// computer and moving the mouse does not keep a vault open that should
/// have locked during the sleep.
#[tauri::command(async)]
pub fn touch(state: State<'_, AppState>) {
    let mut inner = state.lock();
    if !inner.expired() {
        inner.active = Activity::now();
    }
}

#[tauri::command(async)]
pub fn reveal(state: State<'_, AppState>, project: String, key: String) -> Result<String, Failure> {
    let mut inner = state.lock();
    Ok(inner.session()?.get(&project, &key)?.value.clone())
}

#[tauri::command(async)]
pub fn generate(
    state: State<'_, AppState>,
    length: usize,
    upper: bool,
    lower: bool,
    digits: bool,
    symbols: bool,
) -> Result<Generated, Failure> {
    state.lock().session()?;
    let sets = Charsets {
        upper,
        lower,
        digits,
        symbols,
    };
    let value = generate_password(length, sets)?;
    Ok(Generated {
        value: value.as_str().to_owned(),
        bits: sets.bits(length),
    })
}

#[tauri::command(async)]
pub fn save(
    state: State<'_, AppState>,
    project: String,
    key: String,
    value: String,
) -> Result<Snapshot, Failure> {
    let mut inner = state.lock();
    let before = inner.modified();
    let kind = inner.session()?.put(&project, &key, &value)?;
    inner.seen = before;
    let mut snapshot = inner.snapshot()?;
    snapshot.saved = Some(kind == ChangeKind::Added);
    Ok(snapshot)
}

#[tauri::command(async)]
pub fn delete_key(
    state: State<'_, AppState>,
    project: String,
    key: String,
) -> Result<Snapshot, Failure> {
    mutate(&state, |session| session.delete_key(&project, &key))
}

#[tauri::command(async)]
pub fn delete_project(state: State<'_, AppState>, project: String) -> Result<Snapshot, Failure> {
    mutate(&state, |session| {
        session.delete_project(&project).map(|_| ())
    })
}

/// Deletes every key, and the `.bak` beside the vault. Re-asks the password.
#[tauri::command]
pub async fn truncate(app: AppHandle, master: String) -> Result<Snapshot, Failure> {
    blocking(app, move |state| {
        verified(state, &master)?;
        mutate(state, |session| session.truncate().map(|_| ()))
    })
    .await
}

/// Returns the replacement recovery key when the vault has one.
#[tauri::command]
pub async fn change_master(
    app: AppHandle,
    current_master: String,
    new_master: String,
) -> Result<Option<Issued>, Failure> {
    bounded(&new_master)?;
    blocking(app, move |state| {
        verified(state, &current_master)?;
        let mut inner = state.lock();
        let before = inner.modified();
        let fresh = inner.session()?.change_master(&new_master)?;
        inner.seen = before;
        Ok(fresh.map(Issued::from))
    })
    .await
}

/// Issues a new recovery key (`on`), returned once, or removes it.
#[tauri::command]
pub async fn set_recovery(
    app: AppHandle,
    master: String,
    on: bool,
) -> Result<Option<Issued>, Failure> {
    blocking(app, move |state| {
        verified(state, &master)?;
        let mut inner = state.lock();
        let before = inner.modified();
        let fresh = inner.session()?.set_recovery(on)?;
        inner.seen = before;
        inner.has_recovery = on;
        Ok(fresh.map(Issued::from))
    })
    .await
}

/// The page reports that the recovery key that came with `token` was typed
/// back. `false` when a newer key was issued since: the flag stays, and the
/// next unlock asks for a new key. Takes the file lock, so never under the
/// state lock.
#[tauri::command(async)]
pub fn confirm_recovery(state: State<'_, AppState>, token: String) -> Result<bool, Failure> {
    Ok(state.store()?.confirm_recovery(&token)?)
}
