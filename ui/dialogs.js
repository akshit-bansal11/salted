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

/** @returns {boolean} */
export function anyDialogOpen() {
  return open.size > 0;
}

/**
 * @typedef {{ dialog: HTMLDialogElement, body: HTMLElement, closed: Promise<void>,
 *   close: () => void, closeButton: HTMLButtonElement | null,
 *   setBusy: (on: boolean) => void }} Modal
 * `setBusy(true)` makes Escape and the close button do nothing while a request runs; close()
 * and a lock still close it.
 */

/**
 * @param {string} title
 * @param {{ dismissible?: boolean, size?: "wide" | "settings" | "palette" }} [options] a
 *   non-dismissible dialog ignores Escape and only closes through close(); the palette
 *   keeps its title for screen readers only
 * @returns {Modal}
 */
export function modal(title, { dismissible = true, size } = {}) {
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
  /** @type {() => void} */
  let done = () => {};
  /** @type {Promise<void>} */
  const closed = new Promise((resolve) => {
    done = () => resolve();
  });
  dialog.addEventListener("cancel", (event) => {
    if (!dismissible || !allowClose) event.preventDefault();
  });
  dialog.addEventListener("close", () => {
    if (!allowClose) {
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
    dialog.close();
  };
  /** @param {boolean} on */
  const setBusy = (on) => {
    allowClose = dismissible && !on;
    if (closeButton) closeButton.disabled = on;
  };
  closeButton?.addEventListener("click", close);
  document.body.append(dialog);
  open.set(dialog, close);
  dialog.showModal();
  return { dialog, body, closed, close, closeButton, setBusy };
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
 * A form in a dialog. Password inputs are cleared as soon as they are submitted. `work`
 * throws to show its message in the dialog; the dialog closes when it returns.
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
    for (const f of fields) {
      if (f.input.type === "password") f.clear();
    }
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
          m.close();
        } finally {
          m.setBusy(false);
          cancel.disabled = false;
        }
      },
      (message) => {
        error.textContent = message;
        // Passwords were cleared on submit, so the first empty field is the one to retype.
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
    "p",
    { class: "recovery-key", "aria-label": "Recovery key" },
    ...groups.map((group) => h("span", { class: "recovery-group" }, group)),
  );
  const copy = h("button", { type: "button", class: "btn" }, "Copy recovery key");
  copy.addEventListener("click", () => {
    void copyText(secret, "the recovery key");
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
