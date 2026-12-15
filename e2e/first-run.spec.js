import { expect, test } from "@playwright/test";
import { confirmRecoveryKey, MASTER, openPage } from "./harness.js";

const createHeading = (page) => page.getByRole("heading", { level: 1, name: "Create your vault" });
const emptySheet = (page) => page.getByRole("heading", { name: "No keys in default yet" });

test("create a vault without a recovery key using only the keyboard", async ({ page }) => {
  await openPage(page);
  await expect(createHeading(page)).toBeVisible();
  await expect(page.getByLabel("Master password", { exact: true })).toBeFocused();

  await page.keyboard.type(MASTER);
  await page.keyboard.press("Tab");
  await expect(page.getByLabel("Confirm master password")).toBeFocused();
  await page.keyboard.type(MASTER);

  // One Tab stop for the whole radio group; the arrow key picks inside it.
  await page.keyboard.press("Tab");
  await expect(page.getByRole("radio", { name: /^Recovery key/ })).toBeFocused();
  await page.keyboard.press("ArrowDown");
  await expect(page.getByRole("radio", { name: /^No recovery/ })).toBeChecked();

  await page.keyboard.press("Tab");
  await expect(page.getByRole("button", { name: "Create vault" })).toBeFocused();
  await page.keyboard.press("Enter");

  await expect(emptySheet(page)).toBeVisible();
  await expect(page.getByRole("dialog")).toHaveCount(0);
  expect(await page.evaluate(() => window.__fake.recovery)).toBe(false);
});

test("a password under 15 characters shows the error and creates nothing", async ({ page }) => {
  await openPage(page);
  await page.getByLabel("Master password", { exact: true }).fill("only12chars!");
  await page.getByLabel("Confirm master password").fill("only12chars!");
  await page.getByRole("button", { name: "Create vault" }).click();

  await expect(page.getByText("Use at least 15 characters.", { exact: true })).toBeVisible();
  await expect(createHeading(page)).toBeVisible();
  expect(await page.evaluate(() => window.__fake.exists)).toBe(false);
});

test("two different passwords are rejected", async ({ page }) => {
  await openPage(page);
  await page.getByLabel("Master password", { exact: true }).fill(MASTER);
  await page.getByLabel("Confirm master password").fill(`${MASTER}x`);
  await page.getByRole("button", { name: "Create vault" }).click();

  await expect(page.getByText("The two passwords do not match.")).toBeVisible();
  expect(await page.evaluate(() => window.__fake.exists)).toBe(false);
});

test("recovery key is shown and the type-back check gates it", async ({ page }) => {
  await openPage(page);
  await page.getByLabel("Master password", { exact: true }).fill(MASTER);
  await page.getByLabel("Confirm master password").fill(MASTER);
  await expect(page.getByRole("radio", { name: /^Recovery key/ })).toBeChecked();
  await page.getByRole("button", { name: "Create vault" }).click();

  const dialog = page.getByRole("dialog", { name: "Save your recovery key" });
  await expect(dialog).toBeVisible();
  // The fake key is 13 groups of four; its first group appears twice, its last once.
  await expect(dialog.getByText("ABCD", { exact: true })).toHaveCount(2);
  await expect(dialog.getByText("TVW0", { exact: true })).toBeVisible();

  const typed = dialog.getByLabel("Type the key back to confirm you saved it");
  await expect(typed).toBeFocused();
  await typed.fill("AAAA-BBBB-CCCC");
  await dialog.getByRole("button", { name: "I have saved it" }).click();
  await expect(dialog.getByText("That does not match the key shown above.")).toBeVisible();
  await expect(dialog).toBeVisible();

  // The step is required: Escape does not skip it.
  await page.keyboard.press("Escape");
  await expect(dialog).toBeVisible();

  await confirmRecoveryKey(page);
  await expect(emptySheet(page)).toBeVisible();
  expect(await page.evaluate(() => window.__fake.recovery)).toBe(true);
});

test("an older backup kept aside by create is named in the status bar", async ({ page }) => {
  await openPage(page);
  await page.evaluate(() => {
    window.__fake.keptBackup = "vault.salted.bak.orphan-1765000000";
  });
  await page.getByLabel("Master password", { exact: true }).fill(MASTER);
  await page.getByLabel("Confirm master password").fill(MASTER);
  await page.getByRole("radio", { name: /^No recovery/ }).check();
  await page.getByRole("button", { name: "Create vault" }).click();

  await expect(emptySheet(page)).toBeVisible();
  await expect(
    page
      .getByRole("status")
      .filter({ hasText: "An older backup was kept as vault.salted.bak.orphan-1765000000" }),
  ).toHaveText(
    "An older backup was kept as vault.salted.bak.orphan-1765000000 in Salted's folder.",
  );
});
