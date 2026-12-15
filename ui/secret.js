// Value fields with a show/hide toggle: the only place a secret being typed is held.

import { h, icon, iconButton } from "./dom.js";
import { REVEAL_MS, say } from "./state.js";

// ---- Value fields with a show/hide toggle -------------------------------------------------

/**
 * A value field that never puts a secret into a non-password element unless the person chose
 * to show it. Hidden, it is a single-line password input; shown, it is a textarea, so a value
 * with several lines can be typed, pasted and read. Only one of the two is in the page.
 * @typedef {{ box: HTMLElement, pw: HTMLInputElement, ta: HTMLTextAreaElement, shown: boolean,
 *   value: string, focus: () => void, show: () => void, hide: () => boolean,
 *   onShow: () => void }} Secret
 */

/**
 * Enter submits and Shift+Enter adds a line (shown only), through `onSubmit`.
 * @param {Record<string, string>} attrs
 * @param {() => void} onSubmit
 * @param {(event: KeyboardEvent) => void} [onKey] every other key
 * @returns {Secret}
 */
export function secretField(attrs, onSubmit, onKey = () => {}) {
  const base = { autocomplete: "off", spellcheck: "false", autocapitalize: "off", ...attrs };
  const pw = h("input", { ...base, type: "password" });
  const ta = h("textarea", { ...base, class: "secret", rows: "1" });
  const box = h("div", { class: "secret-box" }, pw);
  for (const el of [pw, ta]) {
    el.addEventListener("keydown", (event) => {
      if (!(event instanceof KeyboardEvent)) return;
      if (event.key === "Enter" && !event.shiftKey) {
        event.preventDefault();
        onSubmit();
      } else {
        onKey(event);
      }
    });
  }
  // A password input flattens newlines, so pasted or dropped text with several lines goes to
  // the textarea. A drop replaces the selection, which is close enough for a secret field.
  /** @param {Event} event @param {DataTransfer | null | undefined} data */
  const intoTextarea = (event, data) => {
    const text = data?.getData("text") ?? "";
    if (!text.includes("\n")) return;
    event.preventDefault();
    const start = pw.selectionStart ?? pw.value.length;
    const end = pw.selectionEnd ?? start;
    secret.show();
    ta.focus();
    ta.setRangeText(text, start, end, "end");
    say("Shown, because the value has more than one line.");
  };
  pw.addEventListener("paste", (event) => intoTextarea(event, event.clipboardData));
  pw.addEventListener("drop", (event) => intoTextarea(event, event.dataTransfer));
  /** @type {Secret} */
  const secret = {
    box,
    onShow: () => {},
    pw,
    ta,
    shown: false,
    get value() {
      return secret.shown ? ta.value : pw.value;
    },
    set value(next) {
      if (secret.shown) ta.value = next;
      else pw.value = next;
    },
    focus: () => (secret.shown ? ta : pw).focus(),
    show: () => {
      if (secret.shown) return;
      const focused = document.activeElement === pw;
      ta.value = pw.value;
      pw.value = "";
      box.replaceChildren(ta);
      secret.shown = true;
      if (focused) ta.focus();
      secret.onShow();
    },
    // A password input cannot hold a newline, so a value with several lines stays shown.
    hide: () => {
      if (!secret.shown) return true;
      if (ta.value.includes("\n")) return false;
      const focused = document.activeElement === ta;
      pw.value = ta.value;
      ta.value = "";
      box.replaceChildren(pw);
      secret.shown = false;
      if (focused) pw.focus();
      return true;
    },
  };
  return secret;
}

/**
 * @param {Secret} secret
 * @param {string} name what the toggle is for, e.g. "value"
 * @returns {HTMLButtonElement}
 */
export function revealToggle(secret, name) {
  const toggle = iconButton("eye", `Show ${name}`);
  /** @type {number | undefined} */
  let timer;
  /** @param {boolean} shown */
  const paint = (shown) => {
    const label = `${shown ? "Hide" : "Show"} ${name}`;
    toggle.setAttribute("aria-pressed", String(shown));
    toggle.setAttribute("aria-label", label);
    toggle.title = label;
    toggle.replaceChildren(icon(shown ? "eye-off" : "eye"));
  };
  const hide = () => {
    clearTimeout(timer);
    if (secret.hide()) paint(false);
    else say("A value with several lines stays visible. Clear it to hide it.");
  };
  paint(secret.shown);
  // Whoever shows the field (this button, a multi-line paste, "Show current value") lands here.
  secret.onShow = () => {
    paint(true);
    clearTimeout(timer);
    timer = window.setTimeout(hide, REVEAL_MS);
  };
  toggle.addEventListener("click", () => {
    if (secret.shown) hide();
    else secret.show();
  });
  return toggle;
}
