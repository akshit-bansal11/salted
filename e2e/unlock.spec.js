import { expect, test } from "@playwright/test";
import { confirmRecoveryKey, MASTER, openPage, RECOVERY, unlock } from "./harness.js";

const unlockHeading = (page) => page.getByRole("heading", { level: 1, name: "Unlock your vault" });

test("a wrong password shows the message and stays locked", async ({ page }) => {
  await openPage(page, {});
  await expect(unlockHeading(page)).toBeVisible();
  await page.getByLabel("Master password").fill("not the right password");
  await page.getByRole("button", { name: "Unlock" }).click();

  await expect(page.getByText("That password is not right. Wait 1 s to try again.")).toBeVisible();
  await expect(unlockHeading(page)).toBeVisible();
  // The field is cleared only when the vault opens, so a typo can be fixed, not retyped.
  await expect(page.getByLabel("Master password")).toBeFocused();
  await expect(page.getByLabel("Master password")).toHaveValue("not the right password");
});

test("an empty password asks for one", async ({ page }) => {
  await openPage(page, {});
  await page.getByRole("button", { name: "Unlock" }).click();
  await expect(page.getByText("Enter your master password.")).toBeVisible();
});

test("the right password opens the vault", async ({ page }) => {
  await openPage(page, {});
  await unlock(page);
  await expect(page.getByRole("row", { name: /API_TOKEN/ })).toBeVisible();
  await expect(unlockHeading(page)).toBeHidden();
});

test("a wrong recovery key is refused; the right one opens the vault", async ({ page }) => {
  await openPage(page, { recovery: true });
  await page.getByRole("button", { name: "Forgot it? Use the recovery key" }).click();
  const heading = page.getByRole("heading", { level: 1, name: "Use your recovery key" });
  await expect(heading).toBeVisible();

  const newPassword = "a brand new master password";
  const fill = async (key) => {
    await page.getByLabel("Recovery key", { exact: true }).fill(key);
    await page.getByLabel("New master password", { exact: true }).fill(newPassword);
    await page.getByLabel("Confirm new master password").fill(newPassword);
    await page.getByRole("button", { name: "Recover vault" }).click();
  };

  await fill("AAAA-BBBB-CCCC-DDDD");
  await expect(page.getByText("That recovery key does not open this vault.")).toBeVisible();

  await fill(RECOVERY.toLowerCase().replaceAll("-", " "));
  // Recovery hands out a fresh key that must be typed back.
  await confirmRecoveryKey(page);
  await expect(page.getByRole("heading", { level: 1, name: "default" })).toBeVisible();
  expect(await page.evaluate(() => window.__fake.master)).toBe(newPassword);
});

test("back from the recovery screen returns to unlock", async ({ page }) => {
  await openPage(page, {});
  await page.getByRole("button", { name: "Forgot it? Use the recovery key" }).click();
  await page.getByRole("button", { name: "Back to unlock" }).click();
  await expect(unlockHeading(page)).toBeVisible();
  await page.getByLabel("Master password").fill(MASTER);
  await page.getByRole("button", { name: "Unlock" }).click();
  await expect(page.getByRole("heading", { level: 1, name: "default" })).toBeVisible();
});

test("unlocking an older vault with a recovery key shows the upgrade notice and a new key", async ({
  page,
}) => {
  await openPage(page, { recovery: true });
  await page.evaluate(() => {
    window.__fake.legacy = true;
  });
  await page.getByLabel("Master password").fill(MASTER);
  await page.getByRole("button", { name: "Unlock" }).click();

  const dialog = page.getByRole("dialog", { name: "Save your recovery key" });
  await expect(
    dialog.getByText(
      "Salted moved your vault to stronger encryption (AES-256-GCM). Your old recovery key no longer works. Here is your new one.",
    ),
  ).toBeVisible();
  await expect(
    dialog.getByText("Backups you exported before this still open with your old recovery key"),
  ).toBeVisible();
  await confirmRecoveryKey(page);
  await expect(page.getByRole("heading", { level: 1, name: "default" })).toBeVisible();
});

test("the upgrade notice names an old Saltcellar folder, and typing the key back confirms it", async ({
  page,
}) => {
  await openPage(page, { recovery: true });
  await page.evaluate(() => {
    window.__fake.legacy = true;
    window.__fake.migratedFrom = "/home/me/.local/share/saltcellar/vault.saltcellar";
  });
  await page.getByLabel("Master password").fill(MASTER);
  await page.getByRole("button", { name: "Unlock" }).click();

  const dialog = page.getByRole("dialog", { name: "Save your recovery key" });
  await expect(
    dialog.getByText(
      "Your old Saltcellar folder at /home/me/.local/share/saltcellar still opens with the old recovery key; delete it once you have checked your keys.",
    ),
  ).toBeVisible();
  expect(await page.evaluate(() => window.__fake.unconfirmed)).toBe(true);
  await confirmRecoveryKey(page);
  await expect(page.getByRole("heading", { level: 1, name: "default" })).toBeVisible();
  await expect.poll(() => page.evaluate(() => window.__fake.unconfirmed)).toBe(false);
});

test("a recovery key never confirmed asks for a new recovery key at the next unlock", async ({
  page,
}) => {
  await openPage(page, { recovery: true });
  await page.evaluate(() => {
    window.__fake.unconfirmed = true;
  });
  await unlock(page);

  const dialog = page.getByRole("dialog", { name: "Replace recovery key" });
  await expect(
    dialog.getByText("Your recovery key was replaced and never confirmed. Make a new one now."),
  ).toBeVisible();
  await dialog.getByLabel("Master password").fill(MASTER);
  await dialog.getByRole("button", { name: "Create recovery key" }).click();
  await confirmRecoveryKey(page);
  await expect.poll(() => page.evaluate(() => window.__fake.unconfirmed)).toBe(false);
});

test("a recovery key made at setup shows no upgrade notice", async ({ page }) => {
  await openPage(page, { recovery: true });
  await unlock(page);
  await expect(page.getByText("Salted moved your vault to stronger encryption")).toBeHidden();
});
