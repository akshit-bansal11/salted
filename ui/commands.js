// The one list of commands. The keyboard handler, the command palette and the shortcut
// dialog are all built from it, so what a dialog advertises is what is bound (UI-22).
// Entries without run are rows of the key table; vault.js handles those keys.

import { hooks, singleKeyShortcuts, state } from "./state.js";
import { openPalette, openSettings, openShortcuts } from "./tools.js";
import { canUndo, undoPending } from "./undo.js";

/** @typedef {import("./tools.js").Command} Command */

const mod = (/** @type {KeyboardEvent} */ e) => e.ctrlKey || e.metaKey;

/**
 * Modifier plus a letter, with Shift exactly as given and no Alt.
 * @param {KeyboardEvent} e
 * @param {string} key
 * @param {boolean} [shift]
 */
const chord = (e, key, shift = false) =>
  mod(e) && !e.altKey && e.shiftKey === shift && e.key.toLowerCase() === key;

/**
 * True while typing could be happening: single-character keys must not fire then. They can
 * also be switched off in Settings (SC 2.1.4).
 */
const inField = (/** @type {KeyboardEvent} */ e) => {
  const t = e.target;
  return (
    t instanceof HTMLElement &&
    (t.isContentEditable || ["INPUT", "SELECT", "TEXTAREA"].includes(t.tagName))
  );
};

const bare = (/** @type {KeyboardEvent} */ e) => !mod(e) && !e.altKey;

/** @type {Command[]} */
export const commands = [
  {
    id: "add",
    label: "Add a key",
    keys: ["Mod", "N"],
    group: "Vault",
    palette: true,
    match: (e) => chord(e, "n"),
    run: () => hooks.focusAdd(),
  },
  {
    id: "project-new",
    label: "New project",
    keys: ["Mod", "Shift", "N"],
    group: "Projects",
    palette: true,
    match: (e) => chord(e, "n", true),
    run: () => hooks.newProject(),
  },
  {
    id: "search",
    label: "Search keys",
    keys: ["Mod", "F"],
    group: "Vault",
    palette: true,
    match: (e) => chord(e, "f"),
    run: () => hooks.focusSearch(),
  },
  {
    id: "search-slash",
    label: "Search keys",
    keys: ["/"],
    group: "Vault",
    palette: false,
    single: true,
    match: (e) => singleKeyShortcuts() && e.key === "/" && bare(e) && !inField(e),
    run: () => hooks.focusSearch(),
  },
  {
    id: "generator",
    label: "Open the password generator",
    keys: ["Mod", "G"],
    group: "Vault",
    palette: true,
    match: (e) => chord(e, "g"),
    run: () => hooks.openGenerator(),
  },
  {
    id: "settings",
    label: "Open settings",
    keys: ["Mod", ","],
    group: "Vault",
    palette: true,
    match: (e) => chord(e, ","),
    run: () => openSettings(),
  },
  {
    id: "lock",
    label: "Lock the vault",
    keys: ["Mod", "L"],
    group: "Vault",
    palette: true,
    match: (e) => chord(e, "l"),
    run: () => void hooks.lock(),
  },
  {
    id: "undo-delete",
    label: "Undo delete",
    keys: ["Mod", "Z"],
    group: "Vault",
    palette: true,
    // In a text field Ctrl+Z stays the field's own undo.
    match: (e) => chord(e, "z") && canUndo() && !inField(e),
    run: () => undoPending(),
  },
  // Notes have no shortcuts of their own: the palette and the Notes view's buttons reach them.
  {
    id: "notes",
    label: "Go to notes",
    keys: [],
    group: "Notes",
    palette: true,
    run: () => hooks.openNotes(true),
  },
  {
    id: "note-new",
    label: "New note",
    keys: [],
    group: "Notes",
    palette: true,
    run: () => hooks.newNote(),
  },
  {
    id: "note-import",
    label: "Import a text file as a note",
    keys: [],
    group: "Notes",
    palette: true,
    run: () => hooks.importNote(),
  },
  {
    id: "note-export",
    label: "Export the open note as plain text",
    keys: [],
    group: "Notes",
    palette: true,
    run: () => hooks.exportNote(),
  },
  {
    id: "note-delete",
    label: "Delete the open note",
    keys: [],
    group: "Notes",
    palette: true,
    run: () => hooks.deleteNote(),
  },
  {
    id: "palette",
    label: "Command palette",
    keys: ["Mod", "K"],
    group: "Vault",
    palette: false,
    match: (e) => chord(e, "k"),
    run: () => void openPalette(commands),
  },
  {
    id: "shortcuts",
    label: "Show keyboard shortcuts",
    keys: ["F1"],
    group: "Vault",
    palette: true,
    match: (e) => e.key === "F1",
    run: () => openShortcuts(commands),
  },
  {
    id: "shortcuts-question",
    label: "Show keyboard shortcuts",
    keys: ["?"],
    group: "Vault",
    palette: false,
    single: true,
    match: (e) => singleKeyShortcuts() && e.key === "?" && bare(e) && !inField(e),
    run: () => openShortcuts(commands),
  },
  {
    id: "project-number",
    label: "Go to project 1 to 9",
    keys: ["Mod", "1–9"],
    group: "Projects",
    palette: false,
    match: (e) => mod(e) && !e.altKey && !e.shiftKey && /^[1-9]$/.test(e.key),
    run: (e) => hooks.switchProject(Number(e?.key ?? "1") - 1),
  },
  {
    id: "project-next",
    label: "Next project",
    keys: ["Mod", "PgDn"],
    group: "Projects",
    palette: true,
    match: (e) => mod(e) && !e.altKey && !e.shiftKey && e.key === "PageDown",
    run: () => hooks.stepProject(1),
  },
  {
    id: "project-previous",
    label: "Previous project",
    keys: ["Mod", "PgUp"],
    group: "Projects",
    palette: true,
    match: (e) => mod(e) && !e.altKey && !e.shiftKey && e.key === "PageUp",
    run: () => hooks.stepProject(-1),
  },
  {
    id: "row-move",
    label: "Move between keys",
    keys: ["↑", "↓"],
    group: "Keys in the table",
    palette: false,
  },
  {
    id: "row-ends",
    label: "First or last key",
    keys: ["Home", "End"],
    group: "Keys in the table",
    palette: false,
  },
  {
    id: "row-show",
    label: "Show or hide the value",
    keys: ["Enter"],
    group: "Keys in the table",
    palette: false,
  },
  {
    id: "row-copy",
    label: "Copy the value",
    keys: ["Mod", "C"],
    group: "Keys in the table",
    palette: false,
  },
  {
    id: "row-copy-name",
    label: "Copy the key name",
    keys: ["Mod", "Shift", "C"],
    group: "Keys in the table",
    palette: false,
  },
  {
    id: "row-edit",
    label: "Edit the value",
    keys: ["F2"],
    group: "Keys in the table",
    palette: false,
  },
  {
    id: "row-delete",
    label: "Delete the key",
    keys: ["Delete"],
    group: "Keys in the table",
    palette: false,
  },
  {
    id: "row-escape",
    label: "Hide the value, then go to search",
    keys: ["Esc"],
    group: "Keys in the table",
    palette: false,
  },
];

/**
 * Runs the command a key press matches. Only on the vault screen; with a dialog open only the
 * lock shortcut runs, so a secret on screen can always be quick-locked.
 * @param {KeyboardEvent} event
 * @returns {boolean} whether a command ran
 */
export function dispatch(event) {
  if (state.screen !== "vault") return false;
  const dialogOpen = document.querySelector("dialog[open]") !== null;
  for (const command of commands) {
    if (dialogOpen && command.id !== "lock") continue;
    if (command.match?.(event) && command.run) {
      event.preventDefault();
      command.run(event);
      return true;
    }
  }
  return false;
}
