// The Notes view: the list of notes, its search and the editor that saves as you type. The
// page holds the text of the open note only, in its textarea; every other note's text stays
// on the Rust side until it is opened.

import * as api from "./api.js";
import { askDialog, confirmDialog, modal } from "./dialogs.js";
import { alertLine, button, flip, h, run, topsOf, uid } from "./dom.js";
import {
  dateOf,
  formatDate,
  hooks,
  MASTER_FIELD,
  say,
  sayError,
  state,
  visibleNotes,
} from "./state.js";
import { commitPending, deferDelete, UNDO_NOTE } from "./undo.js";

/** The core's limit on a note's text: 1 MiB of UTF-8. */
const MAX_NOTE_BYTES = 1024 * 1024;
const SAVE_AFTER_MS = 1000;
const SEARCH_AFTER_MS = 200;
const NEW_TITLE = "Untitled note";
const TOO_LARGE = "A note can hold at most 1 MiB of text. Split it into two notes.";
const SHRED_WORDING =
  "Salted overwrites the file, renames it and deletes it. On SSDs, and where Windows, backup or sync tools kept copies, the old text may still be recoverable. Full-disk encryption (BitLocker, FileVault, LUKS) protects those copies.";

/**
 * @typedef {{ section: HTMLElement, heading: HTMLElement, meta: HTMLElement,
 *   search: HTMLInputElement, list: HTMLUListElement, empty: HTMLElement,
 *   editor: HTMLElement, placeholder: HTMLElement, title: HTMLInputElement,
 *   text: HTMLTextAreaElement, status: HTMLElement, size: HTMLElement,
 *   newButton: HTMLButtonElement }} NotesView
 */

/** @type {NotesView | null} */
let view = null;
/** The open note and its `updated` as last saved. Its title and text live only in the editor. */
let open = /** @type {{ id: string, updated: number } | null} */ (null);
/** The editor holds changes the vault does not have yet. */
let dirty = false;
/** Counts edits, so a save that finished while more was typed leaves the note dirty. */
let edits = 0;
/** A conflict dialog is open: nothing saves until the person chooses. */
let conflict = false;
/** @type {Promise<void> | null} the save being sent */
let inFlight = null;
/** @type {number | undefined} */
let saveTimer;
/** @type {number | undefined} */
let searchTimer;
/** The ids the search matched, or null with no search. */
let matches = /** @type {Set<string> | null} */ (null);
/** Bumped per search and per note opened, so only the latest answer is shown. */
let searchSeq = 0;
let openSeq = 0;
let busy = false;

/** @returns {api.NoteInfo[]} the notes, except one waiting to be deleted */
const notesInfo = () => visibleNotes();

/** @param {string} text */
const bytesOf = (text) => new TextEncoder().encode(text).length;

/**
 * @param {number} bytes
 * @returns {string} "12 bytes" or "1.2 KiB"
 */
function sizeText(bytes) {
  if (bytes < 1024) return `${bytes} ${bytes === 1 ? "byte" : "bytes"}`;
  return `${(bytes / 1024).toFixed(1)} KiB`;
}

/** @param {number} n */
export function notesWord(n) {
  return `${n} ${n === 1 ? "note" : "notes"}`;
}

/** @param {string} text */
function setStatus(text) {
  if (view) view.status.textContent = text;
}

function paintSize() {
  if (!view) return;
  const bytes = bytesOf(view.text.value);
  const over = bytes > MAX_NOTE_BYTES;
  view.size.textContent = `${sizeText(bytes)} of 1 MiB`;
  view.size.classList.toggle("note-size-over", over);
  view.text.setAttribute("aria-invalid", String(over));
}

/** @returns {api.NoteInfo[]} the notes the search lets through */
function shownNotes() {
  const all = notesInfo();
  return matches ? all.filter((note) => matches?.has(note.id)) : all;
}

/** @param {string} id */
function itemOf(id) {
  return view
    ? [...view.list.querySelectorAll("button")].find((item) => item.dataset.id === id)
    : undefined;
}

/** @param {HTMLElement} li */
const noteKey = (li) => li.dataset.id ?? "";

function paintList() {
  if (!view) return;
  const active = document.activeElement;
  const focusedId =
    active instanceof HTMLElement && view.list.contains(active) ? active.dataset.id : undefined;
  const all = notesInfo();
  const shown = shownNotes();
  const before = topsOf(view.list.querySelectorAll("li"), noteKey);
  view.list.replaceChildren(
    ...shown.map((note) => {
      const item = h(
        "button",
        {
          type: "button",
          class: "note-item",
          "aria-current": open?.id === note.id ? "true" : null,
          "data-id": note.id,
        },
        h("span", { class: "note-item-title" }, note.title),
        h(
          "time",
          {
            class: "note-item-when",
            datetime: note.updated > 0 ? dateOf(note.updated).toISOString() : null,
          },
          formatDate(note.updated),
        ),
      );
      item.addEventListener("click", () => void openNote(note.id));
      return h("li", { "data-id": note.id }, item);
    }),
  );
  flip(before, view.list.querySelectorAll("li"), noteKey);
  if (focusedId) itemOf(focusedId)?.focus();
  const query = view.search.value.trim();
  view.empty.replaceChildren();
  if (shown.length === 0) {
    view.empty.append(
      all.length === 0
        ? h("p", {}, "No notes yet. Notes are encrypted on this computer, like your keys.")
        : h("p", {}, `No note contains “${query}”.`),
    );
  }
  view.empty.hidden = shown.length > 0;
  const verb = shown.length === 1 ? "matches" : "match";
  view.meta.textContent = matches
    ? `${shown.length} of ${notesWord(all.length)} ${verb} “${query}”`
    : notesWord(all.length);
}

/** @param {api.Note} note */
function show(note) {
  if (!view) return;
  clearTimeout(saveTimer);
  open = { id: note.id, updated: note.updated };
  dirty = false;
  conflict = false;
  view.title.value = note.title;
  view.text.value = note.text;
  view.editor.hidden = false;
  view.placeholder.hidden = true;
  setStatus("");
  paintSize();
  paintList();
}

function closeEditor() {
  clearTimeout(saveTimer);
  open = null;
  dirty = false;
  conflict = false;
  if (!view) return;
  view.title.value = "";
  view.text.value = "";
  view.editor.hidden = true;
  view.placeholder.hidden = false;
  setStatus("");
  paintList();
}

// ---- Saving -------------------------------------------------------------------------------

/**
 * Sends the open note's edits, if any. A call while a save is on its way waits for it.
 * @returns {Promise<void>}
 */
function save() {
  clearTimeout(saveTimer);
  if (inFlight) return inFlight.then(save);
  if (!open || !view || !dirty || conflict) return Promise.resolve();
  const text = view.text.value;
  if (bytesOf(text) > MAX_NOTE_BYTES) {
    setStatus(`Not saved: ${TOO_LARGE}`);
    return Promise.resolve();
  }
  inFlight = send(open.id, view.title.value, text, open.updated).finally(() => {
    inFlight = null;
  });
  return inFlight;
}

/**
 * @param {string} id
 * @param {string} title
 * @param {string} text
 * @param {number} expectedUpdated
 */
async function send(id, title, text, expectedUpdated) {
  const session = state.session;
  const at = edits;
  setStatus("Saving…");
  try {
    const snapshot = await api.updateNote(id, title, text, expectedUpdated);
    if (session !== state.session) return;
    const info = snapshot.notes.find((note) => note.id === id);
    if (open?.id === id && info) open.updated = info.updated;
    if (edits === at) dirty = false;
    setStatus(dirty ? "" : "Saved");
    hooks.applySnapshot(snapshot);
  } catch (err) {
    if (session !== state.session) return;
    const failure = api.failureOf(err);
    setStatus(`Not saved: ${failure.message}`);
    if (open?.id !== id) return;
    if (failure.code === "note-conflict") {
      conflict = true;
      void resolveConflict(id);
    } else if (failure.code === "note-not-found" && dirty) {
      void resolveDeleted(id);
    }
  }
}

/**
 * @returns {string} why the open note's edits are not saved, or "" when there are none
 */
function unsavedReason() {
  if (!open || !dirty || !view) return "";
  const status = view.status.textContent ?? "";
  const reason = status.startsWith("Not saved: ") ? status.slice("Not saved: ".length) : "";
  return (reason || "the save did not finish").replace(/\.$/, "");
}

/** @returns {Promise<boolean>} whether the open note has no unsaved edits now */
async function flush() {
  await save();
  return !dirty;
}

/** @returns {Promise<boolean>} whether the editor may show something else */
async function leaveOpen() {
  if (!open || (await flush())) return true;
  return confirmDialog({
    title: "Leave without saving?",
    message: "The latest changes to this note are not saved.",
    confirmLabel: "Leave without saving",
    danger: true,
  });
}

function edited() {
  edits += 1;
  dirty = true;
  paintSize();
  clearTimeout(saveTimer);
  if (!view || conflict) return;
  if (bytesOf(view.text.value) > MAX_NOTE_BYTES) {
    setStatus(`Not saved: ${TOO_LARGE}`);
    return;
  }
  saveTimer = window.setTimeout(() => void save(), SAVE_AFTER_MS);
}

/** @param {string} id */
async function resolveConflict(id) {
  const session = state.session;
  const m = modal("This note was changed in another window.", { dismissible: false });
  let keepMine = false;
  const load = h("button", { type: "button", class: "btn" }, "Load the other version");
  const keep = h("button", { type: "button", class: "btn btn-primary" }, "Keep mine");
  load.addEventListener("click", () => m.close());
  keep.addEventListener("click", () => {
    keepMine = true;
    m.close();
  });
  m.body.append(h("div", { class: "dialog-actions" }, load, keep));
  keep.focus();
  await m.closed;
  // Closed by a lock: the lock reset everything already.
  if (session !== state.session) return;
  conflict = false;
  if (open?.id !== id) return;
  try {
    const other = await api.readNote(id);
    if (session !== state.session || open?.id !== id) return;
    if (keepMine) {
      open.updated = other.updated;
      dirty = true;
      await save();
    } else {
      show(other);
      say("Loaded the version saved in the other window.");
    }
  } catch (err) {
    if (session !== state.session) return;
    const failure = api.failureOf(err);
    setStatus(`Not saved: ${failure.message}`);
    if (failure.code === "note-not-found" && open?.id === id && dirty) void resolveDeleted(id);
  }
}

/**
 * The open note is gone from the vault but the editor holds edits: keep them as a new note,
 * or let them go. Nothing saves while this is open.
 * @param {string} id
 */
async function resolveDeleted(id) {
  if (conflict) return;
  conflict = true;
  const session = state.session;
  const m = modal("This note was deleted in another window.", { dismissible: false });
  let saveNew = false;
  const discard = h("button", { type: "button", class: "btn" }, "Discard my changes");
  const keep = h("button", { type: "button", class: "btn btn-primary" }, "Save as a new note");
  discard.addEventListener("click", () => m.close());
  keep.addEventListener("click", () => {
    saveNew = true;
    m.close();
  });
  m.body.append(h("div", { class: "dialog-actions" }, discard, keep));
  // The choice that loses nothing has focus.
  keep.focus();
  await m.closed;
  if (session !== state.session) return;
  conflict = false;
  if (open?.id !== id || !view) return;
  if (!saveNew) {
    closeEditor();
    say("Discarded the changes to the deleted note.");
    return;
  }
  const title = view.title.value;
  const text = view.text.value;
  setStatus("Saving…");
  try {
    const created = await api.createNote(title, text);
    if (session !== state.session) return;
    const info = created.snapshot.notes.find((note) => note.id === created.id);
    show({ id: created.id, title: info?.title ?? title, text, updated: info?.updated ?? 0 });
    hooks.applySnapshot(created.snapshot);
    setStatus("Saved");
  } catch (err) {
    if (session === state.session) setStatus(`Not saved: ${api.messageOf(err)}`);
  }
}

// ---- Opening, searching -------------------------------------------------------------------

/**
 * @param {string} id
 * @returns {Promise<boolean>} whether the note is open
 */
async function openNote(id) {
  if (open?.id === id) return true;
  if (!(await leaveOpen())) return false;
  const session = state.session;
  openSeq += 1;
  const seq = openSeq;
  try {
    const note = await api.readNote(id);
    if (session !== state.session || seq !== openSeq) return false;
    show(note);
    return true;
  } catch (err) {
    if (session === state.session) sayError(api.messageOf(err));
    return false;
  }
}

/** @param {string} id */
async function reload(id) {
  const session = state.session;
  try {
    const note = await api.readNote(id);
    if (session !== state.session || open?.id !== id || dirty || inFlight) return;
    show(note);
  } catch (err) {
    if (session === state.session) sayError(api.messageOf(err));
  }
}

/** @param {number} [delay] */
function scheduleSearch(delay = SEARCH_AFTER_MS) {
  clearTimeout(searchTimer);
  searchTimer = window.setTimeout(() => void runSearch(), delay);
}

async function runSearch() {
  if (!view) return;
  const query = view.search.value.trim();
  searchSeq += 1;
  const seq = searchSeq;
  if (!query) {
    matches = null;
    paintList();
    return;
  }
  const session = state.session;
  try {
    const ids = await api.searchNotes(query);
    if (session !== state.session || seq !== searchSeq) return;
    matches = new Set(ids);
    paintList();
  } catch (err) {
    if (session === state.session) sayError(api.messageOf(err));
  }
}

/**
 * Called after every snapshot: from a change made here or, through vault-changed, elsewhere.
 */
export function paintNotes() {
  if (!view) return;
  if (open && !dirty && !inFlight && !conflict) {
    const id = open.id;
    const info = notesInfo().find((note) => note.id === id);
    if (!info) {
      closeEditor();
      say("The open note was deleted in another window.");
    } else if (info.updated !== open.updated) {
      void reload(id);
    }
  }
  // A note saved elsewhere may now match, or no longer match, the search.
  if (matches) scheduleSearch();
  paintList();
}

// ---- Commands -----------------------------------------------------------------------------

async function newNote() {
  hooks.openNotes(false);
  if (busy) return;
  busy = true;
  const session = state.session;
  try {
    if (!(await leaveOpen())) return;
    const { snapshot, id } = await api.createNote(NEW_TITLE, "");
    if (session !== state.session) return;
    hooks.applySnapshot(snapshot);
    const info = snapshot.notes.find((note) => note.id === id);
    show({ id, title: info?.title ?? NEW_TITLE, text: "", updated: info?.updated ?? 0 });
    view?.title.focus();
    view?.title.select();
  } catch (err) {
    if (session === state.session) sayError(api.messageOf(err));
  } finally {
    busy = false;
  }
}

async function importNote() {
  hooks.openNotes(false);
  if (busy) return;
  busy = true;
  const session = state.session;
  /** @type {api.ImportedNote | null} */
  let imported = null;
  try {
    if (!(await leaveOpen())) return;
    imported = await api.importTextFile();
  } catch (err) {
    if (session === state.session) sayError(api.messageOf(err));
  } finally {
    busy = false;
  }
  if (!imported || session !== state.session) return;
  hooks.applySnapshot(imported.snapshot);
  // leaveOpen already said yes to leaving, so openNote must not ask again.
  closeEditor();
  await openNote(imported.id);
  if (session === state.session) await askShred(imported.fileName, imported.bytes);
}

/**
 * After an import: overwrite and delete the original, or keep it. Escape does not close
 * this; one of the two is the answer.
 * @param {string} fileName
 * @param {number} bytes
 */
async function askShred(fileName, bytes) {
  const session = state.session;
  const m = modal(`Imported “${fileName}” (${sizeText(bytes)})`, { dismissible: false });
  const error = alertLine();
  const keep = h("button", { type: "button", class: "btn" }, "Keep it");
  const shred = h(
    "button",
    { type: "button", class: "btn btn-danger" },
    "Overwrite and delete original",
  );
  keep.addEventListener("click", () => {
    m.close();
    api.forgetImported().catch((err) => {
      if (session === state.session) sayError(api.messageOf(err));
    });
  });
  shred.addEventListener("click", () => {
    keep.disabled = true;
    void run(
      shred,
      "Deleting…",
      async () => {
        try {
          await api.shredImported();
          if (session !== state.session) return;
          m.close();
          say(`Overwrote and deleted the original ${fileName}.`);
        } finally {
          keep.disabled = false;
        }
      },
      (message) => {
        error.textContent = message;
        keep.focus();
      },
    );
  });
  m.body.append(
    h("p", {}, "The original is still on disk, unencrypted."),
    h("p", { class: "field-hint" }, SHRED_WORDING),
    error,
    h("div", { class: "dialog-actions" }, keep, shred),
  );
  // The choice that changes nothing has focus, so a stray Enter never deletes a file.
  keep.focus();
  await m.closed;
}

async function exportNote() {
  if (!open || !view) {
    sayError("Open a note first.");
    return;
  }
  const id = open.id;
  const session = state.session;
  const out = { saved: false };
  const ok = await askDialog({
    title: "Save as plain text?",
    intro:
      "The file will not be encrypted. Anyone who can open it can read it. Enter your master password to go on, then choose where to save it.",
    fields: [MASTER_FIELD],
    submitLabel: "Save as plain text",
    busyLabel: "Exporting…",
    work: async ([master = ""]) => {
      if (!master) throw new Error("Enter your master password.");
      if (open?.id !== id) throw new Error("The note was closed, so it was not exported.");
      // The file holds what the vault holds, so the latest edits go in first.
      if (!(await flush())) {
        throw new Error("This note has changes that are not saved, so it was not exported.");
      }
      out.saved = await api.exportNotePlain(id, master);
    },
  });
  if (!ok || !out.saved || session !== state.session) return;
  const title = notesInfo().find((note) => note.id === id)?.title ?? "";
  say(`Saved “${title}” as a plain text file.`);
}

async function deleteNote() {
  const session = state.session;
  if (!open || !view) {
    sayError("Open a note first.");
    return;
  }
  const id = open.id;
  const title = notesInfo().find((note) => note.id === id)?.title ?? view.title.value.trim();
  const ok = await confirmDialog({
    title: `Delete “${title}”?`,
    message: `This removes it from the vault and its backup. ${UNDO_NOTE}`,
    confirmLabel: "Delete note",
    danger: true,
  });
  if (!ok || open?.id !== id) return;
  clearTimeout(saveTimer);
  if (inFlight) await inFlight;
  // A delete still waiting is sent first, so the list below is the one that will be left.
  await commitPending();
  if (session !== state.session) return;
  const shown = shownNotes();
  const index = shown.findIndex((note) => note.id === id);
  const neighbour = shown[index + 1] ?? shown[index - 1];
  closeEditor();
  // The note leaves the list at once and the delete is sent after UNDO_MS, so Undo has
  // something to undo. Its text stays in the vault until then, never in the page.
  await deferDelete({
    kind: "note",
    id,
    name: `“${title}”`,
    commit: async () => {
      const session = state.session;
      const snapshot = await api.deleteNote(id);
      if (session === state.session) hooks.applySnapshot(snapshot);
    },
    restore: () => itemOf(id)?.focus(),
  });
  (neighbour ? itemOf(neighbour.id) : view?.newButton)?.focus();
}

// ---- The view -----------------------------------------------------------------------------

/** @returns {HTMLElement} the Notes view, hidden until the sidebar's Notes entry is chosen */
export function renderNotes() {
  hooks.clearNotes();
  const headingId = uid("notes-title");
  const heading = h("h1", { tabindex: "-1", id: headingId }, "Notes");
  const meta = h("p", { class: "meta", "aria-live": "polite" });
  const importButton = button({ label: "Import", name: "Import a text file" });
  importButton.title = "Import a text file as a note";
  importButton.addEventListener("click", () => void importNote());
  const newButton = button({ icon: "plus", label: "New note", kind: "primary" });
  newButton.addEventListener("click", () => void newNote());

  const search = h("input", {
    type: "search",
    autocomplete: "off",
    spellcheck: "false",
    placeholder: "For example router",
    "aria-label": "Search notes",
  });
  search.addEventListener("input", () => scheduleSearch());
  const list = h("ul", { class: "note-list", "aria-label": "Notes" });
  const empty = h("div", { class: "note-empty" });

  const titleId = uid("f");
  const textId = uid("f");
  const sizeId = uid("note-size");
  const title = h("input", {
    id: titleId,
    type: "text",
    autocomplete: "off",
    spellcheck: "false",
  });
  const text = h("textarea", {
    id: textId,
    class: "note-text",
    spellcheck: "false",
    autocapitalize: "off",
    "aria-describedby": sizeId,
  });
  for (const input of [title, text]) input.addEventListener("input", edited);
  const status = h("p", { class: "note-status", role: "status", "aria-label": "Note status" });
  const size = h("p", { class: "note-size", id: sizeId });
  const exportButton = button({ label: "Export", name: "Export as plain text" });
  exportButton.addEventListener("click", () => void exportNote());
  const deleteButton = button({ icon: "trash", label: "Delete", name: "Delete note" });
  deleteButton.addEventListener("click", () => void deleteNote());
  const editor = h(
    "div",
    { class: "note-editor", hidden: true },
    h(
      "div",
      { class: "field" },
      h("label", { for: titleId, class: "field-label" }, "Title"),
      title,
    ),
    h(
      "div",
      { class: "field note-text-field" },
      h("label", { for: textId, class: "field-label" }, "Text"),
      text,
    ),
    h(
      "div",
      { class: "note-foot" },
      status,
      size,
      h("div", { class: "note-actions" }, exportButton, deleteButton),
    ),
  );
  // Leaving the editor saves at once; Escape goes back to the open note in the list.
  editor.addEventListener("focusout", (event) => {
    if (!(event.relatedTarget instanceof Node && editor.contains(event.relatedTarget))) {
      void save();
    }
  });
  editor.addEventListener("keydown", (event) => {
    if (event.key !== "Escape") return;
    event.preventDefault();
    const item = open ? itemOf(open.id) : undefined;
    (item ?? search).focus();
  });
  const placeholder = h(
    "p",
    { class: "note-placeholder" },
    "Choose a note to read or edit it, or make a new one.",
  );

  const section = h(
    "section",
    { class: "sheet notes", "aria-labelledby": headingId, hidden: true },
    h(
      "div",
      { class: "sheet-head" },
      h("div", { class: "sheet-title" }, heading, meta),
      h("div", { class: "sheet-actions" }, importButton, newButton),
    ),
    h(
      "div",
      { class: "notes-body" },
      h("div", { class: "notes-pane" }, search, list, empty),
      h("div", { class: "notes-pane notes-editor-pane" }, editor, placeholder),
    ),
  );
  view = {
    section,
    heading,
    meta,
    search,
    list,
    empty,
    editor,
    placeholder,
    title,
    text,
    status,
    size,
    newButton,
  };
  paintList();
  return section;
}

/** @returns {HTMLInputElement | null} the notes search field, while the view exists */
export function notesSearch() {
  return view?.search ?? null;
}

hooks.newNote = () => void newNote();
hooks.importNote = () => void importNote();
hooks.exportNote = () => void exportNote();
hooks.deleteNote = () => void deleteNote();
hooks.flushNotes = async () => {
  await save();
  return unsavedReason();
};
hooks.clearNotes = () => {
  clearTimeout(saveTimer);
  clearTimeout(searchTimer);
  if (view) {
    view.title.value = "";
    view.text.value = "";
    view.search.value = "";
  }
  view = null;
  open = null;
  dirty = false;
  conflict = false;
  matches = null;
  searchSeq += 1;
  openSeq += 1;
};
