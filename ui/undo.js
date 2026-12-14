// A delete the person can take back for a few seconds. The key or note leaves the screen at
// once (state.hidden); the delete command goes to the Rust side only when the time is up,
// another delete starts, the vault locks or the window hides. Nothing secret is kept for it:
// the item is only hidden, and Undo only shows it again.

import * as api from "./api.js";
import { byId, hooks, say, sayError, state } from "./state.js";

/** How long a delete can be undone. */
export const UNDO_MS = 10_000;

/**
 * @typedef {{ name: string, timer: number, session: number, commit: () => Promise<void>,
 *   restore: () => void, done: Promise<void> | null }} Pending
 */

/** @type {Pending | null} */
let pending = null;

/** Repaints every list from the current snapshot, with the hidden item left out or back in. */
function repaint() {
  if (state.snapshot) hooks.applySnapshot(state.snapshot);
}

function hideLine() {
  byId("undo").hidden = true;
  byId("undo-text").textContent = "";
}

/** @param {Pending} p */
async function finish(p) {
  clearTimeout(p.timer);
  hideLine();
  try {
    // A lock in between wiped the page and locked the vault: there is nothing to delete now.
    if (p.session === state.session) await p.commit();
  } catch (err) {
    sayError(api.messageOf(err));
  } finally {
    if (pending === p) {
      pending = null;
      state.hidden = null;
    }
    // Shows the item again when the delete failed; changes nothing when it worked.
    repaint();
  }
}

/**
 * Sends the waiting delete now. Called before anything that could lose or contradict it.
 * @returns {Promise<void>}
 */
export function commitPending() {
  const p = pending;
  if (!p) return Promise.resolve();
  p.done ??= finish(p);
  return p.done;
}

/** Takes the waiting delete back. */
export function undoPending() {
  const p = pending;
  if (!p || p.done) return;
  clearTimeout(p.timer);
  pending = null;
  state.hidden = null;
  hideLine();
  repaint();
  p.restore();
  say(`Restored ${p.name}.`);
}

/**
 * Hides an item and sends its delete in UNDO_MS, unless it is undone first. A delete already
 * waiting is sent first.
 * @param {{ kind: "key" | "note", id: string, project?: string, name: string,
 *   commit: () => Promise<void>, restore: () => void }} spec `commit` calls the delete command
 *   and applies the snapshot it returns; `restore` puts focus back after an undo
 */
export async function deferDelete({ kind, id, project = "", name, commit, restore }) {
  await commitPending();
  pending = {
    name,
    session: state.session,
    commit,
    restore,
    done: null,
    timer: window.setTimeout(() => void commitPending(), UNDO_MS),
  };
  state.hidden = { kind, id, project };
  byId("undo-text").textContent = `Deleted ${name} · `;
  byId("undo").hidden = false;
  repaint();
}

byId("undo-btn").addEventListener("click", undoPending);
