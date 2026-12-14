// The vault screen: builds the frame (sidebar, top bar, sheet) and wires the hooks the rest of
// the page calls. The table, the add dialog and the sidebar live in rows.js, add.js and nav.js.

import { openAddDialog } from "./add.js";
import { commands } from "./commands.js";
import { brand, button, h, icon, iconButton, uid } from "./dom.js";
import {
  deleteProjectFlow,
  isNotesShown,
  newProjectFlow,
  paintAll,
  resetNav,
  setNav,
  setNotesShown,
  switchTo,
} from "./nav.js";
import { notesSearch, paintNotes, renderNotes } from "./notes.js";
import { bindTable, paintRows } from "./rows.js";
import {
  byId,
  DEFAULT_PROJECT,
  hideRevealed,
  hooks,
  IDLE_LOCK_MS,
  projectNames,
  sameName,
  say,
  shortcut,
  state,
} from "./state.js";
import { keyChips, openGenerator, openPalette, openSettings } from "./tools.js";
import { setView, view } from "./view.js";

/** @type {number | undefined} */
let idleTimer;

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
  deleteProject.classList.add("btn-apart");
  deleteProject.addEventListener("click", () => void deleteProjectFlow());
  const generate = button({ icon: "refresh", label: "Generate" });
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
  bindTable(tbody);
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
    "aside",
    { class: "sidebar", id: uid("sidebar"), "aria-label": "Sidebar" },
    brand(),
    h("div", { class: "group-head" }, h("span", {}, "Projects"), newProject),
    nav,
    h("div", { class: "project-list notes-entry" }, notesEntry),
    h(
      "div",
      { class: "side-foot" },
      sideRow("refresh", "Password generator", shortcut("Mod", "G"), () => hooks.openGenerator()),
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
      h("div", { class: "sheet-actions" }, generate, addButton, deleteProject),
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
    h("main", { id: "main", class: "vault-main", tabindex: "-1" }, sheet, notes),
  );
  byId("app").replaceChildren(root);

  setView({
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
  });
  resetNav();
  paintAll();
  heading.focus();
}

// The project sheet of a narrow window cannot stay open when the window grows wide.
window.matchMedia("(max-width: 759px)").addEventListener("change", (event) => {
  if (!event.matches) setNav(false);
});

// ---- Hooks the rest of the page calls -----------------------------------------------------

hooks.paintReveal = () => paintRows();
hooks.focusAdd = () => openAddDialog();
hooks.focusSearch = () => (isNotesShown() ? notesSearch() : view?.search)?.focus();
hooks.openNotes = (focus) => {
  if (!view) return;
  if (!isNotesShown()) setNotesShown(true);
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
