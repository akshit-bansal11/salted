// Shared page state, the status bar, the clipboard countdown and the one revealed value.

import * as api from "./api.js";

/** How long a revealed value stays on screen. */
export const REVEAL_MS = 30_000;
/** The Rust side locks after this long without activity: IDLE_LOCK in app/src/main.rs. */
export const IDLE_LOCK_MS = 5 * 60_000;
/** @returns {string} the idle limit in words, such as "5 minutes" */
export const idleLockText = () => {
  const minutes = IDLE_LOCK_MS / 60_000;
  return `${minutes} ${minutes === 1 ? "minute" : "minutes"}`;
};
/** The one rule for a new master password, shown under every field that sets one. */
export const PASSWORD_HINT =
  "At least 15 characters. Salted rejects passwords found in known leaks.";
/** @type {import("./dom.js").FieldSpec} The field that asks for the current master password. */
export const MASTER_FIELD = {
  label: "Master password",
  type: "password",
  autocomplete: "current-password",
};

const SINGLE_KEY_STORE = "salted.singleKeyShortcuts";

/** @returns {boolean} */
function readSingleKey() {
  try {
    return localStorage.getItem(SINGLE_KEY_STORE) !== "off";
  } catch {
    return true;
  }
}

let singleKey = readSingleKey();

/**
 * Whether single-key shortcuts (/ and ?) are on. On unless the person turned them off; the
 * choice is not secret, so it lives in localStorage.
 */
export const singleKeyShortcuts = () => singleKey;

/** @param {boolean} on */
export function setSingleKeyShortcuts(on) {
  singleKey = on;
  try {
    localStorage.setItem(SINGLE_KEY_STORE, on ? "on" : "off");
  } catch {
    // Storage is blocked: the choice holds until the window closes.
  }
}

/** Where people get help. Shown in Settings and on the problem screen. */
export const SUPPORT_EMAIL = "support@makeitsalted.com";
export const WEBSITE = "makeitsalted.com";
const IS_MAC = /Mac|iPhone|iPad/.test(navigator.userAgent);
/** @type {Record<string, string>} The glyphs Mac menus use; VoiceOver reads them as key names. */
const MAC_KEYS = { Mod: "⌘", Shift: "⇧", Alt: "⌥", Ctrl: "⌃" };

/**
 * One key's label. "Mod" is Cmd (⌘) on a Mac and Ctrl elsewhere; either works as the key.
 * @param {string} key
 */
export const keyLabel = (key) => (IS_MAC ? (MAC_KEYS[key] ?? key) : key === "Mod" ? "Ctrl" : key);

/**
 * A shortcut as text, the way the system writes it: ⌘⇧N on a Mac, Ctrl+Shift+N elsewhere.
 * @param {...string} keys
 */
export const shortcut = (...keys) => keys.map(keyLabel).join(IS_MAC ? "" : "+");
/** The mask shown for every hidden value. One fixed string: no length is leaked. */
export const MASK = "••••••••";

/**
 * @typedef {{ project: string, key: string, value: string, updated: number }} Revealed
 * @typedef {{ kind: "key" | "note", id: string, project: string }} Hidden
 * @typedef {"boot" | "problem" | "setup" | "unlock" | "vault"} Screen
 */

export const state = {
  /** @type {Screen} */
  screen: "boot",
  /** @type {api.Status | null} */
  status: null,
  /** @type {api.Snapshot | null} */
  snapshot: null,
  project: "",
  /** Projects made in this window that hold no key yet. The vault stores a project by its keys. */
  extraProjects: /** @type {Set<string>} */ (new Set()),
  /** @type {Revealed | null} */
  revealed: null,
  /** @type {{ project: string, key: string } | null} */
  editing: null,
  filter: "",
  /** Why the vault is locked, shown on the unlock screen. */
  lockNotice: "",
  /** When the Rust side last heard of activity (unlock or touch), for the auto-lock timer. */
  activeAt: 0,
  /** Bumped on every lock. A result awaited across a lock belongs to a dead session. */
  session: 0,
  /** A key or note the person deleted that the vault still holds, until its undo time ends. */
  hidden: /** @type {Hidden | null} */ (null),
};

/**
 * Things the screens register so the rest of the page can reach them without import cycles.
 */
export const hooks = {
  /** Repaint the rows after the revealed value changed. */
  paintReveal: () => {},
  /** Apply a snapshot from the Rust side. */
  applySnapshot: (/** @type {api.Snapshot} */ _snapshot) => {},
  /** Work out which screen to show and show it. */
  route: async () => {},
  /** Open the vault screen with this result of unlock, create, recover or restore. */
  enter: async (/** @type {api.Opened} */ _opened) => {},
  focusAdd: () => {},
  focusSearch: () => {},
  newProject: () => {},
  /** @param {number} _step */
  stepProject: (_step) => {},
  /** @param {number} _index */
  switchProject: (_index) => {},
  openGenerator: () => {},
  /** Lock the vault now. */
  lock: async () => {},
  /** Show the Notes view instead of the key table; with `focus`, move focus to its heading. */
  openNotes: (/** @type {boolean} */ _focus) => {},
  newNote: () => {},
  importNote: () => {},
  exportNote: () => {},
  deleteNote: () => {},
  /** Save the open note's pending edits now. Resolves to why some are still unsaved, or "". */
  flushNotes: async () => "",
  /** Drop the open note's text and every notes timer. Called on lock. */
  clearNotes: () => {},
};

/** The vault's own project for keys with no other home. Names match case-insensitively. */
export const DEFAULT_PROJECT = "default";

/**
 * @param {string} a
 * @param {string} b
 * @returns {boolean}
 */
export function sameName(a, b) {
  return a.toLowerCase() === b.toLowerCase();
}

/**
 * The project names in display order: the default project first (even when empty), the
 * others the vault holds, then any new empty ones made in this window.
 * @returns {string[]}
 */
export function projectNames() {
  const names = (state.snapshot?.projects ?? []).map((project) => project.name);
  if (!names.some((name) => sameName(name, DEFAULT_PROJECT))) names.unshift(DEFAULT_PROJECT);
  for (const extra of state.extraProjects) {
    if (!names.some((name) => sameName(name, extra))) names.push(extra);
  }
  return names;
}

/**
 * @param {string} id
 * @returns {HTMLElement}
 */
export function byId(id) {
  const el = document.getElementById(id);
  if (!el) throw new Error(`Missing #${id}`);
  return el;
}

/** @returns {api.Row[]} every key of the current project, except one waiting to be deleted */
export function projectRows() {
  const gone = state.hidden?.kind === "key" ? state.hidden : null;
  return (state.snapshot?.rows ?? []).filter(
    (row) =>
      sameName(row.project, state.project) &&
      !(gone && gone.id === row.key && sameName(gone.project, row.project)),
  );
}

/** @returns {api.Row[]} the current project's keys that match the search */
export function visibleRows() {
  const query = state.filter.trim().toLowerCase();
  return projectRows().filter((row) => row.key.toLowerCase().includes(query));
}

/** @returns {api.NoteInfo[]} every note, except one waiting to be deleted */
export function visibleNotes() {
  const gone = state.hidden?.kind === "note" ? state.hidden.id : "";
  return (state.snapshot?.notes ?? []).filter((note) => note.id !== gone);
}

/**
 * @param {string} key
 * @returns {api.Row | undefined}
 */
export function findRow(key) {
  return projectRows().find((row) => row.key === key);
}

/** @param {number} n */
export function keysWord(n) {
  return `${n} ${n === 1 ? "key" : "keys"}`;
}

/**
 * A date for the middle of a sentence: "today", "yesterday" or "3 Dec 2026".
 * @param {number} updated
 */
export function sentenceDate(updated) {
  const when = formatDate(updated);
  return /^\d/.test(when) ? when : when.toLowerCase();
}

/** @type {number | undefined} */
let messageTimer;

/** @param {string} text */
export function say(text) {
  clearError();
  byId("msg").textContent = text;
  clearTimeout(messageTimer);
  messageTimer = window.setTimeout(() => {
    byId("msg").textContent = "";
  }, 12_000);
}

/** Empties the error line and its Dismiss button. */
export function clearError() {
  byId("err").textContent = "";
  byId("err-dismiss").hidden = true;
}

/**
 * An error stays until the next message or until the person dismisses it: it may be the only
 * sign that something failed, and a timer would remove it unread (WCAG 2.2.1).
 * @param {string} text
 */
export function sayError(text) {
  byId("msg").textContent = "";
  byId("err").textContent = text;
  byId("err-dismiss").hidden = text === "";
  clearTimeout(messageTimer);
}

/** @param {string} text */
export function setHint(text) {
  byId("hint").textContent = text;
}

// ---- Clipboard countdown ------------------------------------------------------------------

/** @type {number | undefined} */
let clipTimer;
let clipEnd = 0;
let clipTotal = 1;

function clipTick() {
  const left = Math.ceil((clipEnd - Date.now()) / 1000);
  const box = byId("clip");
  if (left <= 0) {
    clearInterval(clipTimer);
    box.hidden = true;
    // A background notice must not erase an error nobody has read yet.
    if (!byId("err").textContent) say("Clipboard cleared.");
    return;
  }
  byId("clip-text").textContent = `Clipboard clears in ${left} s`;
  byId("clip-bar").style.width = `${Math.max(0, (left / clipTotal) * 100)}%`;
}

/** @param {number} seconds */
export function startClipboard(seconds) {
  clearInterval(clipTimer);
  clipTotal = Math.max(1, seconds);
  clipEnd = Date.now() + clipTotal * 1000;
  byId("clip").hidden = false;
  clipTick();
  clipTimer = window.setInterval(clipTick, 500);
}

/**
 * Copies through the Rust side, which schedules the clear. Never navigator.clipboard.
 * @param {string} value
 * @param {string} what
 * @param {HTMLElement} [into] a status line inside the open dialog, which a screen reader
 *   hears even though the status bar behind a modal dialog is inert
 */
export async function copyText(value, what, into) {
  try {
    const seconds = await api.copyText(value);
    startClipboard(seconds);
    const message = `Copied ${what}. The clipboard clears in ${seconds} s.`;
    say(message);
    if (into) into.textContent = message;
  } catch (err) {
    const message = api.messageOf(err);
    sayError(message);
    if (into) into.textContent = message;
  }
}

// ---- The revealed value -------------------------------------------------------------------

/** @type {number | undefined} */
let revealTimer;

export function hideRevealed() {
  clearTimeout(revealTimer);
  if (state.revealed) {
    state.revealed = null;
    hooks.paintReveal();
  }
}

/**
 * Shows one value; whatever was shown before is hidden first. Auto-hides after 30 s.
 * @param {string} project
 * @param {string} key
 * @param {number} updated
 */
export async function showValue(project, key, updated) {
  const session = state.session;
  try {
    const value = await api.reveal(project, key);
    if (session !== state.session) return;
    hideRevealed();
    state.revealed = { project, key, value, updated };
    hooks.paintReveal();
    revealTimer = window.setTimeout(hideRevealed, REVEAL_MS);
  } catch (err) {
    if (session === state.session) sayError(api.messageOf(err));
  }
}

/** Forgets everything secret the page holds. Called on lock. */
export function wipeSecrets() {
  state.session += 1;
  hooks.clearNotes();
  clearTimeout(revealTimer);
  state.revealed = null;
  state.editing = null;
  state.hidden = null;
  state.snapshot = null;
  state.extraProjects.clear();
  state.filter = "";
}

// ---- Dates --------------------------------------------------------------------------------

const dateFormat = new Intl.DateTimeFormat("en-GB", {
  day: "numeric",
  month: "short",
  year: "numeric",
});

/**
 * `updated` is a Unix timestamp. Seconds are expected; a value too big to be seconds is
 * treated as milliseconds.
 * @param {number} updated
 * @returns {Date}
 */
export function dateOf(updated) {
  return new Date(updated > 1e11 ? updated : updated * 1000);
}

/**
 * @param {number} updated
 * @returns {string} "Today", "Yesterday", a date such as "3 Dec 2026", or "Unknown"
 */
export function formatDate(updated) {
  if (updated <= 0) return "Unknown";
  const date = dateOf(updated);
  const day = new Date(date);
  day.setHours(0, 0, 0, 0);
  const today = new Date();
  today.setHours(0, 0, 0, 0);
  const days = Math.round((today.getTime() - day.getTime()) / 86_400_000);
  if (days === 0) return "Today";
  if (days === 1) return "Yesterday";
  return dateFormat.format(date);
}
