// The one place the page talks to the Rust side. Every command has a typed wrapper;
// nothing else in the page calls invoke or listen directly.

/**
 * @typedef {{ vaultPath: string, exists: boolean, unlocked: boolean, lockoutSecs: number,
 *   recovery: boolean, problem: string, migratedFrom: string,
 *   recoveryUnconfirmed: boolean, backupPending: boolean }} Status
 * @typedef {{ project: string, key: string, updated: number }} Row
 * @typedef {{ name: string, count: number }} Project
 * @typedef {{ id: string, title: string, updated: number, bytes: number }} NoteInfo
 *   `bytes`: the UTF-8 length of the note's text. A snapshot never holds note text.
 * @typedef {{ rows: Row[], projects: Project[], notes: NoteInfo[], hasRecovery: boolean,
 *   saved: boolean | null }} Snapshot
 *   `notes`: newest `updated` first.
 * @typedef {{ id: string, title: string, text: string, updated: number }} Note
 * @typedef {{ snapshot: Snapshot, id: string }} CreatedNote
 * @typedef {{ snapshot: Snapshot, id: string, fileName: string, bytes: number }} ImportedNote
 *   `fileName`: the name only, never the path.
 * @typedef {{ recoveryKey: string, recoveryToken: string }} Issued
 * @typedef {{ snapshot: Snapshot, recoveryKey: string | null, recoveryToken: string | null,
 *   upgraded: boolean, keptBackup: string | null }} Opened
 *   `upgraded`: the recovery key replaces one retired when unlock moved an older vault to the
 *   current format. `recoveryToken`: names the key just issued, so confirming it
 *   cannot confirm a newer one from another window. `keptBackup`: after create or restore, the file name (never the path) an orphaned
 *   vault.salted.bak was renamed to in Salted's folder.
 * @typedef {{ value: string, bits: number }} Generated
 * @typedef {{ code: string, message: string, waitMs: number }} Failure
 * @typedef {"backup"} FilePurpose
 * @typedef {{ upper: boolean, lower: boolean, digits: boolean, symbols: boolean }} Charsets
 */

/**
 * @template T
 * @param {string} cmd
 * @param {Record<string, unknown>} [args]
 * @returns {Promise<T>}
 */
function call(cmd, args) {
  return window.__TAURI__.core.invoke(cmd, args);
}

/**
 * Normalises whatever a rejected invoke throws (a Failure object, an Error, a string).
 * @param {unknown} err
 * @returns {Failure}
 */
export function failureOf(err) {
  if (typeof err === "object" && err !== null) {
    const { code, message, waitMs } = /** @type {Record<string, unknown>} */ (err);
    if (typeof message === "string") {
      return {
        code: typeof code === "string" ? code : "",
        message,
        waitMs: typeof waitMs === "number" ? waitMs : 0,
      };
    }
  }
  return { code: "", message: typeof err === "string" ? err : "Something failed.", waitMs: 0 };
}

/**
 * @param {unknown} err
 * @returns {string}
 */
export function messageOf(err) {
  return failureOf(err).message;
}

/** @returns {Promise<Status>} */
export const status = () => call("status");
/**
 * @param {string} password
 * @returns {Promise<void>}
 */
export const checkPassword = (password) => call("check_password", { password });
/**
 * @param {string} master
 * @param {boolean} recovery
 * @returns {Promise<Opened>}
 */
export const create = (master, recovery) => call("create", { master, recovery });
/**
 * @param {string} master
 * @returns {Promise<Opened>}
 */
export const unlock = (master) => call("unlock", { master });
/**
 * @param {string} recoveryKey
 * @param {string} newMaster
 * @returns {Promise<Opened>}
 */
export const recover = (recoveryKey, newMaster) => call("recover", { recoveryKey, newMaster });
/**
 * @param {FilePurpose} purpose
 * @returns {Promise<string | null>}
 */
export const chooseFile = (purpose) => call("choose_file", { purpose });
/**
 * @param {string} master
 * @returns {Promise<Opened>}
 */
export const restore = (master) => call("restore", { master });
/**
 * @param {string} master
 * @returns {Promise<string | null>}
 */
export const exportBackup = (master) => call("export_backup", { master });
/** @returns {Promise<string | null>} */
export const verifyDownload = () => call("verify_download");
/** @returns {Promise<void>} */
export const lock = () => call("lock");
/** @returns {Promise<void>} */
export const touch = () => call("touch");
/**
 * @param {string} project
 * @param {string} key
 * @returns {Promise<string>}
 */
export const reveal = (project, key) => call("reveal", { project, key });
/**
 * @param {string} project
 * @param {string} key
 * @returns {Promise<number>} seconds until the clipboard is cleared
 */
export const copy = (project, key) => call("copy", { project, key });
/**
 * @param {string} value
 * @returns {Promise<number>} seconds until the clipboard is cleared
 */
export const copyText = (value) => call("copy_text", { value });
/**
 * @param {number} length
 * @param {Charsets} sets
 * @returns {Promise<Generated>}
 */
export const generate = (length, sets) =>
  call("generate", {
    length,
    upper: sets.upper,
    lower: sets.lower,
    digits: sets.digits,
    symbols: sets.symbols,
  });
/**
 * @param {string} project
 * @param {string} key
 * @param {string} value
 * @returns {Promise<Snapshot>}
 */
export const save = (project, key, value) => call("save", { project, key, value });
/**
 * @param {string} project
 * @param {string} key
 * @returns {Promise<Snapshot>}
 */
export const deleteKey = (project, key) => call("delete_key", { project, key });
/**
 * @param {string} project
 * @returns {Promise<Snapshot>}
 */
export const deleteProject = (project) => call("delete_project", { project });
/**
 * @param {string} master
 * @returns {Promise<Snapshot>}
 */
export const truncate = (master) => call("truncate", { master });
/**
 * @param {string} currentMaster
 * @param {string} newMaster
 * @returns {Promise<Issued | null>} a replacement recovery key, when the vault has one
 */
export const changeMaster = (currentMaster, newMaster) =>
  call("change_master", { currentMaster, newMaster });
/**
 * @param {string} master
 * @param {boolean} on
 * @returns {Promise<Issued | null>} a new recovery key when turned on
 */
export const setRecovery = (master, on) => call("set_recovery", { master, on });
/**
 * Says the recovery key shown was typed back.
 * @param {string} token the `recoveryToken` that came with the key
 * @returns {Promise<boolean>} false when a newer key has been issued since
 */
export const confirmRecovery = (token) => call("confirm_recovery", { token });

// ---- Notes ----------------------------------------------------------------------------------

/**
 * @param {string} id
 * @returns {Promise<Note>}
 */
export const readNote = (id) => call("read_note", { id });
/**
 * @param {string} title
 * @param {string} text
 * @returns {Promise<CreatedNote>}
 */
export const createNote = (title, text) => call("create_note", { title, text });
/**
 * Fails with `note-conflict` when the stored note's `updated` is no longer `expectedUpdated`.
 * @param {string} id
 * @param {string} title
 * @param {string} text
 * @param {number} expectedUpdated
 * @returns {Promise<Snapshot>}
 */
export const updateNote = (id, title, text, expectedUpdated) =>
  call("update_note", { id, title, text, expectedUpdated });
/**
 * @param {string} id
 * @returns {Promise<Snapshot>}
 */
export const deleteNote = (id) => call("delete_note", { id });
/**
 * @param {string} query matched case-insensitively against title and text
 * @returns {Promise<string[]>} the ids of the notes that match
 */
export const searchNotes = (query) => call("search_notes", { query });
/** @returns {Promise<ImportedNote | null>} null when the person cancelled */
export const importTextFile = () => call("import_text_file", {});
/**
 * Overwrites and deletes the file just imported. The page never sends a path.
 * @returns {Promise<null>}
 */
export const shredImported = () => call("shred_imported", {});
/** @returns {Promise<null>} forgets the file just imported and leaves it on disk */
export const forgetImported = () => call("forget_imported", {});
/**
 * @param {string} id
 * @returns {Promise<boolean>} false when the person cancelled the Save dialog
 */
export const exportNotePlain = (id) => call("export_note_plain", { id });

/**
 * @template T
 * @param {string} event
 * @param {(payload: T) => void} handler
 * @returns {Promise<() => void>}
 */
export function on(event, handler) {
  return window.__TAURI__.event.listen(event, (e) => handler(/** @type {T} */ (e.payload)));
}
