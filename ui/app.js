// Entry point: routes between screens, listens for events from the Rust side, and owns the
// page-wide keyboard, clipboard and activity handling.

import * as api from "./api.js";
import { dispatch } from "./commands.js";
import { closeAllDialogs, confirmDialog, showRecoveryKey } from "./dialogs.js";
import { renderProblem, renderSetup, renderUnlock } from "./gates.js";
import {
  byId,
  clearError,
  copyText,
  hooks,
  idleLockText,
  say,
  sayError,
  setHint,
  shortcut,
  state,
  wipeSecrets,
} from "./state.js";
import { replaceUnconfirmedRecoveryKey } from "./tools.js";
import { commitPending, dropPending, sayDropped } from "./undo.js";
import { renderVault } from "./vault.js";

/** @type {Record<string, string>} */
const LOCK_NOTICES = {
  manual: "Locked.",
  idle: `Locked after ${idleLockText()} without activity.`,
  stale:
    "Another copy of Salted changed the vault, so this window locked. Unlock it to see the latest.",
  missing:
    "The vault file is gone. If you moved it, put it back and unlock. Otherwise create a new vault.",
};

/**
 * Leads the recovery-key dialog when unlock moved an older vault to the current format.
 * @param {string} migratedFrom the Saltcellar-era vault file still on disk, or ""
 */
function upgradeNotice(migratedFrom) {
  const notice =
    "Salted moved your vault to stronger encryption (AES-256-GCM). Your old recovery key no longer works. Here is your new one. Backups you exported before this still open with your old recovery key; delete them once you have a new backup.";
  return migratedFrom
    ? `${notice} Your old Saltcellar folder at ${migratedFrom.replace(/[\\/][^\\/]*$/, "")} still opens with the old recovery key; delete it once you have checked your keys.`
    : notice;
}

let migrationNoticed = false;

hooks.route = async () => {
  setHint("");
  try {
    const status = await api.status();
    state.status = status;
    if (status.problem) {
      renderProblem(status.problem);
      return;
    }
    if (!status.exists) {
      renderSetup();
      return;
    }
    // A reload of the page leaves the Rust side unlocked with nothing to show for it.
    if (status.unlocked && !state.snapshot) await api.lock();
    // Said once per run: the copy from the old folder happened when the app started.
    if (status.migratedFrom && !migrationNoticed) {
      migrationNoticed = true;
      state.lockNotice = `Moved your vault from the Saltcellar folder. The old copy is still at ${status.migratedFrom}; delete it when you're ready.`;
    }
    renderUnlock();
  } catch (err) {
    renderProblem(api.messageOf(err));
  }
};

hooks.enter = async (opened) => {
  state.lockNotice = "";
  state.project = "";
  state.filter = "";
  state.extraProjects.clear();
  state.snapshot = opened.snapshot;
  // Opening the vault resets the Rust side's idle clock.
  state.activeAt = Date.now();
  lastTouch = state.activeAt;
  try {
    state.status = await api.status();
  } catch (err) {
    sayError(api.messageOf(err));
  }
  renderVault();
  setHint(`Press ${shortcut("Mod", "K")} for commands, F1 for shortcuts`);
  sayDropped();
  if (opened.keptBackup) {
    say(`An older backup was kept as ${opened.keptBackup} in Salted's folder.`);
  }
  if (state.status?.backupPending) {
    sayError(
      "Salted could not overwrite vault.salted.bak, which still opens with your old recovery key. It will try again at your next change.",
    );
  }
  const issued =
    opened.recoveryKey && opened.recoveryToken
      ? { recoveryKey: opened.recoveryKey, recoveryToken: opened.recoveryToken }
      : null;
  if (issued && opened.upgraded) {
    const notice = upgradeNotice(state.status?.migratedFrom ?? "");
    await showRecoveryKey(issued, notice);
  } else if (issued) {
    await showRecoveryKey(issued);
  } else if (state.status?.recoveryUnconfirmed) {
    await replaceUnconfirmedRecoveryKey();
  }
};

/** @param {string} reason idle, stale, missing or manual */
async function lockedBecause(reason) {
  // A manual lock sent its delete already. After a lock from the Rust side the delete cannot
  // be sent: it is dropped, and the next unlock says so.
  dropPending();
  closeAllDialogs();
  wipeSecrets();
  state.lockNotice = LOCK_NOTICES[reason] ?? "The vault is locked.";
  await hooks.route();
  // The setup screen has no notice line; say it in the status bar instead.
  if (state.lockNotice) {
    say(state.lockNotice);
    state.lockNotice = "";
  }
}

hooks.lock = async () => {
  // A note typed less than a second ago is saved first. If its edits still cannot be saved
  // (a bad title, too large, deleted elsewhere), a manual lock asks before dropping them.
  // Idle, sleep and screen locks come from the Rust side and cannot ask.
  const reason = await hooks.flushNotes();
  if (reason) {
    const lose = await confirmDialog({
      title: "Lock and lose changes?",
      message: `This note has changes that are not saved: ${reason}. Lock anyway and lose them?`,
      confirmLabel: "Lock and lose changes",
      cancelLabel: "Keep editing",
      danger: true,
    });
    if (!lose) return;
  }
  // A delete still waiting must reach the vault before it locks.
  await commitPending();
  try {
    await api.lock();
  } catch (err) {
    sayError(api.messageOf(err));
    return;
  }
  await lockedBecause("manual");
};

// ---- Events from the Rust side ------------------------------------------------------------

/**
 * @template T
 * @param {string} event
 * @param {(payload: T) => void} handler
 */
function listen(event, handler) {
  api.on(event, handler).catch((err) => sayError(api.messageOf(err)));
}

listen(
  "vault-changed",
  /** @param {api.Snapshot} snapshot */ (snapshot) => {
    if (state.screen === "vault") hooks.applySnapshot(snapshot);
  },
);
listen(
  "vault-locked",
  /** @param {string} reason */ (reason) => {
    if (state.screen === "vault") void lockedBecause(reason);
  },
);
listen(
  "vault-error",
  /** @param {string} message */ (message) => {
    sayError(message);
  },
);

// ---- Keyboard, clipboard, activity --------------------------------------------------------

const ACTIVITY_EVERY_MS = 10_000;
let lastTouch = 0;

/** Tells the Rust side the person is here, at most once every 10 s. */
function activity() {
  if (state.screen !== "vault") return;
  const now = Date.now();
  if (now - lastTouch < ACTIVITY_EVERY_MS) return;
  lastTouch = now;
  void touch(now);
}

/** @param {number} now */
async function touch(now) {
  try {
    await api.touch();
    state.activeAt = now;
  } catch {
    // Nothing to show: the next activity tries again.
  }
}

document.addEventListener("keydown", (event) => {
  activity();
  dispatch(event);
});
// A window that is hidden or closing sends the delete it was waiting to send.
window.addEventListener("pagehide", () => void commitPending());
document.addEventListener("visibilitychange", () => {
  if (document.hidden) void commitPending();
});
byId("err-dismiss").addEventListener("click", () => {
  clearError();
  byId("main").focus();
});
document.addEventListener("pointerdown", activity, { passive: true });
document.addEventListener("wheel", activity, { passive: true });

/**
 * A field whose text may be copied or cut: not a password input, which never gives its text out.
 * @param {Element | null} el
 * @returns {el is HTMLInputElement | HTMLTextAreaElement}
 */
function isCopyableField(el) {
  return (
    (el instanceof HTMLInputElement && el.type !== "password") || el instanceof HTMLTextAreaElement
  );
}

/** @returns {string} the text the person has selected, in a field or on the page */
function selectedText() {
  const active = document.activeElement;
  if (isCopyableField(active)) {
    const { selectionStart: start, selectionEnd: end } = active;
    if (start !== null && end !== null && start !== end) return active.value.slice(start, end);
    return "";
  }
  return window.getSelection()?.toString() ?? "";
}

// Copy and cut go through the Rust side, which clears the clipboard after 30 s. The page
// never writes the clipboard itself.
document.addEventListener("copy", (event) => {
  if (state.screen !== "vault") return;
  event.preventDefault();
  const text = selectedText();
  if (text) void copyText(text, "the selection");
});
document.addEventListener("cut", (event) => {
  if (state.screen !== "vault") return;
  event.preventDefault();
  const text = selectedText();
  if (!text) return;
  void copyText(text, "the selection");
  const active = document.activeElement;
  if (isCopyableField(active)) {
    active.setRangeText("");
    // setRangeText fires no input event; listeners such as a note's autosave need one.
    active.dispatchEvent(new Event("input", { bubbles: true }));
  }
});

void hooks.route();
