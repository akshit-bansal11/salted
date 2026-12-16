// An in-memory stand-in for the Rust side, injected before the page loads.
// It mirrors the command contract in app/src/main.rs and app/src/dto.rs (names,
// argument names, return shapes, failure codes). It holds no cryptography: the
// engine is tested in crates/salted-core; this file only lets a browser
// drive the page. Tests reach it through window.__fake.
(() => {
  const MIN = 15;
  const RECOVERY = "ABCD-EFGH-JKMN-PQRS-TVWX-YZ01-2345-6789-ABCD-EFGH-JKMN-PQRS-TVW0";
  const fake = {
    exists: false,
    unlocked: false,
    master: "",
    recovery: false,
    /** An older-format vault: the next unlock upgrades it (and, with a recovery key, issues a new one). */
    legacy: false,
    /** Mirrors the recovery-unconfirmed flag file Store keeps beside the vault. */
    unconfirmed: false,
    /** The token of the newest issued recovery key; only it can be confirmed. */
    token: "",
    issued: 0,
    /** Delays in flight; `lock` waits for them, like the mutex a slow Rust command holds. */
    pending: /** @type {Set<Promise<void>>} */ (new Set()),
    /** The Saltcellar-era vault file copied in at start, or "". */
    migratedFrom: "",
    /** Mirrors Created::kept_backup: the orphaned .bak create moved aside, by file name, or "". */
    keptBackup: "",
    /** @type {Map<string, {project: string, key: string, value: string, updated: number}>} */
    rows: new Map(),
    /** @type {Map<string, {id: string, title: string, text: string, created: number, updated: number}>} */
    notes: new Map(),
    /** What the next import_text_file returns: a file the person picked, or null (cancelled). */
    importFile: /** @type {{fileName: string, text: string} | null} */ (null),
    /** The file import_text_file remembers for shred_imported, by name. */
    imported: /** @type {string | null} */ (null),
    /** Names of the files shred_imported overwrote and deleted. */
    shredded: /** @type {string[]} */ ([]),
    /** What export_note_plain returns: false is the person cancelling the Save dialog. */
    exportResult: true,
    /** The notes export_note_plain wrote, as {title, text}. */
    exported: /** @type {{title: string, text: string}[]} */ ([]),
    /** What status reports for the lockout after wrong passwords; 0 is none. */
    lockoutSecs: 0,
    /** What status reports as the reason the vault cannot be opened; "" is none. */
    problem: "",
    /** The file choose_file returns, or null when the person cancels. */
    chosen: /** @type {string | null} */ (null),
    /** The backup restore opens, with the password it needs; null is no backup at all. */
    backup: /** @type {{master: string} | null} */ (null),
    /** The file name verify_download reports as verified; null fails with no release key. */
    verified: /** @type {string | null} */ (null),
    clipboard: "",
    /** @type {Map<string, Set<(e: {payload: unknown}) => void>>} */
    listeners: new Map(),
    calls: /** @type {string[]} */ ([]),
    /** Per-command delay in ms, so a test can stall a command (for example a lock mid-reveal). */
    delay: /** @type {Record<string, number>} */ ({}),
    /** Per-command failure: the command rejects with this error instead of running. */
    fail: /** @type {Record<string, {code?: string, message: string, waitMs?: number}>} */ ({}),
    emit(event, payload) {
      for (const cb of fake.listeners.get(event) ?? []) cb({ payload });
    },
  };
  window.__fake = fake;

  const fail = (code, message, waitMs = 0) => Promise.reject({ code, message, waitMs });
  const id = (project, key) => `${project.toLowerCase()}\u0000${key.toLowerCase()}`;
  // Mirrors salted-core names.rs: check_name, check_value and MAX_VALUE_BYTES.
  const NAME_CHARS = /^[\p{Alphabetic}\p{N}_\-./ @+:]+$/u;
  const checkName = (kind, name) => {
    const bad = (why) => fail("invalid-name", why);
    if (name === "") return bad(`${kind} name is empty`);
    if ([...name].length > 128) return bad(`${kind} name is longer than 128 characters`);
    if (name.trim() !== name) return bad(`${kind} name starts or ends with a space`);
    const odd = [...name].find((c) => !NAME_CHARS.test(c));
    if (odd) {
      return bad(
        `${kind} name '${name}' contains '${odd}'; use letters, digits, spaces and _ - . / @ + :`,
      );
    }
    return null;
  };
  const MAX_VALUE_BYTES = 64 * 1024;
  const checkValue = (value) =>
    new TextEncoder().encode(value).length > MAX_VALUE_BYTES
      ? fail("too-large", `value is larger than ${MAX_VALUE_BYTES / 1024} KiB`)
      : null;
  const snapshot = (saved = null) => {
    const rows = [...fake.rows.values()]
      .map(({ project, key, updated }) => ({ project, key, updated }))
      .sort((a, b) => a.project.localeCompare(b.project) || a.key.localeCompare(b.key));
    const counts = new Map();
    for (const row of rows) counts.set(row.project, (counts.get(row.project) ?? 0) + 1);
    const projects = [...counts].map(([name, count]) => ({ name, count }));
    const notes = [...fake.notes.values()]
      .map(({ id, title, text, updated }) => ({
        id,
        title,
        updated,
        bytes: new TextEncoder().encode(text).length,
      }))
      .sort((a, b) => b.updated - a.updated || a.id.localeCompare(b.id));
    return { rows, projects, notes, hasRecovery: fake.recovery, saved };
  };
  // Mirrors the core's note rules: a title of 1 to 200 characters after trimming with no
  // control characters, and at most 1 MiB of UTF-8 text.
  const MAX_NOTE_BYTES = 1024 * 1024;
  const checkTitle = (title) => {
    const bad = (why) => fail("invalid-name", why);
    if (title === "") return bad("A note needs a title.");
    if ([...title].length > 200)
      return bad("A note title can be at most 200 characters. Shorten it.");
    if (/\p{Cc}/u.test(title))
      return bad("A note title cannot hold tabs, line breaks or other control characters.");
    return null;
  };
  const checkText = (text) =>
    new TextEncoder().encode(text).length > MAX_NOTE_BYTES
      ? fail("too-large", "A note can hold at most 1 MiB of text. Split it into two notes.")
      : null;
  const noteId = () => {
    const bytes = crypto.getRandomValues(new Uint8Array(16));
    return Array.from(bytes, (b) => b.toString(16).padStart(2, "0")).join("");
  };
  const now = () => Math.floor(Date.now() / 1000);
  const addNote = (title, text, updated = now()) => {
    const id = noteId();
    fake.notes.set(id, { id, title, text, created: updated, updated });
    return id;
  };
  const NOTE_GONE = "This note no longer exists. It may have been deleted in another window.";
  const findNote = (id) => fake.notes.get(id) ?? fail("note-not-found", NOTE_GONE);
  fake.addNote = addNote;
  /** The snapshot the Rust side would send now, for emitting vault-changed from a test. */
  fake.snapshot = () => snapshot();
  /** Another window saves the note: its text changes and `updated` moves on, with no event yet. */
  fake.changeNote = (id, text) => {
    const note = fake.notes.get(id);
    note.text = text;
    note.updated += 1;
  };
  // Every issued key is unconfirmed until confirm_recovery names its token.
  const issue = () => {
    fake.issued += 1;
    fake.token = `token-${fake.issued}`;
    fake.unconfirmed = true;
    return { recoveryKey: RECOVERY, recoveryToken: fake.token };
  };
  const none = { recoveryKey: null, recoveryToken: null };
  const weak = (password) => (password.length < MIN ? "Use at least 15 characters." : null);
  const needOpen = () => (fake.unlocked ? null : fail("no-vault", "The vault is locked."));
  const needMaster = (master) => {
    if (master === fake.master) return null;
    return fail("wrong-password", "That password is not right.");
  };

  const commands = {
    status: () => ({
      vaultPath: "/fake/salted/vault.salted",
      exists: fake.exists,
      unlocked: fake.unlocked,
      lockoutSecs: fake.lockoutSecs,
      recovery: fake.recovery,
      problem: fake.problem,
      migratedFrom: fake.migratedFrom,
      recoveryUnconfirmed: fake.unconfirmed,
      backupPending: false,
    }),
    check_password: ({ password }) => {
      const problem = weak(password);
      return problem ? fail("weak-password", problem) : null;
    },
    create: ({ master, recovery }) => {
      if (fake.exists) return fail("exists", "A vault already exists.");
      const problem = weak(master);
      if (problem) return fail("weak-password", problem);
      Object.assign(fake, {
        exists: true,
        unlocked: true,
        master,
        recovery,
      });
      return {
        snapshot: snapshot(),
        ...(recovery ? issue() : none),
        upgraded: false,
        keptBackup: fake.keptBackup || null,
      };
    },
    unlock: ({ master }) => {
      if (master !== fake.master) {
        return fail("wrong-password", "That password is not right. Wait 1 s to try again.", 1000);
      }
      fake.unlocked = true;
      // Mirrors Store::unlock: upgrading an older vault with a recovery key issues a new one.
      const upgraded = fake.legacy && fake.recovery;
      fake.legacy = false;
      return {
        snapshot: snapshot(),
        ...(upgraded ? issue() : none),
        upgraded,
        keptBackup: null,
      };
    },
    recover: ({ recoveryKey, newMaster }) => {
      const clean = (text) => text.replace(/[\s-]/g, "").toUpperCase();
      if (!fake.recovery || clean(recoveryKey) !== clean(RECOVERY)) {
        return fail("bad-recovery-key", "That recovery key does not open this vault.");
      }
      const problem = weak(newMaster);
      if (problem) return fail("weak-password", problem);
      Object.assign(fake, { unlocked: true, master: newMaster });
      return { snapshot: snapshot(), ...issue(), upgraded: false, keptBackup: null };
    },
    choose_file: () => fake.chosen,
    restore: ({ master }) => {
      if (!fake.backup) return fail("io", "Choose a file first.");
      if (master !== fake.backup.master) {
        return fail("wrong-password", "That password is not right.");
      }
      Object.assign(fake, { exists: true, unlocked: true, master });
      return { snapshot: snapshot(), ...none, upgraded: false, keptBackup: null };
    },
    export_backup: ({ master }) => needOpen() ?? needMaster(master) ?? "/fake/salted-backup.salted",
    verify_download: () =>
      fake.verified ?? fail("no-release-key", "This build has no release key."),
    lock: () => {
      fake.unlocked = false;
      // A lock forgets the file just imported, as AppState does.
      fake.imported = null;
    },
    touch: () => null,
    confirm_recovery: ({ token }) => {
      if (token !== fake.token) return false;
      fake.unconfirmed = false;
      return true;
    },
    reveal: ({ project, key }) => {
      const locked = needOpen();
      if (locked) return locked;
      const row = fake.rows.get(id(project, key));
      return row ? row.value : fail("not-found", `${key} is not in ${project}.`);
    },
    copy: ({ project, key }) => {
      const row = fake.rows.get(id(project, key));
      if (!row) return fail("not-found", `${key} is not in ${project}.`);
      fake.clipboard = row.value;
      return 30;
    },
    copy_text: ({ value }) => {
      fake.clipboard = value;
      return 30;
    },
    generate: ({ length }) => ({
      value: "Xk7#".repeat(Math.ceil(length / 4)).slice(0, length),
      bits: Math.round(length * 6.5),
    }),
    save: ({ project, key, value }) => {
      const locked = needOpen();
      if (locked) return locked;
      const bad = checkName("project", project) ?? checkName("key", key) ?? checkValue(value);
      if (bad) return bad;
      const isNew = !fake.rows.has(id(project, key));
      const updated = Math.floor(Date.now() / 1000);
      fake.rows.set(id(project, key), { project, key, value, updated });
      return snapshot(isNew);
    },
    delete_key: ({ project, key }) => {
      fake.rows.delete(id(project, key));
      return snapshot();
    },
    delete_project: ({ project }) => {
      for (const [k, row] of fake.rows) {
        if (row.project.toLowerCase() === project.toLowerCase()) fake.rows.delete(k);
      }
      return snapshot();
    },
    truncate: ({ master }) => {
      const wrong = needMaster(master);
      if (wrong) return wrong;
      fake.rows.clear();
      return snapshot();
    },
    change_master: ({ currentMaster, newMaster }) => {
      const wrong = needMaster(currentMaster);
      if (wrong) return wrong;
      const problem = weak(newMaster);
      if (problem) return fail("weak-password", problem);
      fake.master = newMaster;
      return fake.recovery ? issue() : null;
    },
    set_recovery: ({ master, on }) => {
      const wrong = needMaster(master);
      if (wrong) return wrong;
      fake.recovery = on;
      fake.unconfirmed = false;
      return on ? issue() : null;
    },
    read_note: ({ id }) => {
      const note = needOpen() ?? findNote(id);
      if (note instanceof Promise) return note;
      return { id: note.id, title: note.title, text: note.text, updated: note.updated };
    },
    create_note: ({ title, text }) => {
      const clean = title.trim();
      const bad = needOpen() ?? checkTitle(clean) ?? checkText(text);
      if (bad) return bad;
      const id = addNote(clean, text);
      return { snapshot: snapshot(), id };
    },
    update_note: ({ id, title, text, expectedUpdated }) => {
      const note = needOpen() ?? findNote(id);
      if (note instanceof Promise) return note;
      if (note.updated !== expectedUpdated) {
        return fail("note-conflict", "This note was changed in another window.");
      }
      const clean = title.trim();
      const bad = checkTitle(clean) ?? checkText(text);
      if (bad) return bad;
      Object.assign(note, { title: clean, text, updated: Math.max(now(), note.updated + 1) });
      return snapshot();
    },
    delete_note: ({ id }) => {
      const note = needOpen() ?? findNote(id);
      if (note instanceof Promise) return note;
      fake.notes.delete(id);
      return snapshot();
    },
    search_notes: ({ query }) => {
      const locked = needOpen();
      if (locked) return locked;
      const q = query.toLowerCase();
      const ids = snapshot().notes.map((note) => note.id);
      return ids.filter((id) => {
        const note = fake.notes.get(id);
        return `${note.title}\n${note.text}`.toLowerCase().includes(q);
      });
    },
    // fake.importFile stands for the file the person picks; null is a cancelled Open dialog.
    import_text_file: () => {
      const locked = needOpen();
      if (locked) return locked;
      const file = fake.importFile;
      fake.imported = null;
      if (!file) return null;
      const bytes = new TextEncoder().encode(file.text).length;
      if (bytes > MAX_NOTE_BYTES) {
        return fail("too-large", "This file is larger than 1 MiB, the most a note can hold.");
      }
      // The file name minus its last extension (a leading dot starts no extension, so ".env"
      // stays ".env"); "Imported note" when that leaves nothing or no valid title.
      const stem = file.fileName.replace(/(?<=.)\.[^.]*$/, "").trim();
      const valid = stem && [...stem].length <= 200 && !/\p{Cc}/u.test(stem);
      const title = valid ? stem : "Imported note";
      const id = addNote(title, file.text);
      fake.imported = file.fileName;
      return { snapshot: snapshot(), id, fileName: file.fileName, bytes };
    },
    shred_imported: () => {
      if (!fake.imported) {
        return fail("unsupported", "Nothing to delete: the imported file is no longer remembered.");
      }
      fake.shredded.push(fake.imported);
      fake.imported = null;
      return null;
    },
    forget_imported: () => {
      fake.imported = null;
      return null;
    },
    export_note_plain: ({ id, master }) => {
      const note = needOpen() ?? needMaster(master) ?? findNote(id);
      if (note instanceof Promise) return note;
      if (fake.exportResult) fake.exported.push({ title: note.title, text: note.text });
      return fake.exportResult;
    },
  };

  window.__TAURI__ = {
    core: {
      async invoke(cmd, args = {}) {
        fake.calls.push(cmd);
        const run = commands[cmd];
        if (!run) {
          return Promise.reject({ code: "io", message: `unknown command ${cmd}`, waitMs: 0 });
        }
        if (cmd === "lock") await Promise.allSettled([...fake.pending]);
        // The command runs now and its answer arrives after the delay, like a slow call to Rust
        // that a lock overtakes.
        const failure = fake.fail[cmd];
        const outcome = await (failure
          ? Promise.reject({ code: "io", waitMs: 0, ...failure })
          : Promise.resolve().then(() => run(args))
        ).then(
          (value) => ({ value }),
          (error) => ({ error }),
        );
        const wait = fake.delay[cmd];
        if (wait) {
          const timer = new Promise((resolve) => setTimeout(resolve, wait));
          fake.pending.add(timer);
          await timer;
          fake.pending.delete(timer);
        }
        return "error" in outcome ? Promise.reject(outcome.error) : outcome.value;
      },
    },
    event: {
      listen(event, cb) {
        if (!fake.listeners.has(event)) fake.listeners.set(event, new Set());
        fake.listeners.get(event).add(cb);
        return Promise.resolve(() => fake.listeners.get(event)?.delete(cb));
      },
    },
  };
})();
