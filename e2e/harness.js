// Shared set-up for the journeys. Not a test file: Playwright only runs *.spec.js.

import { readFileSync } from "node:fs";
import { fileURLToPath } from "node:url";
import { expect } from "@playwright/test";

const FAKE = fileURLToPath(new URL("./fake-tauri.js", import.meta.url));
/** The policy the app ships with, read from the Tauri config so the two cannot drift apart. */
const CSP = JSON.parse(
  readFileSync(new URL("../app/tauri.conf.json", import.meta.url), "utf8"),
).app.security.csp;

export const MASTER = "correct horse battery staple";
/** The key the fake hands out; keep in step with fake-tauri.js. */
export const RECOVERY = "ABCD-EFGH-JKMN-PQRS-TVWX-YZ01-2345-6789-ABCD-EFGH-JKMN-PQRS-TVW0";
/** Rows are [project, key, value]. In the table, API_TOKEN sorts before DB_PASSWORD. */
export const ROWS = [
  ["default", "API_TOKEN", "alpha-secret-1"],
  ["default", "DB_PASSWORD", "fake-db-value-0001"],
  ["Work", "SLACK_WEBHOOK", "slack-hook-3"],
];

/**
 * Loads the page with the fake Rust side. With `seed`, the fake starts as an existing,
 * locked vault holding those rows.
 * @param {import("@playwright/test").Page} page
 * @param {{ recovery?: boolean, rows?: string[][], notes?: string[][] }} [seed] `notes` are
 *   [title, text], the first changed most recently
 * @param {Record<string, unknown>} [props] set on the fake before the page runs, such as
 *   `lockoutSecs` or `problem`
 */
export async function openPage(page, seed, props) {
  await page.addInitScript({ path: FAKE });
  if (props) await page.addInitScript((set) => Object.assign(window.__fake, set), props);
  if (seed) {
    await page.addInitScript(
      ({ master, recovery, rows, notes }) => {
        const fake = window.__fake;
        fake.exists = true;
        fake.master = master;
        fake.recovery = recovery;
        for (const [project, key, value] of rows) {
          fake.rows.set(`${project.toLowerCase()}\u0000${key.toLowerCase()}`, {
            project,
            key,
            value,
            updated: 1_700_000_000,
          });
        }
        // Newest first in the list, as given.
        for (const [i, [title, text]] of notes.entries()) {
          fake.addNote(title, text, 1_700_000_000 - i);
        }
      },
      {
        master: MASTER,
        recovery: seed.recovery ?? false,
        rows: seed.rows ?? ROWS,
        notes: seed.notes ?? [],
      },
    );
  }
  await page.goto("/index.html");
}

/** @param {import("@playwright/test").Page} page */
export async function unlock(page) {
  await page.getByLabel("Master password").fill(MASTER);
  await page.getByRole("button", { name: "Unlock" }).click();
  await expect(page.getByRole("heading", { level: 1, name: "default" })).toBeVisible();
}

/**
 * Opens the seeded vault and signs in through the unlock screen.
 * @param {import("@playwright/test").Page} page
 * @param {{ recovery?: boolean, rows?: string[][], notes?: string[][] }} [seed] `notes` are
 *   [title, text], the first changed most recently
 */
export async function openVault(page, seed = {}) {
  await openPage(page, seed);
  await unlock(page);
}

/**
 * Types the recovery key back in the "Save your recovery key" dialog and closes it.
 * @param {import("@playwright/test").Page} page
 */
export async function confirmRecoveryKey(page) {
  const dialog = page.getByRole("dialog", { name: "Save your recovery key" });
  await dialog.getByLabel("Type the key back to confirm you saved it").fill(RECOVERY);
  await dialog.getByRole("button", { name: "I have saved it" }).click();
  await expect(dialog).toBeHidden();
}

/**
 * @param {import("@playwright/test").Page} page
 * @param {string} name
 * @param {string} value
 */
export async function addKey(page, name, value) {
  const form = await openAddForm(page);
  await form.getByLabel("Key name", { exact: true }).fill(name);
  await form.getByLabel("Value", { exact: true }).fill(value);
  await form.getByRole("button", { name: "Add key" }).click();
  await expect(form).toBeHidden();
  await expect(page.getByRole("row", { name: new RegExp(name) })).toBeVisible();
}

/**
 * Opens the "Add a key" dialog from the sheet's Add key button.
 * @param {import("@playwright/test").Page} page
 */
export async function openAddForm(page) {
  await page.getByRole("button", { name: "Add key", exact: true }).click();
  const form = page.getByRole("form", { name: "Add a key" });
  await expect(form).toBeVisible();
  return form;
}

/**
 * Opens a row's menu and returns its Edit or Delete item.
 * @param {import("@playwright/test").Page} page
 * @param {string} key
 * @param {"Edit" | "Delete"} action
 */
export async function rowAction(page, key, action) {
  await page.getByRole("button", { name: `More actions for ${key}` }).click();
  return page.getByRole("button", { name: `${action} ${key}` });
}

/**
 * Serves the page with the Content-Security-Policy the app ships with, and collects every
 * violation the browser reports. Call before openPage; read the result with `violations`.
 * @param {import("@playwright/test").Page} page
 * @returns {Promise<() => Promise<string[]>>} reads the violations seen so far
 */
export async function enforceCsp(page) {
  await page.route("**/index.html", async (route) => {
    const response = await route.fetch();
    await route.fulfill({
      response,
      headers: { ...response.headers(), "content-security-policy": CSP },
    });
  });
  await page.addInitScript(() => {
    window.__violations = [];
    document.addEventListener("securitypolicyviolation", (event) => {
      window.__violations.push(`${event.violatedDirective}: ${event.blockedURI || event.sample}`);
    });
  });
  return () => page.evaluate(() => window.__violations);
}

/**
 * Jumps the page clock forward, firing timers that fall due once. Needs `page.clock.install()`
 * before the page loads.
 * @param {import("@playwright/test").Page} page
 * @param {number} ms
 */
export async function skipTime(page, ms) {
  await page.clock.fastForward(ms);
}

/** How long the page lets a delete be undone (UNDO_MS in ui/undo.js). */
export const UNDO_MS = 10_000;
