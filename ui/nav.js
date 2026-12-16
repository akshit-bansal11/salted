// The project sidebar, the header, switching between projects and the Notes view, and the
// narrow-window project sheet.

import * as api from "./api.js";
import { askDialog } from "./dialogs.js";
import { h, icon } from "./dom.js";
import { notesWord } from "./notes.js";
import { paintRows } from "./rows.js";
import {
  DEFAULT_PROJECT,
  hideRevealed,
  hooks,
  keysWord,
  projectNames,
  projectRows,
  sameName,
  say,
  state,
  visibleNotes,
} from "./state.js";
import { commitPending } from "./undo.js";
import { activeKey, setActiveKey, view } from "./view.js";

/** The Notes view is shown in place of the key table. */
let notesShown = false;

/**
 * Where each project was left: its scroll position, search and active row (UX-37). Key names
 * only, and forgotten when the vault screen is rebuilt.
 * @type {Map<string, { scrollTop: number, filter: string, activeKey: string }>}
 */
const left = new Map();

/** Remembers the current project's table, while the table is showing. */
function leaveTable() {
  if (!view || notesShown) return;
  left.set(state.project.toLowerCase(), {
    scrollTop: view.root.querySelector(".table-wrap")?.scrollTop ?? 0,
    filter: state.filter,
    activeKey,
  });
}

/** @type {HTMLDialogElement | null} the project sheet, while it is open */
let navSheet = null;

/** @returns {boolean} whether the Notes view is showing */
export const isNotesShown = () => notesShown;

/** The vault screen was rebuilt: the key table is showing again. */
export function resetNav() {
  notesShown = false;
  navSheet = null;
  left.clear();
}

function paintProjects() {
  if (!view) return;
  const counts = new Map(
    (state.snapshot?.projects ?? []).map((p) => [p.name.toLowerCase(), p.count]),
  );
  const items = projectNames().map((name) => {
    const gone = state.hidden?.kind === "key" && sameName(state.hidden.project, name) ? 1 : 0;
    const count = (counts.get(name.toLowerCase()) ?? 0) - gone;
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
  const notes = visibleNotes().length;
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
export function setNotesShown(on) {
  if (!view) return;
  // Notes may be left for another project, so the table is remembered on the way in.
  if (on) leaveTable();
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

export function paintAll() {
  paintProjects();
  paintHeader();
  paintRows();
}

// ---- Switching and project actions --------------------------------------------------------

/**
 * Opens or closes the project sheet that replaces the sidebar in a narrow window. It is a modal
 * <dialog> holding the sidebar's own contents, so nothing behind it can be reached, Escape
 * closes it and focus returns to the menu button.
 * @param {boolean} open
 */
export function setNav(open) {
  if (!view) return;
  if (!open) {
    navSheet?.close();
    return;
  }
  const sidebar = view.root.querySelector(".sidebar");
  if (navSheet || !sidebar) return;
  const dialog = h("dialog", { class: "sidebar nav-sheet", "aria-label": "Projects and tools" });
  dialog.append(...sidebar.childNodes);
  dialog.addEventListener("click", (event) => {
    // A click on the backdrop lands on the dialog itself, outside its box.
    const box = dialog.getBoundingClientRect();
    const outside =
      event.clientX < box.left ||
      event.clientX > box.right ||
      event.clientY < box.top ||
      event.clientY > box.bottom;
    if (outside) dialog.close();
  });
  dialog.addEventListener("close", () => {
    sidebar.append(...dialog.childNodes);
    dialog.remove();
    navSheet = null;
    view?.menuButton.setAttribute("aria-expanded", "false");
    view?.menuButton.focus();
  });
  view.root.append(dialog);
  navSheet = dialog;
  dialog.showModal();
  view.menuButton.setAttribute("aria-expanded", "true");
  view.nav.querySelector("button")?.focus();
}

/** @param {string} name */
export function switchTo(name) {
  if (!view) return;
  const wrap = view.root.querySelector(".table-wrap");
  leaveTable();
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
  const back = left.get(state.project.toLowerCase());
  state.filter = back?.filter ?? "";
  view.search.value = state.filter;
  setActiveKey(back?.activeKey ?? "");
  paintAll();
  if (wrap) wrap.scrollTop = back?.scrollTop ?? 0;
}

// Same rule as Rust char::is_alphanumeric in crates/salted-core/src/names.rs: Unicode Alphabetic
// (which covers vowel signs such as Devanagari matras) or Numeric, plus a few ASCII marks.
const PROJECT_NAME = /^[\p{Alphabetic}\p{N}_\-./ @+:]+$/u;

export async function newProjectFlow() {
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

export async function deleteProjectFlow() {
  await commitPending();
  const name = state.project;
  const count = projectRows().length;
  if (count === 0) {
    state.extraProjects.delete(name);
    switchTo(projectNames()[0] ?? DEFAULT_PROJECT);
    paintAll();
    view?.heading.focus();
    return;
  }
  const session = state.session;
  const ok = await askDialog({
    title: `Delete project ${name}?`,
    intro: `This deletes the project ${name} and its ${keysWord(count)}. It cannot be undone. Type the project name, ${name}, to confirm.`,
    fields: [{ label: "Project name" }],
    submitLabel: `Delete project and ${keysWord(count)}`,
    busyLabel: "Deleting…",
    danger: true,
    work: async ([typed = ""]) => {
      if (!sameName(typed.trim(), name)) {
        throw new Error(`That is not the project name. Type ${name} to delete it.`);
      }
      const snapshot = await api.deleteProject(name);
      if (session === state.session) hooks.applySnapshot(snapshot);
    },
  });
  if (!ok || session !== state.session) return;
  say(`Deleted project ${name} and its ${keysWord(count)}.`);
  view?.heading.focus();
}
