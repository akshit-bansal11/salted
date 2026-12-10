// Small DOM helpers. Data only ever goes in through textContent or text nodes, never innerHTML.

import * as api from "./api.js";

/**
 * @typedef {string | number | boolean | null | undefined} AttrValue
 * @typedef {Node | string | null | undefined | false} Child
 */

/**
 * @template {keyof HTMLElementTagNameMap} K
 * @param {K} tag
 * @param {Record<string, AttrValue>} [attrs] true sets a boolean attribute; false or null skips it
 * @param {...Child} children
 * @returns {HTMLElementTagNameMap[K]}
 */
export function h(tag, attrs = {}, ...children) {
  const el = document.createElement(tag);
  for (const [name, value] of Object.entries(attrs)) {
    if (value === false || value === null || value === undefined) continue;
    el.setAttribute(name, value === true ? "" : String(value));
  }
  for (const child of children) {
    if (child !== null && child !== undefined && child !== false) el.append(child);
  }
  return el;
}

let counter = 0;
/**
 * @param {string} prefix
 * @returns {string}
 */
export function uid(prefix) {
  counter += 1;
  return `${prefix}-${counter}`;
}

// ---- Icons: one set, drawn with the same stroke, decorative unless a label says otherwise --

/** @type {Record<string, string[]>} */
const ICONS = {
  eye: ["M2 12s3.5-7 10-7 10 7 10 7-3.5 7-10 7S2 12 2 12z", "M12 9a3 3 0 1 0 0 6 3 3 0 0 0 0-6z"],
  "eye-off": [
    "M3 3l18 18",
    "M10.6 5.1A9.8 9.8 0 0 1 12 5c6.5 0 10 7 10 7a17 17 0 0 1-3.2 4",
    "M6.4 6.4C3.9 8.2 2 12 2 12s3.5 7 10 7c1.6 0 3-.4 4.2-1",
    "M9.9 9.9a3 3 0 0 0 4.2 4.2",
  ],
  copy: ["M9 9h11v11H9z", "M15 5V4H4v11h1"],
  pencil: ["M4 20h4L19 9l-4-4L4 16z", "M13.5 6.5l4 4"],
  trash: ["M4 7h16", "M10 11v6", "M14 11v6", "M6 7l1 13h10l1-13", "M9 7V4h6v3"],
  plus: ["M12 5v14", "M5 12h14"],
  lock: ["M6 11h12v9H6z", "M8 11V8a4 4 0 0 1 8 0v3"],
  // Feather's "settings" gear (MIT licence).
  gear: [
    "M12 9a3 3 0 1 0 0 6 3 3 0 0 0 0-6z",
    "M19.4 15a1.65 1.65 0 0 0 .33 1.82l.06.06a2 2 0 1 1-2.83 2.83l-.06-.06a1.65 1.65 0 0 0-1.82-.33 1.65 1.65 0 0 0-1 1.51V21a2 2 0 1 1-4 0v-.09A1.65 1.65 0 0 0 9 19.4a1.65 1.65 0 0 0-1.82.33l-.06.06a2 2 0 1 1-2.83-2.83l.06-.06A1.65 1.65 0 0 0 4.68 15a1.65 1.65 0 0 0-1.51-1H3a2 2 0 1 1 0-4h.09A1.65 1.65 0 0 0 4.6 9a1.65 1.65 0 0 0-.33-1.82l-.06-.06a2 2 0 1 1 2.83-2.83l.06.06A1.65 1.65 0 0 0 9 4.68a1.65 1.65 0 0 0 1-1.51V3a2 2 0 1 1 4 0v.09a1.65 1.65 0 0 0 1 1.51 1.65 1.65 0 0 0 1.82-.33l.06-.06a2 2 0 1 1 2.83 2.83l-.06.06A1.65 1.65 0 0 0 19.4 9a1.65 1.65 0 0 0 1.51 1H21a2 2 0 1 1 0 4h-.09a1.65 1.65 0 0 0-1.51 1z",
  ],
  search: ["M11 4a7 7 0 1 0 0 14 7 7 0 0 0 0-14z", "M20 20l-4-4"],
  spark: [
    "M12 3v4",
    "M12 17v4",
    "M3 12h4",
    "M17 12h4",
    "M6 6l2 2",
    "M16 16l2 2",
    "M18 6l-2 2",
    "M8 16l-2 2",
  ],
  folder: ["M3 6h6l2 2h10v11H3z"],
  note: ["M6 3h9l4 4v14H6z", "M14 3v5h5", "M9 12h7", "M9 16h7"],
  keyboard: ["M3 6h18v12H3z", "M7 10h.01", "M11 10h.01", "M15 10h.01", "M7 14h10"],
  check: ["M5 12l5 5 9-10"],
  refresh: ["M20 11a8 8 0 0 0-14-4L4 9", "M4 4v5h5", "M4 13a8 8 0 0 0 14 4l2-2", "M20 20v-5h-5"],
  shield: ["M12 3l8 3v6c0 4.5-3.2 8-8 9-4.8-1-8-4.5-8-9V6z", "M9 12l2 2 4-4"],
  command: ["M9 9V6a3 3 0 1 0-3 3h12a3 3 0 1 0-3-3v12a3 3 0 1 0 3-3H6a3 3 0 1 0 3 3z"],
  x: ["M6 6l12 12", "M18 6L6 18"],
  more: [
    "M11 5a1 1 0 1 0 2 0 1 1 0 1 0-2 0",
    "M11 12a1 1 0 1 0 2 0 1 1 0 1 0-2 0",
    "M11 19a1 1 0 1 0 2 0 1 1 0 1 0-2 0",
  ],
  menu: ["M4 7h16", "M4 12h16", "M4 17h16"],
};

/**
 * @param {Record<string, string>} attrs
 * @param {string[]} paths
 * @returns {SVGSVGElement}
 */
function svgOf(attrs, paths) {
  const ns = "http://www.w3.org/2000/svg";
  const svg = document.createElementNS(ns, "svg");
  for (const [attr, value] of Object.entries({
    viewBox: "0 0 24 24",
    "aria-hidden": "true",
    focusable: "false",
    ...attrs,
  })) {
    svg.setAttribute(attr, value);
  }
  for (const d of paths) {
    const path = document.createElementNS(ns, "path");
    path.setAttribute("d", d);
    svg.append(path);
  }
  return svg;
}

/**
 * @param {string} name
 * @returns {SVGSVGElement}
 */
export function icon(name) {
  return svgOf(
    {
      width: "16",
      height: "16",
      fill: "none",
      stroke: "currentColor",
      "stroke-width": "1.75",
      "stroke-linecap": "round",
      "stroke-linejoin": "round",
      class: "icon",
    },
    ICONS[name] ?? [],
  );
}

/**
 * The mark: a salt crystal (a cube) in three saffron tones, a keyhole cut through the
 * right face. Same paths as assets/brand/salted/mark.svg.
 */
const MARK = [
  ["#f6c24b", "M12 2L20.66 7L12 12L3.34 7Z"],
  ["#d9a22e", "M3.34 7L12 12V22L3.34 17Z"],
  [
    "#a87412",
    "M12 12L20.66 7V17L12 22ZM15.81 15.39L15.29 18.5L17.37 17.3L16.85 14.79A2.08 1.2 -60 1 0 15.81 15.39Z",
  ],
];

/** @returns {HTMLElement} the mark and the name */
export function brand() {
  const mark = svgOf(
    { width: "20", height: "20", "fill-rule": "evenodd", class: "mark" },
    MARK.map(([, d]) => d),
  );
  mark.querySelectorAll("path").forEach((path, i) => {
    path.setAttribute("fill", MARK[i]?.[0] ?? "currentColor");
  });
  return h("div", { class: "brand" }, mark, h("span", { class: "brand-name" }, "Salted"));
}

/**
 * A square button that shows only an icon. Its accessible name is also its tooltip.
 * @param {string} iconName
 * @param {string} name
 * @param {{ title?: string, act?: string }} [options]
 * @returns {HTMLButtonElement}
 */
export function iconButton(iconName, name, { title, act } = {}) {
  return h(
    "button",
    {
      type: "button",
      class: "btn btn-icon",
      "aria-label": name,
      title: title ?? name,
      "data-act": act,
    },
    icon(iconName),
  );
}

/**
 * A button with an icon and a visible label. In the top bar the label hides on narrow
 * windows; the accessible name always contains it (SC 2.5.3).
 * @param {{ icon?: string, label: string, name?: string, kind?: string, act?: string }} spec
 * @returns {HTMLButtonElement}
 */
export function button(spec) {
  const el = h(
    "button",
    {
      type: "button",
      class: `btn${spec.kind ? ` btn-${spec.kind}` : ""}`,
      "aria-label": spec.name ?? spec.label,
      "data-act": spec.act,
    },
    spec.icon ? icon(spec.icon) : null,
    h("span", { class: "btn-label" }, spec.label),
  );
  return el;
}

// ---- Form fields --------------------------------------------------------------------------

/**
 * @typedef {{ label: string, type?: string, autocomplete?: string, hint?: string,
 *   policy?: boolean, placeholder?: string }} FieldSpec
 * @typedef {{ el: HTMLElement, input: HTMLInputElement, setError: (message: string) => void,
 *   clear: () => void }} Field
 */

/**
 * A label that wraps its control, an optional hint and an error line next to it. With
 * `policy`, the password policy is checked when the field loses focus (UX-17).
 * @param {FieldSpec} spec
 * @returns {Field}
 */
export function field(spec) {
  const id = uid("f");
  const input = h("input", {
    id,
    type: spec.type ?? "text",
    autocomplete: spec.autocomplete ?? "off",
    spellcheck: "false",
    autocapitalize: "off",
    placeholder: spec.placeholder,
  });
  const error = h("p", { class: "field-error", id: `${id}-err` });
  const hint = spec.hint ? h("p", { class: "field-hint", id: `${id}-hint` }, spec.hint) : null;
  input.setAttribute("aria-describedby", hint ? `${id}-hint ${id}-err` : `${id}-err`);
  const el = h(
    "div",
    { class: "field" },
    h("label", {}, h("span", { class: "field-label" }, spec.label), input),
    hint,
    error,
  );
  /** @param {string} message */
  const setError = (message) => {
    error.textContent = message;
    input.setAttribute("aria-invalid", message ? "true" : "false");
  };
  if (spec.policy) {
    input.addEventListener("blur", async () => {
      if (!input.value) return;
      try {
        await api.checkPassword(input.value);
        setError("");
      } catch (err) {
        setError(api.messageOf(err));
      }
    });
  }
  return {
    el,
    input,
    setError,
    clear: () => {
      input.value = "";
    },
  };
}

/**
 * Runs `work` with the button showing a pending label; a failure goes to `onError`.
 * @param {HTMLButtonElement} submit
 * @param {string} busyLabel
 * @param {() => Promise<void>} work
 * @param {(message: string) => void} onError
 */
export async function run(submit, busyLabel, work, onError) {
  if (submit.disabled) return;
  const label = submit.textContent ?? "";
  submit.disabled = true;
  submit.textContent = busyLabel;
  try {
    await work();
  } catch (err) {
    onError(api.messageOf(err));
  } finally {
    if (submit.isConnected) {
      submit.disabled = false;
      submit.textContent = label;
    }
  }
}

/**
 * A paragraph that announces its text when it changes.
 * @param {string} [cls]
 * @returns {HTMLParagraphElement}
 */
export function alertLine(cls = "form-error") {
  return h("p", { class: cls, role: "alert" });
}

/**
 * Normalises text typed or pasted for a code: drops spaces and dashes, upper-cases.
 * @param {string} text
 * @returns {string}
 */
export function codeOf(text) {
  return text.replace(/[^A-Za-z0-9]/g, "").toUpperCase();
}
