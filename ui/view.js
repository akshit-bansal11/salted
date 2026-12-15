// The vault screen's live elements. renderVault() makes them; the modules that paint the
// table, the sidebar and the header read them from here.

/**
 * @typedef {{ root: HTMLElement, nav: HTMLElement, menuButton: HTMLButtonElement,
 *   heading: HTMLElement, meta: HTMLElement, deleteProject: HTMLButtonElement,
 *   addButton: HTMLButtonElement, search: HTMLInputElement,
 *   tbody: HTMLTableSectionElement, empty: HTMLElement,
 *   editRow: HTMLTableRowElement | null, sheet: HTMLElement, notes: HTMLElement,
 *   searchLabel: HTMLElement, notesEntry: HTMLButtonElement }} View
 */

/** @type {View | null} */
export let view = null;
/** The row that has the single tab stop (roving tabindex). */
export let activeKey = "";

/** @param {View} next */
export function setView(next) {
  view = next;
  activeKey = "";
}

/** @param {string} key */
export function setActiveKey(key) {
  activeKey = key;
}
