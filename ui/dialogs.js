// Dialog primitives built on <dialog>: focus returns to the opener, Escape closes (except
// where closing would skip something), the page behind is inert.

import * as api from "./api.js";
import { alertLine, codeOf, field, h, iconButton, run, uid } from "./dom.js";
import { copyText, sayError } from "./state.js";

/** @type {Map<HTMLDialogElement, () => void>} each dialog with its way to close for good */
const open = new Map();

export function closeAllDialogs() {
  for (const close of [...open.values()]) close();
}

/**
 * @typedef {{ dialog: HTMLDialogElement, body: HTMLElement, closed: Promise<void>,
 *   close: () => void, requestClose: () => Promise<void>, closeButton: HTMLButtonElement | null,
 *   setBusy: (on: boolean) => void }} Modal
 * `setBusy(true)` makes Escape and the close button do nothing while a request runs; close()
 * and a lock still close it. `requestClose()` is what Escape, the close button and a Cancel
 * button call: with unsaved input it asks first, then calls close().
 */

/**
 * @param {string} title
 * @param {{ dismissible?: boolean, size?: "wide" | "settings" | "palette",
 *   dirty?: () => boolean, discard?: string }} [options] a non-dismissible dialog ignores
 *   Escape and only closes through close(); the palette keeps its title for screen readers
 *   only; while `dirty` returns true, closing asks first, saying that `discard` is not saved
 * @returns {Modal}
 */
export function modal(
  title,
  { dismissible = true, size, dirty, discard = "What you typed" } = {},
) {
  const opener = document.activeElement instanceof HTMLElement ? document.activeElement : null;
  const bare = size === "palette";
  const heading = h("h2", { id: uid("dialog-title"), class: bare ? "sr" : null }, title);
  const closeButton = dismissible && !bare ? iconButton("x", "Close") : null;
  const body = h("div", { class: "dialog-body" });
  const dialog = h(
    "dialog",
    { class: size ? `dialog dialog-${size}` : "dialog", "aria-labelledby": heading.id },
    bare ? heading : h("div", { class: "dialog-head" }, heading, closeButton),
    body,
  );
  let allowClose = dismissible;
  /** Set by close(): that close is final, whatever was typed. */
  let forced = false;
  const asksFirst = () => dirty?.() === true;
  /** @type {() => void} */
  let done = () => {};
  /** @type {Promise<void>} */
  const closed = new Promise((resolve) => {
    done = () => resolve();
  });
  dialog.addEventListener("cancel", (event) => {
    if (!dismissible || !allowClose) event.preventDefault();
    else if (asksFirst()) {
      event.preventDefault();
      void requestClose();
    }
  });
  dialog.addEventListener("close", () => {
    if (!allowClose || (!forced && asksFirst())) {
      // Some engines let a second Escape through; a required step stays open.
      dialog.showModal();
      return;
    }
    open.delete(dialog);
    dialog.remove();
    if (opener?.isConnected) opener.focus();
    done();
  });
  const close = () => {
    allowClose = true;
    forced = true;
    dialog.close();
  };
  const requestClose = async () => {
    if (!allowClose) return;
    if (asksFirst() && !(await confirmDiscard(discard))) return;
    close();
  };
  /** @param {boolean} on */
  const setBusy = (on) => {
    allowClose = dismissible && !on;
    if (closeButton) closeButton.disabled = on;
  };
  closeButton?.addEventListener("click", () => void requestClose());
  document.body.append(dialog);
  open.set(dialog, close);
  dialog.showModal();
  return { dialog, body, closed, close, requestClose, closeButton, setBusy };
}

/**
 * Asks before typed input is thrown away. Keeping it is the default choice.
 * @param {string} what what was typed, as the start of a sentence, such as "The new value"
 * @returns {Promise<boolean>} true to discard
 */
export function confirmDiscard(what) {
  return confirmDialog({
    title: "Discard what you typed?",
    message: `${what} is not saved.`,
    confirmLabel: "Discard",
    cancelLabel: "Keep editing",
    danger: true,
  });
}

/**
 * @param {{ title: string, message: string, confirmLabel: string, cancelLabel?: string,
 *   danger?: boolean }} spec
 * @returns {Promise<boolean>}
 */
export async function confirmDialog(spec) {
  const m = modal(spec.title);
  let confirmed = false;
  const cancel = h("button", { type: "button", class: "btn" }, spec.cancelLabel ?? "Cancel");
  const confirm = h(
    "button",
    { type: "button", class: `btn ${spec.danger ? "btn-danger" : "btn-primary"}` },
    spec.confirmLabel,
  );
  cancel.addEventListener("click", () => m.close());
  confirm.addEventListener("click", () => {
    confirmed = true;
    m.close();
  });
  m.body.append(h("p", {}, spec.message), h("div", { class: "dialog-actions" }, cancel, confirm));
  // The safe choice has focus, so a stray Enter never confirms a deletion.
  cancel.focus();
  await m.closed;
  return confirmed;
}

/**
 * @typedef {{ title: string, intro?: string | Node, fields: import("./dom.js").FieldSpec[],
 *   submitLabel: string, busyLabel: string, danger?: boolean,
 *   work: (values: string[]) => Promise<void> }} AskSpec
 */

/**
 * A form in a dialog. `work` throws to show its message in the dialog, and what was typed
 * stays so it can be corrected; the dialog closes when it returns, and then the password
 * inputs are cleared.
 * @param {AskSpec} spec
 * @returns {Promise<boolean>} true when `work` finished
 */
export async function askDialog(spec) {
  const m = modal(spec.title);
  const fields = spec.fields.map((fieldSpec) => field(fieldSpec));
  const error = alertLine();
  const cancel = h("button", { type: "button", class: "btn" }, "Cancel");
  const submit = h(
    "button",
    { type: "submit", class: `btn ${spec.danger ? "btn-danger" : "btn-primary"}` },
    spec.submitLabel,
  );
  cancel.addEventListener("click", () => m.close());
  const form = h(
    "form",
    { novalidate: true },
    spec.intro ? h("div", { class: "dialog-intro" }, spec.intro) : null,
    ...fields.map((f) => f.el),
    error,
    h("div", { class: "dialog-actions" }, cancel, submit),
  );
  let finished = false;
  form.addEventListener("submit", (event) => {
    event.preventDefault();
    const values = fields.map((f) => f.input.value);
    error.textContent = "";
    m.setBusy(true);
    cancel.disabled = true;
    void run(
      submit,
      spec.busyLabel,
      async () => {
        try {
          await spec.work(values);
          finished = true;
          for (const f of fields) {
            if (f.input.type === "password") f.clear();
          }
          m.close();
        } finally {
          m.setBusy(false);
          cancel.disabled = false;
        }
      },
      (message) => {
        error.textContent = message;
        // An empty field is the one to fill; otherwise the first, to retype from the top.
        (fields.find((f) => !f.input.value) ?? fields[0])?.input.focus();
      },
    );
  });
  m.body.append(form);
  (fields[0]?.input ?? cancel).focus();
  await m.closed;
  return finished;
}

/**
 * Shows a recovery key once and makes the person type it back before going on.
 * Escape and Cancel do not exist here on purpose.
 * @param {import("./api.js").Issued} issued
 * @param {string} [notice] a line shown first, saying why there is a new key
 * @returns {Promise<boolean>} whether the key was typed back (false if the dialog was closed by a lock)
 */
export async function showRecoveryKey(issued, notice = "") {
  let confirmed = false;
  let secret = issued.recoveryKey;
  const m = modal("Save your recovery key", { dismissible: false, size: "wide" });
  const groups = secret.replace(/[^A-Za-z0-9]/g, "").match(/.{1,4}/g) ?? [];
  const keyBox = h(
    "div",
    { class: "recovery-key", role: "group", "aria-label": "Recovery key" },
    ...groups.map((group) => h("span", { class: "recovery-group" }, group)),
  );
  const copy = h("button", { type: "button", class: "btn" }, "Copy recovery key");
  const copied = h("p", { class: "field-hint", role: "status" });
  copy.addEventListener("click", () => {
    void copyText(secret, "the recovery key", copied);
  });
  const typed = field({ label: "Type the key back to confirm you saved it", autocomplete: "off" });
  const error = alertLine();
  const done = h("button", { type: "submit", class: "btn btn-primary" }, "I have saved it");
  const form = h(
    "form",
    { novalidate: true },
    ...(notice ? [h("p", { class: "upgrade-notice" }, notice)] : []),
    h(
      "p",
      {},
      "This key opens your vault if you forget the master password. It is shown once and Salted does not keep a copy you can read.",
    ),
    keyBox,
    h("div", { class: "key-actions" }, copy),
    copied,
    h(
      "p",
      { class: "field-hint" },
      "Keep it somewhere other than this computer, such as on paper. Anyone who has this key and your vault file can open the vault.",
    ),
    typed.el,
    error,
    h("div", { class: "dialog-actions" }, done),
  );
  form.addEventListener("submit", (event) => {
    event.preventDefault();
    if (codeOf(typed.input.value) !== codeOf(secret)) {
      error.textContent = "That does not match the key shown above. Check each group of four.";
      return;
    }
    typed.clear();
    confirmed = true;
    m.close();
  });
  m.body.append(form);
  typed.input.focus();
  await m.closed;
  secret = "";
  keyBox.replaceChildren();
  typed.clear();
  // Every issued key counts as unconfirmed until it was typed back; this clears the flag.
  if (confirmed) {
    try {
      if (!(await api.confirmRecovery(issued.recoveryToken))) {
        sayError("This recovery key was replaced by a newer one. Make a new key in Settings.");
      }
    } catch (err) {
      sayError(api.messageOf(err));
    }
  }
  return confirmed;
}
