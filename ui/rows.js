// The table of keys: the rows, the edit row, focus handling and everything a row can do.

import * as api from "./api.js";
import { confirmDialog, confirmDiscard } from "./dialogs.js";
import { alertLine, button, flip, h, icon, iconButton, run, topsOf, uid } from "./dom.js";
import { isNotesShown } from "./nav.js";
import { revealToggle, secretField } from "./secret.js";
import {
  copyText,
  dateOf,
  findRow,
  formatDate,
  hideRevealed,
  hooks,
  keysWord,
  MASK,
  projectRows,
  sameName,
  say,
  sayError,
  sentenceDate,
  showValue,
  startClipboard,
  state,
  visibleRows,
} from "./state.js";
import { commitPending, deferDelete, UNDO_NOTE } from "./undo.js";
import { activeKey, setActiveKey, view } from "./view.js";

// ---- Rows ---------------------------------------------------------------------------------

/**
 * @param {api.Row} row
 * @returns {boolean}
 */
function isRevealed(row) {
  const shown = state.revealed;
  return shown !== null && sameName(shown.project, row.project) && sameName(shown.key, row.key);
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
  // The menu grows out of the button's edge (UX-32).
  menu.style.transformOrigin = below ? "top right" : "bottom right";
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
  const more = iconButton("more", `More actions for ${row.key}`);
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

/** Ends the edit row on screen, asking first if it holds unsaved input; null when none is open. */
let cancelEdit = /** @type {(() => Promise<boolean>) | null} */ (null);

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
        void doCancel();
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
      initial = current;
      peek.remove();
      input.focus();
    });
  } else {
    input.value = current;
  }
  /** What the field held when editing began: leaving with anything else asks first. */
  let initial = input.value;
  const error = alertLine("field-error");
  const save = h("button", { type: "button", class: "btn btn-primary" }, "Save");
  const cancel = h("button", { type: "button", class: "btn" }, "Cancel");
  const tr = h("tr", { class: "editing", tabindex: "-1" });
  tr.dataset.key = row.key;

  const finish = () => {
    input.value = "";
    state.editing = null;
    cancelEdit = null;
    if (view) view.editRow = null;
  };
  /** @returns {Promise<boolean>} false when the person chose to keep editing */
  const doCancel = async () => {
    if (cancel.disabled) return false;
    if (input.value !== initial && !(await confirmDiscard(`The new value for ${row.key}`))) {
      input.focus();
      return false;
    }
    finish();
    paintRows();
    focusRow(row.key);
    return true;
  };
  cancelEdit = doCancel;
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
        cancel.disabled = true;
        try {
          const snapshot = await api.save(row.project, row.key, next);
          if (session !== state.session) return;
          finish();
          hooks.applySnapshot(snapshot);
          say(`Saved ${row.key}.`);
          focusRow(row.key);
        } finally {
          cancel.disabled = false;
        }
      },
      (message) => {
        error.textContent = message;
      },
    );
  };
  save.addEventListener("click", doSave);
  cancel.addEventListener("click", () => void doCancel());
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
export function focusRow(key) {
  const tr = view ? [...view.tbody.rows].find((r) => r.dataset.key === key) : undefined;
  tr?.focus();
}

/** Gives the active row the only tab stops, for it and its buttons. */
function syncTabStops() {
  if (!view) return;
  const rows = [...view.tbody.rows];
  if (!rows.some((tr) => tr.dataset.key === activeKey)) {
    setActiveKey(rows[0]?.dataset.key ?? "");
  }
  for (const tr of rows) {
    if (tr === view.editRow) continue;
    const isActive = tr.dataset.key === activeKey;
    tr.tabIndex = isActive ? 0 : -1;
    for (const control of tr.querySelectorAll("button")) control.tabIndex = isActive ? 0 : -1;
  }
}

/** The project whose rows were painted last. */
let paintedProject = "";

/** @param {HTMLElement} tr */
const keyOfRow = (tr) => tr.dataset.key ?? "";

export function paintMeta() {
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

export function paintRows() {
  if (!view) return;
  const saved = captureFocus();
  // Rows glide to their new places, except when another project's rows take over.
  const before = paintedProject === state.project ? topsOf(view.tbody.rows, keyOfRow) : new Map();
  paintedProject = state.project;
  const all = projectRows();
  const rows = visibleRows();
  const editing = state.editing;
  const nodes = rows.map((row) => {
    if (
      editing &&
      view?.editRow &&
      sameName(row.key, editing.key) &&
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
      add.addEventListener("click", () => hooks.focusAdd());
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
  flip(before, view.tbody.rows, keyOfRow);
  restoreFocus(saved);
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
    if (session !== state.session || isNotesShown() || !sameName(state.project, row.project)) {
      return;
    }
    // Another row's edit is asked about first: leaving it may throw away what was typed.
    const other = state.editing?.key;
    if (state.editing && cancelEdit && !(await cancelEdit())) return;
    if (session !== state.session) return;
    hideRevealed();
    if (other) say(`Edit of ${other} cancelled.`);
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
  const session = state.session;
  const ok = await confirmDialog({
    title: `Delete ${row.key}?`,
    message: `This deletes ${row.key} from the project ${row.project}. ${UNDO_NOTE}`,
    confirmLabel: `Delete ${row.key}`,
    danger: true,
  });
  if (!ok) {
    focusRow(row.key);
    return;
  }
  // A delete still waiting is sent first, so the rows below are the ones that will be left.
  await commitPending();
  if (session !== state.session) return;
  const rows = visibleRows();
  const index = rows.findIndex((candidate) => candidate.key === row.key);
  const neighbour = rows[index + 1] ?? rows[index - 1];
  if (state.editing?.key === row.key && sameName(state.editing.project, row.project)) {
    state.editing = null;
    if (view) view.editRow = null;
  }
  // The row leaves at once and the delete is sent after UNDO_MS, so Undo has something to undo.
  await deferDelete({
    kind: "key",
    id: row.key,
    project: row.project,
    name: row.key,
    commit: async () => {
      const session = state.session;
      const snapshot = await api.deleteKey(row.project, row.key);
      if (session === state.session) hooks.applySnapshot(snapshot);
    },
    // Only where the row is: after a switch of project or view the same name may be another key.
    restore: () => {
      if (sameName(state.project, row.project) && !isNotesShown()) focusRow(row.key);
    },
  });
  if (neighbour) focusRow(neighbour.key);
  else view?.addButton.focus();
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
    // On a menu's own button Escape closes the open menu and stays put.
    const open = tr?.querySelector("[popover]:popover-open");
    if (open instanceof HTMLElement) {
      open.hidePopover();
      return;
    }
    hideRevealed();
    view.search.focus();
    return;
  }
  if (!tr || !row) return;
  if (!mod && !event.altKey && !event.shiftKey) {
    // On a button whose menu is open, Down goes into the menu, not to the next row.
    const first = tr.querySelector("[popover]:popover-open button");
    if (event.key === "ArrowDown" && first instanceof HTMLElement) {
      event.preventDefault();
      first.focus();
      return;
    }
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

/**
 * Wires the table body's keyboard, focus and click handling.
 * @param {HTMLTableSectionElement} tbody
 */
export function bindTable(tbody) {
  tbody.addEventListener("keydown", onTableKey);
  tbody.addEventListener("focusin", (event) => {
    const tr = event.target instanceof Element ? event.target.closest("tr") : null;
    if (tr?.dataset.key && tr.dataset.key !== activeKey && tr !== view?.editRow) {
      setActiveKey(tr.dataset.key);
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
}
