// Screenshots for design review: every screen at the largest common and the smallest window,
// in light and dark. They assert nothing about the look; CI uploads them as `screens`.

import { fileURLToPath } from "node:url";
import { expect, test } from "@playwright/test";
import { MASTER, openAddForm, openPage, rowAction, unlock } from "./harness.js";

const DIR = fileURLToPath(new URL("./test-results/screens/", import.meta.url));
const SIZES = [
  [1280, 800],
  [640, 480],
];
const SCHEMES = /** @type {const} */ (["light", "dark"]);

/** Eight clearly fake keys in three projects. */
const SEED = [
  ["default", "API_TOKEN", "fake-token-value-0001"],
  ["default", "DATABASE_URL", "fake-token-value-0002"],
  ["default", "SENTRY_DSN", "fake-token-value-0003"],
  ["Work", "SLACK_WEBHOOK", "fake-token-value-0004"],
  ["Work", "BUILD_HOOK", "fake-token-value-0005"],
  ["Work", "JIRA_LOGIN", "fake-token-value-0006"],
  ["Home", "ROUTER_ADMIN", "fake-token-value-0007"],
  ["Home", "NAS_LOGIN", "fake-token-value-0008"],
];

/**
 * @param {import("@playwright/test").Page} page
 * @param {string} name
 */
const heading = (page, name) => page.getByRole("heading", { level: 1, name });

/**
 * The seeded vault, unlocked, with keys changed today, a few days ago and earlier.
 * @param {import("@playwright/test").Page} page
 */
async function openSeeded(page) {
  await openPage(page, { rows: SEED });
  await page.evaluate(() => {
    const now = Math.floor(Date.now() / 1000);
    let age = 0;
    for (const row of window.__fake.rows.values()) {
      row.updated = now - age;
      age += 86_400 * 4;
    }
  });
  await unlock(page);
}

/** @type {Record<string, (page: import("@playwright/test").Page) => Promise<void>>} */
const SCREENS = {
  setup: async (page) => {
    await openPage(page);
    await expect(heading(page, "Create your vault")).toBeVisible();
  },
  unlock: async (page) => {
    await openPage(page, { rows: SEED });
    await expect(heading(page, "Unlock your vault")).toBeVisible();
  },
  recovery: async (page) => {
    await openPage(page, { rows: SEED, recovery: true });
    await page.getByRole("button", { name: "Forgot it? Use the recovery key" }).click();
    await expect(heading(page, "Use your recovery key")).toBeVisible();
  },
  vault: openSeeded,
  "vault-empty-project": async (page) => {
    await openSeeded(page);
    await page.keyboard.press("Control+Shift+N");
    const dialog = page.getByRole("dialog", { name: "New project" });
    await dialog.getByLabel("Project name").fill("Staging");
    await dialog.getByRole("button", { name: "Create project" }).click();
    await expect(heading(page, "Staging")).toBeVisible();
  },
  "search-narrowed": async (page) => {
    await openSeeded(page);
    await page.getByRole("searchbox", { name: "Search key names in this project" }).fill("a");
    await expect(page.getByText(/^2 of 3 keys match/)).toBeVisible();
  },
  "add-key": async (page) => {
    await openSeeded(page);
    const form = await openAddForm(page);
    await form.getByLabel("Key name", { exact: true }).fill("STORAGE_BUCKET");
    await form.getByLabel("Value", { exact: true }).fill("fake-token-value-0009");
  },
  "edit-key": async (page) => {
    await openSeeded(page);
    await (await rowAction(page, "DATABASE_URL", "Edit")).click();
    await expect(page.getByLabel("New value for DATABASE_URL")).toBeFocused();
  },
  "row-menu": async (page) => {
    await openSeeded(page);
    await rowAction(page, "API_TOKEN", "Delete");
  },
  "delete-confirm": async (page) => {
    await openSeeded(page);
    await (await rowAction(page, "API_TOKEN", "Delete")).click();
    await expect(page.getByRole("dialog", { name: "Delete API_TOKEN?" })).toBeVisible();
  },
  settings: async (page) => {
    await openSeeded(page);
    await page.keyboard.press("Control+,");
    await expect(page.getByRole("dialog", { name: "Settings" })).toBeVisible();
  },
  generator: async (page) => {
    await openSeeded(page);
    await page.keyboard.press("Control+g");
    const dialog = page.getByRole("dialog", { name: "Password generator" });
    await expect(dialog.getByText(/^(Weak|Fair|Strong|Very strong) · \d+ bits$/)).toBeVisible();
  },
  palette: async (page) => {
    await openSeeded(page);
    await page.keyboard.press("Control+k");
    await expect(page.getByRole("combobox", { name: "Type a command" })).toBeFocused();
  },
  "recovery-key": async (page) => {
    await openPage(page);
    await page.getByLabel("Master password", { exact: true }).fill(MASTER);
    await page.getByLabel("Confirm master password").fill(MASTER);
    await page.getByRole("button", { name: "Create vault" }).click();
    await expect(page.getByRole("dialog", { name: "Save your recovery key" })).toBeVisible();
  },
  // The project sheet that replaces the sidebar below 760 px; skipped at wide sizes below.
  "narrow-nav": async (page) => {
    await openSeeded(page);
    await page.getByRole("button", { name: "Projects and tools" }).click();
    await expect(page.getByRole("navigation", { name: "Projects" })).toBeVisible();
  },
};

for (const scheme of SCHEMES) {
  for (const [width, height] of SIZES) {
    for (const [name, reach] of Object.entries(SCREENS)) {
      test(`screen ${name} ${width}x${height} ${scheme}`, async ({ page, browserName }) => {
        test.skip(browserName !== "chromium", "One engine is enough to look at.");
        test.skip(name === "narrow-nav" && width >= 760, "A wide window shows the sidebar.");
        await page.setViewportSize({ width, height });
        await page.emulateMedia({ colorScheme: scheme });
        await reach(page);
        // Dialogs fade in; take the settled frame.
        await page.evaluate(() =>
          Promise.all(document.getAnimations().map((a) => a.finished.catch(() => undefined))),
        );
        await page.screenshot({
          path: `${DIR}${name}-${width}x${height}-${scheme}.png`,
          fullPage: false,
        });
      });
    }
  }
}
