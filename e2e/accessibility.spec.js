import AxeBuilder from "@axe-core/playwright";
import { expect, test } from "@playwright/test";
import { openPage, openVault } from "./harness.js";

/** @param {import("@playwright/test").Page} page */
async function expectNoViolations(page) {
  // Scan the settled screen: dialogs fade in from opacity 0, and mid-fade colours are not real.
  // A cancelled animation rejects `finished`; it is no longer running either way.
  await page.evaluate(() =>
    Promise.all(document.getAnimations().map((a) => a.finished.catch(() => undefined))),
  );
  const { violations } = await new AxeBuilder({ page }).analyze();
  expect(violations).toEqual([]);
}

test("create screen has no accessibility violations", async ({ page }) => {
  await openPage(page);
  await expect(page.getByRole("heading", { level: 1, name: "Create your vault" })).toBeVisible();
  await expectNoViolations(page);
});

test("unlock screen has no accessibility violations", async ({ page }) => {
  await openPage(page, {});
  await expect(page.getByRole("heading", { level: 1, name: "Unlock your vault" })).toBeVisible();
  await expectNoViolations(page);
});

test("vault sheet with keys has no accessibility violations", async ({ page }) => {
  await openVault(page);
  await expect(page.getByRole("row", { name: /API_TOKEN/ })).toBeVisible();
  await expectNoViolations(page);
});

test("vault sheet with a revealed value has no accessibility violations", async ({ page }) => {
  await openVault(page);
  await page.getByRole("button", { name: "Show value of API_TOKEN" }).click();
  await expect(page.getByText("alpha-secret-1")).toBeVisible();
  await expectNoViolations(page);
});

test("empty vault sheet has no accessibility violations", async ({ page }) => {
  await openVault(page, { rows: [] });
  await expect(page.getByRole("heading", { name: "No keys in default yet" })).toBeVisible();
  await expectNoViolations(page);
});

test("generator dialog has no accessibility violations", async ({ page }) => {
  await openVault(page);
  await page.getByRole("button", { name: "Password generator", exact: true }).click();
  const dialog = page.getByRole("dialog", { name: "Password generator" });
  await expect(dialog.getByText(/ · \d+ bits$/)).toBeVisible();
  await expectNoViolations(page);
});

test("settings dialog has no accessibility violations", async ({ page }) => {
  await openVault(page);
  await page.getByRole("button", { name: "Settings", exact: true }).click();
  await expect(page.getByRole("dialog", { name: "Settings" })).toBeVisible();
  await expectNoViolations(page);
});
