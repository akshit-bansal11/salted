// The "Add a key" dialog.

import * as api from "./api.js";
import { confirmDialog, modal } from "./dialogs.js";
import { alertLine, button, h, run, uid } from "./dom.js";
import { isNotesShown } from "./nav.js";
import { focusRow } from "./rows.js";
import { revealToggle, secretField } from "./secret.js";
import { hooks, projectRows, sameName, say, state } from "./state.js";
import { openGenerator } from "./tools.js";
import { commitPending } from "./undo.js";

/** The key name field of the open add dialog, if one is open. */
let addingKey = /** @type {HTMLInputElement | null} */ (null);

/**
 * @typedef {{ m: import("./dialogs.js").Modal, keyInput: HTMLInputElement,
 *   valueInput: import("./secret.js").Secret, error: HTMLElement, submit: HTMLButtonElement,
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
  await run(
    submit,
    "Adding…",
    async () => {
      const session = state.session;
      // A key of this name waiting to be deleted is hidden; replacing it must not be undone by it.
      const gone = state.hidden;
      if (gone?.kind === "key" && sameName(gone.id, key) && sameName(gone.project, project)) {
        await commitPending();
      }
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
      if (session !== state.session) return;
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
      // From Notes the key table is hidden, so there is nothing to focus.
      if (!isNotesShown()) focusRow(key);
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

export function openAddDialog() {
  if (addingKey) {
    addingKey.focus();
    return;
  }
  const m = modal("Add a key", {
    dirty: () => keyInput.value.trim() !== "" || valueInput.value !== "",
    discard: "The new key",
  });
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
    icon: "refresh",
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
  cancel.addEventListener("click", () => void m.requestClose());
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
