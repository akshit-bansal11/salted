// The vault screen: the project sidebar, the top bar, and the sheet with the table of keys
// and everything a row can do.

import * as api from "./api.js";
import { commands } from "./commands.js";
import { askDialog, confirmDialog, modal } from "./dialogs.js";
import { alertLine, brand, button, h, icon, iconButton, run, uid } from "./dom.js";
import { notesSearch, notesWord, paintNotes, renderNotes } from "./notes.js";
import {
  byId,
  copyText,
  DEFAULT_PROJECT,
  dateOf,
  formatDate,
  hideRevealed,
  hooks,
  IDLE_LOCK_MS,
  MASK,
  projectNames,
  REVEAL_MS,
  sameName,
  say,
  sayError,
  shortcut,
  showValue,
  startClipboard,
  state,
} from "./state.js";
import { keyChips, openGenerator, openPalette, openSettings } from "./tools.js";

/**
 * @typedef {{ root: HTMLElement, nav: HTMLElement, menuButton: HTMLButtonElement,
 *   heading: HTMLElement, meta: HTMLElement, deleteProject: HTMLButtonElement,
 *   addButton: HTMLButtonElement, search: HTMLInputElement,
 *   tbody: HTMLTableSectionElement, empty: HTMLElement,
 *   editRow: HTMLTableRowElement | null, sheet: HTMLElement, notes: HTMLElement,
 *   searchLabel: HTMLElement, notesEntry: HTMLButtonElement }} View
 */

/** @type {View | null} */
let view = null;
/** The row that has the single tab stop (roving tabindex). */
let activeKey = "";
/** The Notes view is shown in place of the key table. */
let notesShown = false;
/** The key name field of the open add dialog, if one is open. */
let addingKey = /** @type {HTMLInputElement | null} */ (null);
/** @type {number | undefined} */
let idleTimer;

/** @returns {api.Row[]} every key of the current project */
function projectRows() {
  return (state.snapshot?.rows ?? []).filter((row) => sameName(row.project, state.project));
}

/** @returns {api.Row[]} the current project's keys that match the search */
function visibleRows() {
  const query = state.filter.trim().toLowerCase();
  return projectRows().filter((row) => row.key.toLowerCase().includes(query));
}

/**
 * @param {string} key
 * @returns {api.Row | undefined}
 */
function findRow(key) {
  return projectRows().find((row) => row.key === key);
}

/** @param {number} n */
function keysWord(n) {
  return `${n} ${n === 1 ? "key" : "keys"}`;
}

/**
 * A date for the middle of a sentence: "today", "yesterday" or "3 Dec 2026".
 * @param {number} updated
 */
function sentenceDate(updated) {
  const when = formatDate(updated);
  return /^\d/.test(when) ? when : when.toLowerCase();
}

// ---- Value fields with a show/hide toggle -------------------------------------------------

/**
 * A value field that never puts a secret into a non-password element unless the person chose
 * to show it. Hidden, it is a single-line password input; shown, it is a textarea, so a value
 * with several lines can be typed, pasted and read. Only one of the two is in the page.
 * @typedef {{ box: HTMLElement, pw: HTMLInputElement, ta: HTMLTextAreaElement, shown: boolean,
 *   value: string, focus: () => void, show: () => void, hide: () => boolean,
 *   onShow: () => void }} Secret
 */

/**
 * Enter submits and Shift+Enter adds a line (shown only), through `onSubmit`.
 * @param {Record<string, string>} attrs
 * @param {() => void} onSubmit
 * @param {(event: KeyboardEvent) => void} [onKey] every other key
 * @returns {Secret}
 */
function secretField(attrs, onSubmit, onKey = () => {}) {
  const base = { autocomplete: "off", spellcheck: "false", autocapitalize: "off", ...attrs };
  const pw = h("input", { ...base, type: "password" });
  const ta = h("textarea", { ...base, class: "secret", rows: "1" });
  const box = h("div", { class: "secret-box" }, pw);
  for (const el of [pw, ta]) {
    el.addEventListener("keydown", (event) => {
      if (!(event instanceof KeyboardEvent)) return;
      if (event.key === "Enter" && !event.shiftKey) {
        event.preventDefault();
        onSubmit();
      } else {
        onKey(event);
      }
    });
  }
  // A password input flattens newlines, so pasted or dropped text with several lines goes to
  // the textarea. A drop replaces the selection, which is close enough for a secret field.
  /** @param {Event} event @param {DataTransfer | null | undefined} data */
  const intoTextarea = (event, data) => {
    const text = data?.getData("text") ?? "";
    if (!text.includes("\n")) return;
    event.preventDefault();
    const start = pw.selectionStart ?? pw.value.length;
    const end = pw.selectionEnd ?? start;
    secret.show();
    ta.focus();
    ta.setRangeText(text, start, end, "end");
    say("Shown, because the value has more than one line.");
  };
  pw.addEventListener("paste", (event) => intoTextarea(event, event.clipboardData));
  pw.addEventListener("drop", (event) => intoTextarea(event, event.dataTransfer));
  /** @type {Secret} */
  const secret = {
    box,
    onShow: () => {},
    pw,
    ta,
    shown: false,
    get value() {
      return secret.shown ? ta.value : pw.value;
    },
    set value(next) {
      if (secret.shown) ta.value = next;
      else pw.value = next;
    },
    focus: () => (secret.shown ? ta : pw).focus(),
    show: () => {
      if (secret.shown) return;
      const focused = document.activeElement === pw;
      ta.value = pw.value;
      pw.value = "";
      box.replaceChildren(ta);
      secret.shown = true;
      if (focused) ta.focus();
      secret.onShow();
    },
    // A password input cannot hold a newline, so a value with several lines stays shown.
    hide: () => {
      if (!secret.shown) return true;
      if (ta.value.includes("\n")) return false;
      const focused = document.activeElement === ta;
      pw.value = ta.value;
      ta.value = "";
      box.replaceChildren(pw);
      secret.shown = false;
      if (focused) pw.focus();
      return true;
    },
  };
  return secret;
}

/**
 * @param {Secret} secret
 * @param {string} name what the toggle is for, e.g. "value"
 * @returns {HTMLButtonElement}
 */
function revealToggle(secret, name) {
  const toggle = iconButton("eye", `Show ${name}`);
  /** @type {number | undefined} */
  let timer;
  /** @param {boolean} shown */
  const paint = (shown) => {
    const label = `${shown ? "Hide" : "Show"} ${name}`;
    toggle.setAttribute("aria-pressed", String(shown));
    toggle.setAttribute("aria-label", label);
    toggle.title = label;
    toggle.replaceChildren(icon(shown ? "eye-off" : "eye"));
  };
  const hide = () => {
    clearTimeout(timer);
    if (secret.hide()) paint(false);
    else say("A value with several lines stays visible. Clear it to hide it.");
  };
  paint(secret.shown);
  // Whoever shows the field (this button, a multi-line paste, "Show current value") lands here.
  secret.onShow = () => {
    paint(true);
    clearTimeout(timer);
    timer = window.setTimeout(hide, REVEAL_MS);
  };
  toggle.addEventListener("click", () => {
    if (secret.shown) hide();
    else secret.show();
  });
  return toggle;
}

// ---- Rows ---------------------------------------------------------------------------------

/**
 * @param {api.Row} row
 * @returns {boolean}
 */
function isRevealed(row) {
  const shown = state.revealed;
  return shown !== null && shown.project === row.project && shown.key === row.key;
}

/**
 * Puts a row's menu under its button, or above it when there is no room below.
 * @param {HTMLElement} menu
 * @param {HTMLElement} opener
 */
function placeMenu(menu, opener) {
  const box = opener.getBoundingClientRect();
  const below = box.bottom + 96 < window.innerHeight;
  menu.style.top = below ? `${box.bottom + 4}px` : "auto";
  menu.style.bottom = below ? "auto" : `${window.innerHeight - box.top + 4}px`;
  menu.style.right = `${window.innerWidth - box.right}px`;
}

/**
 * @param {string} iconName
 * @param {string} label
 * @param {string} name
 * @param {string} act
 */
function menuItem(iconName, label, name, act) {
  return h(
    "button",
    {
      type: "button",
      class: act === "delete" ? "menu-item menu-item-danger" : "menu-item",
      "aria-label": name,
      "data-act": act,
    },
    icon(iconName),
    h("span", {}, label),
  );
}

/**
 * @param {api.Row} row
 * @returns {HTMLTableRowElement}
 */
function rowEl(row) {
  const shown = isRevealed(row);
  const tr = h("tr", { tabindex: "-1" });
  tr.dataset.key = row.key;
  const value = shown
    ? h("code", { class: "value" }, state.revealed?.value ?? "")
    : h(
        "span",
        { class: "mask" },
        h("span", { "aria-hidden": "true" }, MASK),
        h("span", { class: "sr" }, "Hidden"),
      );
  const datetime = row.updated > 0 ? dateOf(row.updated).toISOString() : null;
  const toggleName = `${shown ? "Hide" : "Show"} value of ${row.key}`;
  const toggle = iconButton(shown ? "eye-off" : "eye", toggleName, { act: "toggle" });
  const copy = button({
    icon: "copy",
    label: "Copy",
    name: `Copy value of ${row.key}`,
    kind: "ghost",
    act: "copy",
  });
  const menu = h(
    "div",
    { id: uid("row-menu"), popover: "auto", class: "menu" },
    menuItem("pencil", "Edit", `Edit ${row.key}`, "edit"),
    menuItem("trash", "Delete", `Delete ${row.key}`, "delete"),
  );
  const more = iconButton("more", `More actions for ${row.key}`, { title: "Edit or delete" });
  more.setAttribute("popovertarget", menu.id);
  more.addEventListener("click", () => placeMenu(menu, more));
  tr.append(
    h(
      "th",
      { scope: "row", class: "cell-key" },
      row.key,
      h("span", { class: "when-inline" }, `Updated ${sentenceDate(row.updated)}`),
    ),
    h("td", { class: "cell-value" }, h("div", { class: "value-wrap" }, value, toggle)),
    h("td", { class: "cell-when" }, h("time", { datetime }, formatDate(row.updated))),
    h("td", { class: "cell-actions" }, h("div", { class: "row-actions" }, copy, more, menu)),
  );
  return tr;
}

/**
 * The row while it is being edited. Its input keeps what was typed when the vault changes
 * elsewhere, because the same element is put back in place.
 * @param {api.Row} row
 * @param {string} current
 * @returns {HTMLTableRowElement}
 */
function editRowEl(row, current) {
  const input = secretField(
    { "aria-label": `New value for ${row.key}` },
    () => doSave(),
    (event) => {
      if (event.key === "Escape") {
        event.preventDefault();
        event.stopPropagation();
        doCancel();
      }
    },
  );
  // A value with several lines cannot sit in a password input, so it is not put anywhere
  // readable until the person asks: the field starts empty and a button brings it in.
  const peek = current.includes("\n")
    ? h("button", { type: "button", class: "btn" }, "Show current value")
    : null;
  if (peek) {
    input.show();
    input.ta.placeholder = "Replace value";
    peek.addEventListener("click", () => {
      input.show(); // first, or the newlines would be lost in the password input
      input.value = current;
      peek.remove();
      input.focus();
    });
  } else {
    input.value = current;
  }
  const error = alertLine("field-error");
  const save = h("button", { type: "button", class: "btn btn-primary" }, "Save");
  const cancel = h("button", { type: "button", class: "btn" }, "Cancel");
  const tr = h("tr", { class: "editing", tabindex: "-1" });
  tr.dataset.key = row.key;

  const finish = () => {
    input.value = "";
    state.editing = null;
    if (view) view.editRow = null;
  };
  const doCancel = () => {
    finish();
    paintRows();
    focusRow(row.key);
  };
  const doSave = () => {
    const next = input.value;
    if (!next) {
      error.textContent = `Enter a value for ${row.key}, or cancel and delete the key.`;
      input.focus();
      return;
    }
    void run(
      save,
      "Saving…",
      async () => {
        const session = state.session;
        const snapshot = await api.save(row.project, row.key, next);
        if (session !== state.session) return;
        finish();
        hooks.applySnapshot(snapshot);
        say(`Saved ${row.key}.`);
        focusRow(row.key);
      },
      (message) => {
        error.textContent = message;
      },
    );
  };
  save.addEventListener("click", doSave);
  cancel.addEventListener("click", doCancel);
  tr.append(
    h("th", { scope: "row", class: "cell-key" }, row.key),
    h(
      "td",
      { class: "cell-value" },
      h(
        "div",
        { class: "input-row" },
        input.box,
        revealToggle(input, "the value being edited"),
        peek,
      ),
      error,
    ),
    h("td", { class: "cell-when" }, h("time", {}, formatDate(row.updated))),
    h("td", { class: "cell-actions" }, h("div", { class: "row-actions" }, save, cancel)),
  );
  return tr;
}

/**
 * @typedef {{ node: HTMLElement | null, start: number | null, end: number | null,
 *   key: string, act: string }} Saved
 */

/** @returns {Saved | null} where focus is inside the table, so it can be put back */
function captureFocus() {
  const active = document.activeElement;
  if (!view || !(active instanceof HTMLElement) || !view.tbody.contains(active)) return null;
  const inEdit = view.editRow?.contains(active) ?? false;
  return {
    node: inEdit ? active : null,
    start: active instanceof HTMLInputElement ? active.selectionStart : null,
    end: active instanceof HTMLInputElement ? active.selectionEnd : null,
    key: active.closest("tr")?.dataset.key ?? "",
    act: active.dataset.act ?? "",
  };
}

/** @param {Saved | null} saved */
function restoreFocus(saved) {
  if (!saved || !view) return;
  if (saved.node) {
    saved.node.focus();
    if (saved.node instanceof HTMLInputElement && saved.start !== null && saved.end !== null) {
      saved.node.setSelectionRange(saved.start, saved.end);
    }
    return;
  }
  const tr = [...view.tbody.rows].find((candidate) => candidate.dataset.key === saved.key);
  const target = saved.act ? tr?.querySelector(`[data-act="${saved.act}"]`) : tr;
  if (target instanceof HTMLElement) target.focus();
  else if (tr) tr.focus();
}

/** @param {string} key */
function focusRow(key) {
  const tr = view ? [...view.tbody.rows].find((r) => r.dataset.key === key) : undefined;
  tr?.focus();
}

/** Gives the active row the only tab stops, for it and its buttons. */
function syncTabStops() {
  if (!view) return;
  const rows = [...view.tbody.rows];
  if (!rows.some((tr) => tr.dataset.key === activeKey)) activeKey = rows[0]?.dataset.key ?? "";
  for (const tr of rows) {
    if (tr === view.editRow) continue;
    const isActive = tr.dataset.key === activeKey;
    tr.tabIndex = isActive ? 0 : -1;
    for (const control of tr.querySelectorAll("button")) control.tabIndex = isActive ? 0 : -1;
  }
}

function paintMeta() {
  if (!view) return;
  const all = projectRows();
  const query = state.filter.trim();
  if (query) {
    const n = visibleRows().length;
    const verb = n === 1 ? "matches" : "match";
    view.meta.textContent = `${n} of ${keysWord(all.length)} ${verb} “${query}”`;
    return;
  }
  const latest = Math.max(0, ...all.map((row) => row.updated));
  view.meta.textContent =
    latest > 0
      ? `${keysWord(all.length)} · last changed ${sentenceDate(latest)}`
      : keysWord(all.length);
}

function paintRows() {
  if (!view) return;
  const saved = captureFocus();
  const all = projectRows();
  const rows = visibleRows();
  const editing = state.editing;
  const nodes = rows.map((row) => {
    if (
      editing &&
      view?.editRow &&
      row.key === editing.key &&
      sameName(row.project, editing.project)
    ) {
      return view.editRow;
    }
    return rowEl(row);
  });
  view.tbody.replaceChildren(...nodes);
  view.empty.replaceChildren();
  if (rows.length === 0) {
    if (all.length === 0) {
      const add = h("button", { type: "button", class: "btn btn-primary" }, "Add a key");
      add.addEventListener("click", () => openAddDialog());
      view.empty.append(
        h("h2", {}, `No keys in ${state.project} yet`),
        h(
          "p",
          {},
          "Values are encrypted on this computer and stay hidden until you ask to see one.",
        ),
        add,
      );
    } else {
      const clear = h("button", { type: "button", class: "btn" }, "Clear search");
      clear.addEventListener("click", () => {
        state.filter = "";
        if (view) view.search.value = "";
        paintRows();
        view?.search.focus();
      });
      view.empty.append(
        h("h2", {}, "No key matches"),
        h("p", {}, `No key name in ${state.project} contains “${state.filter.trim()}”.`),
        clear,
      );
    }
  }
  view.empty.hidden = rows.length > 0;
  paintMeta();
  syncTabStops();
  restoreFocus(saved);
}

function paintProjects() {
  if (!view) return;
  const counts = new Map(
    (state.snapshot?.projects ?? []).map((p) => [p.name.toLowerCase(), p.count]),
  );
  const items = projectNames().map((name) => {
    const count = counts.get(name.toLowerCase()) ?? 0;
    const current = !notesShown && sameName(name, state.project);
    const item = h(
      "button",
      { type: "button", class: "project", "aria-current": current ? "true" : null },
      h("span", { class: "project-name" }, name),
      h("span", { class: "project-count", "aria-hidden": "true" }, String(count)),
      h("span", { class: "sr" }, ` ${keysWord(count)}`),
    );
    item.addEventListener("click", () => {
      switchTo(name);
      setNav(false);
    });
    return h("li", {}, item);
  });
  view.nav.replaceChildren(h("ul", { class: "project-list" }, ...items));
  const notes = state.snapshot?.notes.length ?? 0;
  view.notesEntry.setAttribute("aria-current", String(notesShown));
  view.notesEntry.replaceChildren(
    icon("note"),
    h("span", { class: "project-name" }, "Notes"),
    h("span", { class: "project-count", "aria-hidden": "true" }, String(notes)),
    h("span", { class: "sr" }, ` ${notesWord(notes)}`),
  );
}

function paintHeader() {
  if (!view) return;
  view.heading.textContent = state.project;
  view.deleteProject.hidden = sameName(state.project, DEFAULT_PROJECT);
  document.title = `${notesShown ? "Notes" : state.project} – Salted`;
}

/**
 * Shows the Notes view or the key table in the sheet's place.
 * @param {boolean} on
 */
function setNotesShown(on) {
  if (!view) return;
  notesShown = on;
  view.sheet.hidden = on;
  view.notes.hidden = !on;
  // The top bar's search is for key names; the Notes view has its own.
  view.searchLabel.hidden = on;
  if (!on) void hooks.flushNotes();
  if (on) {
    hideRevealed();
    if (state.editing) {
      say(`Edit of ${state.editing.key} cancelled.`);
      state.editing = null;
      view.editRow = null;
      paintRows();
    }
  }
  paintProjects();
  paintHeader();
}

function paintAll() {
  paintProjects();
  paintHeader();
  paintRows();
}

// ---- Switching and project actions --------------------------------------------------------

/**
 * Opens or closes the project sheet that replaces the sidebar in a narrow window.
 * @param {boolean} open
 */
function setNav(open) {
  if (!view || view.root.classList.contains("nav-open") === open) return;
  view.root.classList.toggle("nav-open", open);
  view.menuButton.setAttribute("aria-expanded", String(open));
  if (open) view.nav.querySelector("button")?.focus();
  else view.menuButton.focus();
}

/** @param {string} name */
function switchTo(name) {
  if (!view) return;
  if (notesShown) {
    setNotesShown(false);
    if (sameName(name, state.project)) return;
  } else if (sameName(name, state.project)) return;
  hideRevealed();
  if (state.editing) {
    say(`Edit of ${state.editing.key} cancelled.`);
    state.editing = null;
    view.editRow = null;
  }
  state.project = projectNames().find((candidate) => sameName(candidate, name)) ?? name;
  state.filter = "";
  view.search.value = "";
  activeKey = "";
  paintAll();
}

// Same rule as Rust char::is_alphanumeric in crates/salted-core/src/names.rs: Unicode Alphabetic
// (which covers vowel signs such as Devanagari matras) or Numeric, plus a few ASCII marks.
const PROJECT_NAME = /^[\p{Alphabetic}\p{N}_\-./ @+:]+$/u;

async function newProjectFlow() {
  const ok = await askDialog({
    title: "New project",
    intro: "A project groups keys, such as one per app. It is saved when you add its first key.",
    fields: [
      {
        label: "Project name",
        hint: "Letters, digits, spaces and _ - . / @ + :",
      },
    ],
    submitLabel: "Create project",
    busyLabel: "Creating…",
    work: async ([raw = ""]) => {
      const name = raw.trim();
      if (!name) throw new Error("Enter a project name.");
      if ([...name].length > 128) throw new Error("A project name is at most 128 characters.");
      if (!PROJECT_NAME.test(name)) {
        throw new Error("A project name uses letters, digits, spaces and _ - . / @ + : only.");
      }
      if (projectNames().some((existing) => sameName(existing, name))) {
        throw new Error(
          `A project named ${name} already exists. Names ignore upper and lower case.`,
        );
      }
      state.extraProjects.add(name);
      switchTo(name);
      paintAll();
      say(`Project ${name} is ready. It is saved when you add its first key.`);
    },
  });
  if (ok) view?.addButton.focus();
}

async function deleteProjectFlow() {
  const name = state.project;
  const count = projectRows().length;
  if (count === 0) {
    state.extraProjects.delete(name);
    switchTo(projectNames()[0] ?? DEFAULT_PROJECT);
    paintAll();
    view?.heading.focus();
    return;
  }
  const ok = await confirmDialog({
    title: `Delete project ${name}?`,
    message: `This deletes the project ${name} and its ${keysWord(count)}. It cannot be undone.`,
    confirmLabel: `Delete project and ${keysWord(count)}`,
    danger: true,
  });
  if (!ok) return;
  const session = state.session;
  try {
    const snapshot = await api.deleteProject(name);
    if (session !== state.session) return;
    hooks.applySnapshot(snapshot);
    say(`Deleted project ${name} and its ${keysWord(count)}.`);
    view?.heading.focus();
  } catch (err) {
    sayError(api.messageOf(err));
  }
}

// ---- Row actions --------------------------------------------------------------------------

/** @param {api.Row} row */
async function copyRow(row) {
  try {
    const seconds = await api.copy(row.project, row.key);
    startClipboard(seconds);
    say(`Copied the value of ${row.key}. The clipboard clears in ${seconds} s.`);
  } catch (err) {
    sayError(api.messageOf(err));
  }
}

/** @param {api.Row} row */
async function startEdit(row) {
  if (!view) return;
  if (state.editing && state.editing.key === row.key) {
    /** @type {HTMLElement | null | undefined} */ (
      view.editRow?.querySelector("input, textarea")
    )?.focus();
    return;
  }
  const session = state.session;
  try {
    const current = await api.reveal(row.project, row.key);
    if (session !== state.session) return;
    hideRevealed();
    if (state.editing) say(`Edit of ${state.editing.key} cancelled.`);
    state.editing = { project: row.project, key: row.key };
    view.editRow = editRowEl(row, current);
    paintRows();
    /** @type {HTMLElement | null} */ (view.editRow.querySelector("input, textarea"))?.focus();
  } catch (err) {
    if (session === state.session) sayError(api.messageOf(err));
  }
}

/** @param {api.Row} row */
async function deleteRow(row) {
  const ok = await confirmDialog({
    title: `Delete ${row.key}?`,
    message: `This deletes ${row.key} from the project ${row.project}. It cannot be undone.`,
    confirmLabel: `Delete ${row.key}`,
    danger: true,
  });
  if (!ok) {
    focusRow(row.key);
    return;
  }
  const rows = visibleRows();
  const index = rows.findIndex((candidate) => candidate.key === row.key);
  const neighbour = rows[index + 1] ?? rows[index - 1];
  const session = state.session;
  try {
    const snapshot = await api.deleteKey(row.project, row.key);
    if (session !== state.session) return;
    hooks.applySnapshot(snapshot);
    say(`Deleted ${row.key}.`);
    if (neighbour) focusRow(neighbour.key);
    else view?.addButton.focus();
  } catch (err) {
    sayError(api.messageOf(err));
  }
}

/**
 * @param {string} name
 * @param {api.Row} row
 */
function act(name, row) {
  if (name === "toggle") {
    if (isRevealed(row)) hideRevealed();
    else void showValue(row.project, row.key, row.updated);
  } else if (name === "copy") void copyRow(row);
  else if (name === "edit") void startEdit(row);
  else if (name === "delete") void deleteRow(row);
}

/** @returns {boolean} whether the person has text selected on the page */
function hasSelection() {
  const active = document.activeElement;
  if (
    (active instanceof HTMLInputElement || active instanceof HTMLTextAreaElement) &&
    active.selectionStart !== active.selectionEnd
  ) {
    return true;
  }
  return (window.getSelection()?.toString() ?? "") !== "";
}

/** @param {KeyboardEvent} event */
function onTableKey(event) {
  if (!view) return;
  const target = event.target;
  if (!(target instanceof HTMLElement)) return;
  // The edit row handles its own keys.
  if (target instanceof HTMLInputElement || target instanceof HTMLTextAreaElement) return;
  const menu = target.closest("[popover]");
  if (menu instanceof HTMLElement) {
    // Inside a row's menu only Escape means something: close it, back to its button.
    if (event.key === "Escape") {
      event.preventDefault();
      menu.hidePopover();
      const opener = view.tbody.querySelector(`[popovertarget="${menu.id}"]`);
      if (opener instanceof HTMLElement) opener.focus();
    }
    return;
  }
  const tr = target.closest("tr");
  const rows = [...view.tbody.rows];
  const row = tr?.dataset.key ? findRow(tr.dataset.key) : undefined;
  const index = tr ? rows.indexOf(tr) : -1;
  const mod = event.ctrlKey || event.metaKey;

  if (event.key === "Escape") {
    event.preventDefault();
    hideRevealed();
    view.search.focus();
    return;
  }
  if (!tr || !row) return;
  if (!mod && !event.altKey && !event.shiftKey) {
    /** @type {number | null} */
    let to = null;
    if (event.key === "ArrowDown") to = Math.min(rows.length - 1, index + 1);
    else if (event.key === "ArrowUp") to = Math.max(0, index - 1);
    else if (event.key === "Home") to = 0;
    else if (event.key === "End") to = rows.length - 1;
    if (to !== null) {
      event.preventDefault();
      rows[to]?.focus();
      return;
    }
    if (event.key === "Enter" && target === tr) {
      event.preventDefault();
      act("toggle", row);
    } else if (event.key === "F2") {
      event.preventDefault();
      act("edit", row);
    } else if (event.key === "Delete") {
      event.preventDefault();
      act("delete", row);
    }
    return;
  }
  if (mod && !event.altKey && event.key.toLowerCase() === "c" && !hasSelection()) {
    event.preventDefault();
    if (event.shiftKey) void copyText(row.key, `the key name ${row.key}`);
    else void copyRow(row);
  }
}

// ---- Adding -------------------------------------------------------------------------------

/**
 * @typedef {{ m: import("./dialogs.js").Modal, keyInput: HTMLInputElement,
 *   valueInput: Secret, error: HTMLElement, submit: HTMLButtonElement,
 *   cancel: HTMLButtonElement }} AddForm
 */

/** @param {AddForm} form */
async function submitAdd({ m, keyInput, valueInput, error, submit, cancel }) {
  const key = keyInput.value.trim();
  const value = valueInput.value;
  error.textContent = "";
  if (!key) {
    error.textContent = "Enter a key name.";
    keyInput.focus();
    return;
  }
  if (!value) {
    error.textContent = `Enter a value for ${key}.`;
    valueInput.focus();
    return;
  }
  const project = state.project;
  if (projectRows().some((row) => sameName(row.key, key))) {
    const ok = await confirmDialog({
      title: `Replace ${key}?`,
      message: `${key} already exists in ${project}. Replacing it overwrites the saved value, and the old value cannot be restored.`,
      confirmLabel: `Replace ${key}`,
      danger: true,
    });
    if (!ok) {
      valueInput.focus();
      return;
    }
  }
  await run(
    submit,
    "Adding…",
    async () => {
      const session = state.session;
      m.setBusy(true);
      cancel.disabled = true;
      try {
        const snapshot = await api.save(project, key, value);
        if (session !== state.session) return;
        hooks.applySnapshot(snapshot);
        say(snapshot.saved === false ? `Replaced ${key}.` : `Added ${key}.`);
        m.close();
      } finally {
        m.setBusy(false);
        cancel.disabled = false;
      }
      await m.closed;
      focusRow(key);
    },
    (message) => {
      error.textContent = message;
      keyInput.focus();
    },
  );
}

/**
 * @param {string} id
 * @param {string} label
 * @param {...import("./dom.js").Child} control
 */
function addField(id, label, ...control) {
  const labelEl = h("label", { for: id, class: "field-label" }, label);
  return h("div", { class: "field" }, labelEl, ...control);
}

function openAddDialog() {
  if (addingKey) {
    addingKey.focus();
    return;
  }
  const m = modal("Add a key");
  const keyId = uid("f");
  const valueId = uid("f");
  const keyInput = h("input", {
    id: keyId,
    type: "text",
    autocomplete: "off",
    spellcheck: "false",
    autocapitalize: "off",
    placeholder: "STRIPE_SECRET_KEY",
  });
  const valueInput = secretField({ id: valueId }, () => form.requestSubmit());
  const error = alertLine();
  const generate = button({
    icon: "spark",
    label: "Generate",
    name: "Generate a password",
    kind: "quiet",
  });
  generate.addEventListener("click", () => {
    openGenerator((value) => {
      valueInput.value = value;
      valueInput.focus();
      say("Generated password placed in the value field.");
    });
  });
  const cancel = h("button", { type: "button", class: "btn" }, "Cancel");
  cancel.addEventListener("click", () => m.close());
  const submit = h("button", { type: "submit", class: "btn btn-primary" }, "Add key");
  const form = h(
    "form",
    { "aria-label": "Add a key", novalidate: true },
    addField(keyId, "Key name", keyInput),
    addField(
      valueId,
      "Value",
      h(
        "div",
        { class: "input-row" },
        valueInput.box,
        revealToggle(valueInput, "the new value"),
        generate,
      ),
    ),
    error,
    h("div", { class: "dialog-actions" }, cancel, submit),
  );
  form.addEventListener("submit", (event) => {
    event.preventDefault();
    void submitAdd({ m, keyInput, valueInput, error, submit, cancel });
  });
  m.body.append(form);
  addingKey = keyInput;
  keyInput.focus();
  void m.closed.then(() => {
    addingKey = null;
    keyInput.value = "";
    valueInput.value = "";
  });
}

// ---- Screen -------------------------------------------------------------------------------

function ensureProject() {
  const names = projectNames();
  const match = names.find((name) => sameName(name, state.project));
  state.project = match ?? names[0] ?? DEFAULT_PROJECT;
}

/**
 * @param {string} iconName
 * @param {string} label
 * @param {string} keys the shortcut, as text
 * @param {() => void} onClick
 */
function sideRow(iconName, label, keys, onClick) {
  const el = h(
    "button",
    { type: "button", class: "side-row", title: `${label} (${keys})` },
    icon(iconName),
    h("span", {}, label),
  );
  el.addEventListener("click", onClick);
  return el;
}

/**
 * The auto-lock timer. The Rust side locks IDLE_LOCK_MS after the last unlock or touch;
 * the page knows when it last sent either, so it counts down from there.
 * @returns {HTMLElement}
 */
function autoLock() {
  const text = h("p", { class: "autolock-text" });
  const fill = h("span", { class: "track-fill" });
  const paint = () => {
    if (state.screen !== "vault") {
      clearInterval(idleTimer);
      return;
    }
    const left = Math.max(0, state.activeAt + IDLE_LOCK_MS - Date.now());
    const seconds = Math.ceil(left / 1000);
    const minutes = Math.floor(seconds / 60);
    text.textContent = `Locks in ${minutes}:${String(seconds % 60).padStart(2, "0")}`;
    fill.style.width = `${(left / IDLE_LOCK_MS) * 100}%`;
  };
  paint();
  clearInterval(idleTimer);
  idleTimer = window.setInterval(paint, 1000);
  return h(
    "div",
    { class: "autolock" },
    text,
    h("span", { class: "track", "aria-hidden": "true" }, fill),
  );
}

export function renderVault() {
  state.screen = "vault";
  ensureProject();

  const headingId = uid("project-title");
  const heading = h("h1", { tabindex: "-1", id: headingId });
  const meta = h("p", { class: "meta", "aria-live": "polite" });
  const deleteProject = iconButton("trash", "Delete project");
  deleteProject.addEventListener("click", () => void deleteProjectFlow());
  const generate = button({ icon: "spark", label: "Generate" });
  generate.title = `Generate a password (${shortcut("Mod", "G")})`;
  generate.addEventListener("click", () => hooks.openGenerator());
  const addButton = button({ icon: "plus", label: "Add key", kind: "primary" });
  addButton.title = `Add key (${shortcut("Mod", "N")})`;
  addButton.addEventListener("click", () => openAddDialog());
  const nav = h("nav", { class: "projects", "aria-label": "Projects" });
  const notesEntry = h("button", { type: "button", class: "project" });
  notesEntry.addEventListener("click", () => {
    hooks.openNotes(true);
    setNav(false);
  });

  const newProject = iconButton("plus", "New project", {
    title: `New project (${shortcut("Mod", "Shift", "N")})`,
  });
  newProject.classList.add("btn-small");
  newProject.addEventListener("click", () => hooks.newProject());

  const search = h("input", {
    type: "search",
    autocomplete: "off",
    spellcheck: "false",
    placeholder: "Search key names",
  });
  const searchLabel = h(
    "label",
    { class: "search" },
    h("span", { class: "sr" }, "Search key names in this project"),
    icon("search"),
    search,
    h("span", { class: "shortcut-hint", "aria-hidden": "true" }, keyChips(["Mod", "F"])),
  );
  search.addEventListener("input", () => {
    state.filter = search.value;
    paintRows();
  });
  search.addEventListener("keydown", (event) => {
    if (event.key === "ArrowDown") {
      const first = view?.tbody.rows[0];
      if (first) {
        event.preventDefault();
        first.focus();
      }
    }
  });

  const tbody = h("tbody");
  tbody.addEventListener("keydown", onTableKey);
  tbody.addEventListener("focusin", (event) => {
    const tr = event.target instanceof Element ? event.target.closest("tr") : null;
    if (tr?.dataset.key && tr.dataset.key !== activeKey && tr !== view?.editRow) {
      activeKey = tr.dataset.key;
      syncTabStops();
    }
  });
  tbody.addEventListener("click", (event) => {
    const target = event.target instanceof Element ? event.target : null;
    const control = target?.closest("button[data-act]");
    const key = control?.closest("tr")?.dataset.key;
    const row = key ? findRow(key) : undefined;
    if (!(control instanceof HTMLElement) || !row) return;
    const menu = control.closest("[popover]");
    if (menu instanceof HTMLElement) menu.hidePopover();
    act(control.dataset.act ?? "", row);
  });
  const table = h(
    "table",
    { class: "keys" },
    h("caption", { class: "sr" }, "Keys in the current project"),
    h(
      "thead",
      {},
      h(
        "tr",
        {},
        h("th", { scope: "col", class: "col-key" }, "Key"),
        h("th", { scope: "col", class: "col-value" }, "Value"),
        h("th", { scope: "col", class: "col-when" }, "Updated"),
        h("th", { scope: "col", class: "col-actions" }, h("span", { class: "sr" }, "Actions")),
      ),
    ),
    tbody,
  );
  const empty = h("div", { class: "empty" });

  const menuButton = iconButton("menu", "Projects and tools");
  menuButton.classList.add("menu-btn");
  menuButton.setAttribute("aria-expanded", "false");
  const palette = h(
    "button",
    {
      type: "button",
      class: "btn btn-quiet palette-btn",
      title: `Command palette (${shortcut("Mod", "K")})`,
    },
    // Wide: "Commands" and the keys, both in the name (WCAG 2.5.3). Narrow: the icon alone.
    icon("command"),
    h("span", { class: "palette-label" }, "Commands"),
    h("span", { class: "shortcut-hint" }, keyChips(["Mod", "K"])),
  );
  palette.addEventListener("click", () => void openPalette(commands));
  const lock = button({ icon: "lock", label: "Lock" });
  lock.title = `Lock (${shortcut("Mod", "L")})`;
  lock.addEventListener("click", () => void hooks.lock());

  const sidebar = h(
    "div",
    { class: "sidebar", id: uid("sidebar") },
    brand(),
    h("div", { class: "group-head" }, h("span", {}, "Projects"), newProject),
    nav,
    h("div", { class: "project-list notes-entry" }, notesEntry),
    h(
      "div",
      { class: "side-foot" },
      sideRow("spark", "Password generator", shortcut("Mod", "G"), () => hooks.openGenerator()),
      sideRow("gear", "Settings", shortcut("Mod", ","), () => openSettings()),
    ),
  );
  menuButton.setAttribute("aria-controls", sidebar.id);
  menuButton.addEventListener("click", () => setNav(!view?.root.classList.contains("nav-open")));
  sidebar.addEventListener("keydown", (event) => {
    if (event.key === "Escape" && view?.root.classList.contains("nav-open")) {
      event.preventDefault();
      setNav(false);
    }
  });
  const scrim = h("div", { class: "scrim" });
  scrim.addEventListener("click", () => setNav(false));
  const sheet = h(
    "section",
    { class: "sheet", "aria-labelledby": headingId },
    h(
      "div",
      { class: "sheet-head" },
      h("div", { class: "sheet-title" }, heading, meta),
      h("div", { class: "sheet-actions" }, deleteProject, generate, addButton),
    ),
    h("div", { class: "table-wrap" }, table, empty),
  );
  const notes = renderNotes();

  const root = h(
    "div",
    { class: "vault" },
    sidebar,
    scrim,
    h(
      "header",
      { class: "topbar" },
      menuButton,
      searchLabel,
      h("div", { class: "lock-group" }, autoLock(), lock),
      h("div", { class: "topbar-actions" }, palette),
    ),
    sheet,
    notes,
  );
  byId("main").replaceChildren(root);

  view = {
    root,
    nav,
    menuButton,
    heading,
    meta,
    deleteProject,
    addButton,
    search,
    tbody,
    empty,
    editRow: null,
    sheet,
    notes,
    searchLabel,
    notesEntry,
  };
  activeKey = "";
  notesShown = false;
  paintAll();
  heading.focus();
}

// ---- Hooks the rest of the page calls -----------------------------------------------------

hooks.paintReveal = () => paintRows();
hooks.focusAdd = () => openAddDialog();
hooks.focusSearch = () => (notesShown ? notesSearch() : view?.search)?.focus();
hooks.openNotes = (focus) => {
  if (!view) return;
  if (!notesShown) setNotesShown(true);
  if (focus) view.notes.querySelector("h1")?.focus();
};
hooks.newProject = () => void newProjectFlow();
hooks.switchProject = (index) => {
  const name = projectNames()[index];
  if (name) switchTo(name);
};
hooks.stepProject = (step) => {
  const names = projectNames();
  const at = names.findIndex((name) => sameName(name, state.project));
  const next = names[(at + step + names.length) % names.length];
  if (next) switchTo(next);
};
hooks.openGenerator = () => openGenerator(null);
hooks.applySnapshot = (snapshot) => {
  state.snapshot = snapshot;
  for (const project of snapshot.projects) {
    for (const extra of [...state.extraProjects]) {
      if (sameName(extra, project.name)) state.extraProjects.delete(extra);
    }
  }
  ensureProject();
  const shown = state.revealed;
  if (shown) {
    const row = snapshot.rows.find((r) => r.project === shown.project && r.key === shown.key);
    if (!row || row.updated !== shown.updated) hideRevealed();
  }
  const editing = state.editing;
  if (
    editing &&
    !snapshot.rows.some((r) => r.project === editing.project && r.key === editing.key)
  ) {
    say(`${editing.key} was removed elsewhere, so the edit was cancelled.`);
    state.editing = null;
    if (view) view.editRow = null;
  }
  if (state.screen === "vault" && view) {
    paintAll();
    paintNotes();
  }
};
