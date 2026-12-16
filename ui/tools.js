// The dialogs opened from the vault screen: generator, settings, shortcut list and command
// palette.

import * as api from "./api.js";
import { askDialog, modal, showRecoveryKey } from "./dialogs.js";
import { alertLine, button, h, iconButton, run, uid } from "./dom.js";
import {
  copyText,
  hooks,
  keyLabel,
  keysWord,
  MASTER_FIELD,
  PASSWORD_HINT,
  projectNames,
  SUPPORT_EMAIL,
  say,
  sayError,
  setSingleKeyShortcuts,
  singleKeyShortcuts,
  state,
  WEBSITE,
} from "./state.js";
import { canUndo, commitPending } from "./undo.js";

/**
 * @typedef {{ id: string, label: string, keys: string[], group: string, palette: boolean,
 *   single?: boolean, match?: (event: KeyboardEvent) => boolean,
 *   run?: (event?: KeyboardEvent) => void }} Command
 * `single`: one character with no modifier; Settings can switch these off.
 */

/**
 * @param {string[]} keys "Mod" stands for Ctrl or Cmd
 * @returns {HTMLElement}
 */
export function keyChips(keys) {
  return h("span", { class: "chips" }, ...keys.map((key) => h("kbd", {}, keyLabel(key))));
}

/** @param {string} text */
function paragraph(text) {
  return h("p", {}, text);
}

// ---- Generator ----------------------------------------------------------------------------

/**
 * @param {number} bits
 * @returns {string}
 */
function strengthOf(bits) {
  if (bits < 50) return "Weak";
  if (bits < 80) return "Fair";
  if (bits < 112) return "Strong";
  return "Very strong";
}

/**
 * @param {number} n
 * @returns {number}
 */
function clampLength(n) {
  return Math.min(128, Math.max(8, Math.round(n)));
}

/**
 * @param {((value: string) => void) | null} onUse called with the password when the person
 *   chooses "Use as new value"
 */
export function openGenerator(onUse) {
  const m = modal("Password generator");
  let length = 20;
  let sequence = 0;
  const current = { value: "" };

  const rangeId = uid("length");
  const range = h("input", { type: "range", id: rangeId, min: "8", max: "128", value: "20" });
  const shownLength = h(
    "output",
    { for: rangeId, class: "gen-length-value", "aria-live": "off" },
    "20",
  );
  const output = h("output", { class: "gen-value", "aria-live": "off" });
  const strength = h("p", { class: "gen-strength" });
  // Said for a screen reader whenever a new password appears; never the password itself.
  const announce = h("p", { class: "sr", role: "status" });
  const copied = h("p", { class: "field-hint", role: "status" });
  const error = alertLine();

  const setDefs = /** @type {const} */ ([
    ["upper", "Uppercase (A to Z)"],
    ["lower", "Lowercase (a to z)"],
    ["digits", "Digits (0 to 9)"],
    ["symbols", "Symbols"],
  ]);
  /** @type {Record<string, HTMLInputElement>} */
  const boxes = {};
  const charset = h("fieldset", { class: "gen-sets" }, h("legend", {}, "Characters"));
  for (const [id, label] of setDefs) {
    const box = h("input", { type: "checkbox", checked: true });
    boxes[id] = box;
    charset.append(h("label", { class: "check" }, box, h("span", {}, label)));
  }

  /** @returns {api.Charsets} */
  const sets = () => ({
    upper: boxes.upper?.checked ?? true,
    lower: boxes.lower?.checked ?? true,
    digits: boxes.digits?.checked ?? true,
    symbols: boxes.symbols?.checked ?? true,
  });

  async function refresh() {
    sequence += 1;
    const mine = sequence;
    try {
      const generated = await api.generate(length, sets());
      if (mine !== sequence || !m.dialog.isConnected) return;
      current.value = generated.value;
      output.textContent = generated.value;
      const rating = `${strengthOf(generated.bits)} · ${generated.bits} bits`;
      strength.textContent = rating;
      announce.textContent = "";
      requestAnimationFrame(() => {
        announce.textContent = `New password generated, ${rating}`;
      });
      copied.textContent = "";
      error.textContent = "";
    } catch (err) {
      error.textContent = api.messageOf(err);
    }
  }

  range.addEventListener("input", () => {
    length = clampLength(Number(range.value));
    shownLength.textContent = String(length);
    void refresh();
  });
  for (const box of Object.values(boxes)) {
    box.addEventListener("change", () => {
      if (!Object.values(boxes).some((other) => other.checked)) {
        box.checked = true;
        error.textContent = "At least one set of characters must stay on.";
        return;
      }
      void refresh();
    });
  }

  const regenerate = iconButton("refresh", "Regenerate");
  regenerate.addEventListener("click", () => void refresh());
  const copy = button({ icon: "copy", label: "Copy", kind: onUse ? "" : "primary" });
  copy.addEventListener("click", () => {
    if (current.value) void copyText(current.value, "the password", copied);
  });
  const actions = h("div", { class: "dialog-actions" }, copy);
  if (onUse) {
    const use = h("button", { type: "button", class: "btn btn-primary" }, "Use as new value");
    use.addEventListener("click", () => {
      const value = current.value;
      if (!value) {
        error.textContent = "There is no password yet. Generate one first.";
        return;
      }
      m.close();
      // After the close handler has returned focus to the opener, so the value field keeps it.
      void m.closed.then(() => onUse(value));
    });
    actions.append(use);
  }

  m.body.append(
    h("div", { class: "gen-well" }, output, regenerate),
    h(
      "div",
      { class: "gen-length" },
      h("label", { for: rangeId, class: "field-label" }, "Length"),
      shownLength,
      range,
    ),
    strength,
    announce,
    charset,
    error,
    copied,
    actions,
  );
  m.closed.then(() => {
    current.value = "";
    output.textContent = "";
  });
  regenerate.focus();
  void refresh();
}

// ---- Settings -----------------------------------------------------------------------------

/**
 * One settings row: what it is on the left, its controls on the right.
 * @param {string} title
 * @param {HTMLElement} about one sentence on what it does
 * @param {HTMLElement[]} controls
 * @param {HTMLElement} [result] a line under the row, such as a check's outcome
 */
function section(title, about, controls, result) {
  const headingId = uid("set");
  return h(
    "section",
    { class: "set-row", "aria-labelledby": headingId },
    h("div", { class: "set-text" }, h("h3", { id: headingId }, title), about),
    h("div", { class: "set-actions" }, ...controls),
    result,
  );
}

/**
 * @param {string} label
 * @param {() => void | Promise<void>} onClick
 * @param {string} [kind]
 */
function actionButton(label, onClick, kind) {
  const el = h("button", { type: "button", class: kind ? `btn btn-${kind}` : "btn" }, label);
  el.addEventListener("click", () => void onClick());
  return el;
}

async function changeMasterFlow() {
  const session = state.session;
  const out = { key: /** @type {import("./api.js").Issued | null} */ (null) };
  const ok = await askDialog({
    title: "Change master password",
    intro: "Your keys are encrypted again under the new password.",
    fields: [
      { label: "Current master password", type: "password", autocomplete: "current-password" },
      {
        label: "New master password",
        type: "password",
        autocomplete: "new-password",
        policy: true,
        hint: PASSWORD_HINT,
      },
      { label: "Confirm new master password", type: "password", autocomplete: "new-password" },
    ],
    submitLabel: "Change password",
    busyLabel: "Changing…",
    work: async ([current = "", next = "", again = ""]) => {
      if (!current) throw new Error("Enter your current master password.");
      if (next !== again) throw new Error("The new password and its confirmation do not match.");
      const key = await api.changeMaster(current, next);
      // A lock landed mid-call: never put the key over the lock screen. It stays unconfirmed,
      // so the next unlock asks for a new one.
      if (session === state.session) out.key = key;
    },
  });
  if (!ok || session !== state.session) return;
  say("Master password changed.");
  if (out.key) await showRecoveryKey(out.key);
}

/**
 * Offered at unlock while a recovery key issued by the format upgrade was
 * never confirmed (the app closed before it was typed back).
 */
export function replaceUnconfirmedRecoveryKey() {
  return recoveryFlow(
    true,
    "Your recovery key was replaced and never confirmed. Make a new one now.",
  );
}

/**
 * @param {boolean} on
 * @param {string} [why] leads the dialog instead of the usual line
 */
async function recoveryFlow(on, why = "") {
  const session = state.session;
  const out = { key: /** @type {import("./api.js").Issued | null} */ (null) };
  const replacing = on && Boolean(state.snapshot?.hasRecovery);
  const ok = await askDialog({
    title: on
      ? replacing
        ? "Replace recovery key"
        : "Turn on recovery key"
      : "Turn off recovery key",
    intro:
      why ||
      (on
        ? "You will get a new recovery key, shown once. Any older recovery key stops working."
        : "Without a recovery key, a forgotten master password cannot be recovered by anyone."),
    fields: [MASTER_FIELD],
    submitLabel: on ? "Create recovery key" : "Turn off recovery key",
    busyLabel: "Working…",
    danger: !on,
    work: async ([master = ""]) => {
      if (!master) throw new Error("Enter your master password.");
      const key = await api.setRecovery(master, on);
      if (session === state.session) out.key = key;
    },
  });
  if (!ok || session !== state.session) return;
  if (state.snapshot) state.snapshot.hasRecovery = on;
  say(on ? "Recovery key is on." : "Recovery key is off.");
  if (out.key) await showRecoveryKey(out.key);
}

async function exportFlow() {
  const out = { path: /** @type {string | null} */ (null) };
  const ok = await askDialog({
    title: "Export a backup",
    intro:
      "A backup is an encrypted copy of your vault. It opens with your current master password. Next you choose where to save it.",
    fields: [MASTER_FIELD],
    submitLabel: "Choose where to save",
    busyLabel: "Exporting…",
    work: async ([master = ""]) => {
      if (!master) throw new Error("Enter your master password.");
      // A delete still waiting would otherwise be in the copy.
      await commitPending();
      out.path = await api.exportBackup(master);
    },
  });
  if (!ok) return;
  say(out.path ? `Backup saved to ${out.path}.` : "No backup was saved.");
}

async function truncateFlow() {
  const keys = state.snapshot?.rows.length ?? 0;
  const projects = state.snapshot?.projects.length ?? 0;
  const out = { snapshot: /** @type {api.Snapshot | null} */ (null) };
  const ok = await askDialog({
    title: "Delete all keys",
    intro: `This deletes all ${keys} ${keys === 1 ? "key" : "keys"} in ${projects} ${projects === 1 ? "project" : "projects"}, and the backup copy kept beside the vault. It cannot be undone. Export a backup first if you might need them.`,
    fields: [MASTER_FIELD],
    submitLabel: "Delete all keys",
    busyLabel: "Deleting…",
    danger: true,
    work: async ([master = ""]) => {
      if (!master) throw new Error("Enter your master password.");
      await commitPending();
      out.snapshot = await api.truncate(master);
    },
  });
  if (!ok || !out.snapshot) return;
  hooks.applySnapshot(out.snapshot);
  say(`Deleted all ${keysWord(keys)}.`);
}

/**
 * @param {HTMLButtonElement} check
 * @param {HTMLElement} resultBox
 */
async function verifyFlow(check, resultBox) {
  resultBox.textContent = "";
  await run(
    check,
    "Checking…",
    async () => {
      try {
        const name = await api.verifyDownload();
        if (!name) return;
        const text = `Verified. ${name} matches the signed SHA512SUMS.txt, and both signatures (Ed25519 and ML-DSA-87) are valid.`;
        resultBox.textContent = text;
        say(text);
      } catch (err) {
        const failure = api.failureOf(err);
        const text =
          failure.code === "no-release-key"
            ? "This build of Salted has no release key yet, so it cannot check downloads."
            : `Not verified. ${failure.message}`;
        resultBox.textContent = text;
        sayError(text);
      }
    },
    sayError,
  );
}

export function openSettings() {
  const m = modal("Settings", { size: "settings" });

  const recovery = h("div", { class: "set-buttons" });
  const recoveryText = h("p", {});
  /** @param {boolean} [refocus] put focus on the first new button, the old one is gone */
  const paintRecovery = (refocus = false) => {
    const on = Boolean(state.snapshot?.hasRecovery);
    recoveryText.textContent = on
      ? "A recovery key is on. It opens the vault if you forget the master password."
      : "No recovery key. If you forget the master password, nothing can open the vault.";
    recovery.replaceChildren(
      ...(on
        ? [
            actionButton("Replace recovery key…", () => redo(true)),
            actionButton("Turn off recovery key…", () => redo(false)),
          ]
        : [actionButton("Turn on recovery key…", () => redo(true))]),
    );
    if (refocus) recovery.querySelector("button")?.focus();
  };
  /** @param {boolean} on */
  const redo = (on) => recoveryFlow(on).then(() => paintRecovery(true));
  paintRecovery();

  const verifyResult = h("p", { class: "verify-result", role: "status" });
  const check = actionButton("Check a downloaded update…", () => verifyFlow(check, verifyResult));

  const single = h("input", { type: "checkbox", checked: singleKeyShortcuts() });
  single.addEventListener("change", () => {
    setSingleKeyShortcuts(single.checked);
    say(`Single-key shortcuts are ${single.checked ? "on" : "off"}.`);
  });

  m.body.append(
    section("Master password", paragraph("Change the password that opens the vault."), [
      actionButton("Change master password…", changeMasterFlow),
    ]),
    section("Recovery key", recoveryText, [recovery]),
    section(
      "Backups",
      paragraph("An encrypted copy of the vault that opens with your current master password."),
      [actionButton("Export backup…", exportFlow)],
    ),
    section(
      "Verify a download",
      paragraph(
        "Checks a downloaded update against SHA512SUMS.txt and its Ed25519 and ML-DSA-87 signatures in the same folder, with the release key built into this app. Nothing is sent anywhere.",
      ),
      [check],
      verifyResult,
    ),
    section(
      "Keyboard",
      paragraph(
        "The keys / and ? work without Ctrl or Cmd, and only while no field has focus. Turn them off if they get in the way of speech input or a switch device.",
      ),
      [h("label", { class: "check" }, single, h("span", {}, "Single-key shortcuts (/ and ?)"))],
    ),
    section(
      "Help",
      h(
        "p",
        {},
        "Questions or a problem? Email ",
        h("strong", {}, SUPPORT_EMAIL),
        ". Website: ",
        h("strong", {}, WEBSITE),
        ". Never send your master password, recovery key or vault file.",
      ),
      [],
    ),
    section(
      "Danger zone",
      paragraph(
        "Deletes every key in every project, and the backup copy beside the vault. This cannot be undone.",
      ),
      [actionButton("Delete all keys…", truncateFlow, "danger-outline")],
    ),
  );
  m.closeButton?.focus();
}

// ---- Shortcut list ------------------------------------------------------------------------

/**
 * @param {Command[]} commands
 */
export function openShortcuts(commands) {
  const m = modal("Keyboard shortcuts", { size: "wide" });
  /** @type {Map<string, Command[]>} */
  const groups = new Map();
  for (const command of commands) {
    if (command.keys.length === 0 || (command.single && !singleKeyShortcuts())) continue;
    const list = groups.get(command.group) ?? [];
    list.push(command);
    groups.set(command.group, list);
  }
  const wrap = h("div", { class: "shortcut-groups" });
  for (const [group, list] of groups) {
    const headingId = uid("sg");
    wrap.append(
      h(
        "section",
        { "aria-labelledby": headingId },
        h("h3", { id: headingId }, group),
        h(
          "table",
          { class: "shortcut-table" },
          h(
            "tbody",
            {},
            ...list.map((command) =>
              h(
                "tr",
                {},
                h("th", { scope: "row" }, command.label),
                h("td", {}, keyChips(command.keys)),
              ),
            ),
          ),
        ),
      ),
    );
  }
  m.body.append(wrap);
  m.closeButton?.focus();
}

// ---- Command palette ----------------------------------------------------------------------

/**
 * @param {Command[]} commands
 */
export async function openPalette(commands) {
  const m = modal("Command palette", { size: "palette" });
  const listId = uid("palette");
  /** @type {{ label: string, keys: string[], run: () => void }[]} */
  const items = [];
  for (const command of commands) {
    const run = command.run;
    // Undo only means something while a delete is waiting.
    if (command.id === "undo-delete" && !canUndo()) continue;
    if (command.palette && run)
      items.push({ label: command.label, keys: command.keys, run: () => run() });
  }
  for (const [index, name] of projectNames().entries()) {
    items.push({
      label: `Switch to project ${name}`,
      keys: [],
      run: () => hooks.switchProject(index),
    });
  }

  const input = h("input", {
    type: "text",
    role: "combobox",
    "aria-expanded": "true",
    "aria-controls": listId,
    "aria-autocomplete": "list",
    "aria-label": "Type a command",
    autocomplete: "off",
    spellcheck: "false",
    placeholder: "Type a command",
    class: "palette-input",
  });
  const list = h("ul", {
    role: "listbox",
    id: listId,
    class: "palette-list",
    "aria-label": "Commands",
  });
  // Outside the listbox, which may hold only options.
  const none = h("p", { class: "palette-empty", role: "status" });
  /** @type {typeof items} */
  let shown = [];
  let active = 0;

  function paint() {
    const query = input.value.trim().toLowerCase();
    shown = items.filter((item) => item.label.toLowerCase().includes(query));
    active = Math.max(0, Math.min(active, shown.length - 1));
    none.textContent = shown.length === 0 ? "No command matches." : "";
    input.setAttribute("aria-expanded", String(shown.length > 0));
    if (shown.length === 0) {
      list.replaceChildren();
      input.removeAttribute("aria-activedescendant");
      return;
    }
    list.replaceChildren(
      ...shown.map((item, index) => {
        const option = h(
          "li",
          {
            role: "option",
            id: `${listId}-${index}`,
            class: "palette-item",
            "aria-selected": index === active ? "true" : "false",
          },
          h("span", {}, item.label),
          item.keys.length > 0 ? keyChips(item.keys) : null,
        );
        option.addEventListener("mousedown", (event) => event.preventDefault());
        option.addEventListener("click", () => choose(index));
        return option;
      }),
    );
    input.setAttribute("aria-activedescendant", `${listId}-${active}`);
    document.getElementById(`${listId}-${active}`)?.scrollIntoView({ block: "nearest" });
  }

  /** @param {number} index */
  async function choose(index) {
    const item = shown[index];
    if (!item) return;
    m.close();
    await m.closed;
    item.run();
  }

  input.addEventListener("input", () => {
    active = 0;
    paint();
  });
  input.addEventListener("keydown", (event) => {
    if (event.key === "ArrowDown" || event.key === "ArrowUp") {
      event.preventDefault();
      if (shown.length === 0) return;
      active = (active + (event.key === "ArrowDown" ? 1 : shown.length - 1)) % shown.length;
      paint();
    } else if (event.key === "Enter") {
      event.preventDefault();
      void choose(active);
    }
  });

  m.body.append(input, list, none);
  paint();
  input.focus();
  await m.closed;
}
