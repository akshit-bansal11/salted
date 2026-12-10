import { expect, test } from "@playwright/test";
import { MASTER, openVault } from "./harness.js";

const SECRET = "alpha-secret-1";

async function emit(page, event, payload) {
  await page.evaluate(([name, data]) => window.__fake.emit(name, data), [event, payload]);
}

test("an idle lock returns to the unlock screen and drops a revealed value", async ({ page }) => {
  await openVault(page);
  await page.getByRole("button", { name: "Show value of API_TOKEN" }).click();
  await expect(page.getByText(SECRET)).toBeVisible();

  await emit(page, "vault-locked", "idle");

  await expect(page.getByRole("heading", { level: 1, name: "Unlock your vault" })).toBeVisible();
  await expect(page.getByText("Locked after 5 minutes without activity.")).toBeVisible();
  await expect(page.getByText(SECRET)).toHaveCount(0);
  await expect(page.getByRole("row")).toHaveCount(0);
  expect(await page.evaluate(() => window.__fake.unlocked)).toBe(false);
});

test("an idle lock closes an open dialog", async ({ page }) => {
  await openVault(page);
  await page.getByRole("button", { name: "Settings", exact: true }).click();
  await expect(page.getByRole("dialog", { name: "Settings" })).toBeVisible();

  await emit(page, "vault-locked", "idle");

  await expect(page.getByRole("heading", { level: 1, name: "Unlock your vault" })).toBeVisible();
  await expect(page.getByRole("dialog")).toHaveCount(0);
});

test("the vault can be unlocked again after an idle lock", async ({ page }) => {
  await openVault(page);
  await emit(page, "vault-locked", "idle");
  await expect(page.getByRole("heading", { level: 1, name: "Unlock your vault" })).toBeVisible();

  await page.getByLabel("Master password").fill(MASTER);
  await page.getByRole("button", { name: "Unlock" }).click();
  await expect(page.getByRole("row", { name: /API_TOKEN/ })).toBeVisible();
  await expect(page.getByText(SECRET)).toHaveCount(0);
});

test("a stale lock explains why", async ({ page }) => {
  await openVault(page);
  await emit(page, "vault-locked", "stale");
  await expect(page.getByText("Another copy of Salted changed the vault")).toBeVisible();
});

test("a missing vault file leads to the create screen with a message", async ({ page }) => {
  await openVault(page);
  await page.evaluate(() => {
    window.__fake.exists = false;
  });
  await emit(page, "vault-locked", "missing");
  await expect(page.getByRole("heading", { level: 1, name: "Create your vault" })).toBeVisible();
  await expect(page.getByText("The vault file is gone.")).toBeVisible();
});

test("a vault-error event is announced", async ({ page }) => {
  await openVault(page);
  await emit(page, "vault-error", "The vault file could not be written.");
  await expect(page.getByText("The vault file could not be written.")).toBeVisible();
});

test("a vault-changed event updates the table", async ({ page }) => {
  await openVault(page);
  await emit(page, "vault-changed", {
    rows: [{ project: "default", key: "FROM_ANOTHER_WINDOW", updated: 1_700_000_000 }],
    projects: [{ name: "default", count: 1 }],
    hasRecovery: false,
    saved: null,
    notes: [],
  });
  await expect(page.getByRole("row", { name: /FROM_ANOTHER_WINDOW/ })).toBeVisible();
  await expect(page.getByRole("row", { name: /API_TOKEN/ })).toHaveCount(0);
});
