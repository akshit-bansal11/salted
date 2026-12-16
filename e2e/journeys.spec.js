// Journeys through the screens the other files do not reach: Settings actions, restore, the
// lockout, the problem screen, the search's empty state, a row's menu and the narrow drawer.

import { expect, test } from "@playwright/test";
import { MASTER, openPage, openVault, skipTime } from "./harness.js";

const heading = (page, name) => page.getByRole("heading", { level: 1, name });
const SEARCH = "Search key names in this project";
const searchBox = (page) => page.getByRole("searchbox", { name: SEARCH });
const storedKeyCount = (page) => page.evaluate(() => window.__fake.rows.size);

/** @param {import("@playwright/test").Page} page */
async function openSettings(page) {
  await page.getByRole("button", { name: "Settings", exact: true }).click();
  const settings = page.getByRole("dialog", { name: "Settings" });
  await expect(settings).toBeVisible();
  return settings;
}

test("delete all keys asks for the master password and keeps what was typed on a mistake", async ({
  page,
}) => {
  await openVault(page);
  const settings = await openSettings(page);
  await settings.getByRole("button", { name: "Delete all keys…" }).click();
  const dialog = page.getByRole("dialog", { name: "Delete all keys" });
  await expect(dialog).toContainText("This deletes all 3 keys in 2 projects");
  const password = dialog.getByLabel("Master password");
  const submit = dialog.getByRole("button", { name: "Delete all keys" });

  await submit.click();
  await expect(dialog.getByText("Enter your master password.")).toBeVisible();
  await expect(password).toBeFocused();

  await password.fill("not the right password");
  await submit.click();
  await expect(dialog.getByText("That password is not right.")).toBeVisible();
  await expect(password).toHaveValue("not the right password");
  expect(await storedKeyCount(page)).toBe(3);

  await password.fill(MASTER);
  await submit.click();
  await expect(dialog).toBeHidden();
  await expect(page.getByText("Deleted all 3 keys.")).toBeVisible();
  expect(await storedKeyCount(page)).toBe(0);
  await page.keyboard.press("Escape");
  await expect(page.getByRole("heading", { name: "No keys in default yet" })).toBeVisible();
});

test("export a backup: the password is checked, then the file is saved", async ({ page }) => {
  await openVault(page);
  const settings = await openSettings(page);
  await settings.getByRole("button", { name: "Export backup…" }).click();
  const dialog = page.getByRole("dialog", { name: "Export a backup" });
  await dialog.getByLabel("Master password").fill("not the right password");
  await dialog.getByRole("button", { name: "Choose where to save" }).click();
  await expect(dialog.getByText("That password is not right.")).toBeVisible();

  await dialog.getByLabel("Master password").fill(MASTER);
  await dialog.getByRole("button", { name: "Choose where to save" }).click();
  await expect(dialog).toBeHidden();
  await expect(page.getByText("Backup saved to /fake/salted-backup.salted.")).toBeVisible();
});

test("restore from a backup: a wrong password keeps the dialog, the right one opens the vault", async ({
  page,
}) => {
  await openPage(page, undefined, {
    chosen: "/fake/old-backup.salted",
    backup: { master: MASTER },
  });
  await page.getByRole("button", { name: "Restore from a backup…" }).click();
  const dialog = page.getByRole("dialog", { name: "Restore from a backup" });
  await expect(dialog).toContainText("File: /fake/old-backup.salted");

  const password = dialog.getByLabel("Master password of the backup");
  await password.fill("not the right password");
  await dialog.getByRole("button", { name: "Restore", exact: true }).click();
  await expect(dialog.getByText("That password is not right.")).toBeVisible();
  await expect(password).toHaveValue("not the right password");

  await password.fill(MASTER);
  await dialog.getByRole("button", { name: "Restore", exact: true }).click();
  await expect(dialog).toBeHidden();
  await expect(heading(page, "default")).toBeVisible();
});

test("check a downloaded update: verified, then refused for want of a release key", async ({
  page,
}) => {
  await openVault(page);
  await page.evaluate(() => {
    window.__fake.verified = "salted-1.0.1-setup.exe";
  });
  const settings = await openSettings(page);
  await settings.getByRole("button", { name: "Check a downloaded update…" }).click();
  await expect(
    settings.getByText(
      "Verified. salted-1.0.1-setup.exe matches the signed SHA512SUMS.txt, and both signatures (Ed25519 and ML-DSA-87) are valid.",
    ),
  ).toBeVisible();

  await page.evaluate(() => {
    window.__fake.verified = null;
  });
  await settings.getByRole("button", { name: "Check a downloaded update…" }).click();
  await expect(
    settings.getByText(
      "This build of Salted has no release key yet, so it cannot check downloads.",
    ),
  ).toBeVisible();
});

test("a lockout shows a countdown and says when to try again", async ({ page }) => {
  await page.clock.install();
  await openPage(page, {}, { lockoutSecs: 30 });
  const line = page.getByText(/^Too many wrong attempts\. You can try again in \d+ s\.$/);
  await expect(line).toBeVisible();
  // A screen reader hears it once at the start and once at the end, not every second.
  const spoken = page.getByRole("status").filter({ hasText: /\bseconds\.$|again now\.$/ });
  await expect(spoken).toHaveText("Too many wrong attempts. You can try again in 30 seconds.");

  await skipTime(page, 10_000);
  await expect(line).toHaveText(/in (19|20|21) s\./);
  await skipTime(page, 25_000);
  await expect(spoken).toHaveText("You can try again now.");
  await expect(page.getByText("You can try again now.", { exact: true }).first()).toBeVisible();
});

test("the problem screen shows the message, offers help and recovers with Try again", async ({
  page,
}) => {
  await openPage(page, undefined, { problem: "The vault file could not be read." });
  await expect(heading(page, "Salted cannot open its data")).toBeVisible();
  await expect(
    page.getByRole("alert").filter({ hasText: "The vault file could not be read." }),
  ).toBeVisible();
  await expect(page.getByText("support@makeitsalted.com")).toBeVisible();

  await page.evaluate(() => {
    window.__fake.problem = "";
  });
  await page.getByRole("button", { name: "Try again" }).click();
  await expect(heading(page, "Create your vault")).toBeVisible();
});

test("a search with no match says so, and Clear search brings the keys back", async ({ page }) => {
  await openVault(page);
  await searchBox(page).fill("zzz");
  await expect(page.getByRole("heading", { name: "No key matches" })).toBeVisible();
  await expect(page.getByRole("row", { name: /API_TOKEN/ })).toHaveCount(0);

  await page.getByRole("button", { name: "Clear search" }).click();
  await expect(searchBox(page)).toHaveValue("");
  await expect(searchBox(page)).toBeFocused();
  await expect(page.getByRole("row", { name: /API_TOKEN/ })).toBeVisible();
});

test("Escape closes a row's menu and returns to its button", async ({ page }) => {
  await openVault(page);
  const more = page.getByRole("button", { name: "More actions for API_TOKEN" });
  await more.click();
  const edit = page.getByRole("button", { name: "Edit API_TOKEN" });
  await expect(edit).toBeVisible();
  await page.keyboard.press("Escape");
  await expect(edit).toBeHidden();
  await expect(more).toBeFocused();
  // The key is untouched.
  await expect(page.getByRole("row", { name: /API_TOKEN/ })).toBeVisible();
});

test.describe("the project sheet of a narrow window", () => {
  test.use({ viewport: { width: 640, height: 480 } });

  test("opens with focus inside, keeps the page behind it out of reach and closes on Escape", async ({
    page,
  }) => {
    await openVault(page);
    const menu = page.getByRole("button", { name: "Projects and tools" });
    const nav = page.getByRole("navigation", { name: "Projects" });
    const sheet = page.getByRole("dialog", { name: "Projects and tools" });
    await expect(menu).toHaveAttribute("aria-expanded", "false");

    await menu.click();
    await expect(menu).toHaveAttribute("aria-expanded", "true");
    await expect(nav.getByRole("button").first()).toBeFocused();
    await expect(sheet).toBeVisible();
    for (let i = 0; i < 14; i += 1) {
      await page.keyboard.press("Tab");
      const behind = await page.evaluate(
        () => !!document.activeElement?.closest("main, .topbar > :not(.menu-btn)"),
      );
      expect(behind).toBe(false);
    }

    await nav.getByRole("button").first().focus();
    await page.keyboard.press("Escape");
    await expect(menu).toHaveAttribute("aria-expanded", "false");
    await expect(menu).toBeFocused();
    await expect(sheet).toBeHidden();
  });

  test("choosing a project closes it, and a wide window never keeps it open", async ({ page }) => {
    await openVault(page);
    const menu = page.getByRole("button", { name: "Projects and tools" });
    await menu.click();
    const nav = page.getByRole("navigation", { name: "Projects" });
    const sheet = page.getByRole("dialog", { name: "Projects and tools" });
    await nav.getByRole("button", { name: /^Work/ }).click();
    await expect(heading(page, "Work")).toBeVisible();
    await expect(menu).toHaveAttribute("aria-expanded", "false");

    await menu.click();
    await expect(menu).toHaveAttribute("aria-expanded", "true");
    await page.setViewportSize({ width: 960, height: 700 });
    await expect(sheet).toBeHidden();
    await expect(page.getByRole("button", { name: "Add key", exact: true })).toBeEnabled();
  });
});
