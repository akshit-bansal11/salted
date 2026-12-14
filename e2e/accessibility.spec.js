import AxeBuilder from "@axe-core/playwright";
import { expect, test } from "@playwright/test";
import { MASTER, openAddForm, openPage, openVault, rowAction } from "./harness.js";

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

// Every screen is scanned in both colour schemes: the dark palette has its own contrast.
for (const scheme of /** @type {const} */ (["light", "dark"])) {
  test.describe(`${scheme} scheme`, () => {
    test.use({ colorScheme: scheme });

    test("create screen has no accessibility violations", async ({ page }) => {
      await openPage(page);
      await expect(
        page.getByRole("heading", { level: 1, name: "Create your vault" }),
      ).toBeVisible();
      await expectNoViolations(page);
    });

    test("unlock screen has no accessibility violations", async ({ page }) => {
      await openPage(page, {});
      await expect(
        page.getByRole("heading", { level: 1, name: "Unlock your vault" }),
      ).toBeVisible();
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

    test("vault sheet with a deleted key waiting to be undone has no violations", async ({
      page,
    }) => {
      await openVault(page);
      await (await rowAction(page, "API_TOKEN", "Delete")).click();
      await page
        .getByRole("dialog", { name: "Delete API_TOKEN?" })
        .getByRole("button", { name: "Delete API_TOKEN" })
        .click();
      await expect(page.getByRole("button", { name: "Undo" })).toBeVisible();
      await expectNoViolations(page);
    });

    test("generator dialog has no accessibility violations", async ({ page }) => {
      await openVault(page);
      await page.getByRole("button", { name: "Password generator", exact: true }).click();
      const dialog = page.getByRole("dialog", { name: "Password generator" });
      await expect(dialog.getByText(/^(Weak|Fair|Strong|Very strong) · \d+ bits$/)).toBeVisible();
      await expectNoViolations(page);
    });

    test("settings dialog has no accessibility violations", async ({ page }) => {
      await openVault(page);
      await page.getByRole("button", { name: "Settings", exact: true }).click();
      await expect(page.getByRole("dialog", { name: "Settings" })).toBeVisible();
      await expectNoViolations(page);
    });

    test("shortcuts dialog has no accessibility violations", async ({ page }) => {
      await openVault(page);
      await page.keyboard.press("F1");
      await expect(page.getByRole("dialog", { name: "Keyboard shortcuts" })).toBeVisible();
      await expectNoViolations(page);
    });

    test("command palette has no accessibility violations", async ({ page }) => {
      await openVault(page);
      await page.keyboard.press("Control+k");
      await expect(page.getByRole("combobox", { name: "Type a command" })).toBeFocused();
      await expectNoViolations(page);
      // The list with nothing in it: the message sits outside the listbox.
      await page.getByRole("combobox", { name: "Type a command" }).fill("zzzz");
      await expect(page.getByText("No command matches.")).toBeVisible();
      await expectNoViolations(page);
    });

    test("add dialog has no accessibility violations", async ({ page }) => {
      await openVault(page);
      await openAddForm(page);
      await expectNoViolations(page);
    });

    test("recovery key dialog has no accessibility violations", async ({ page }) => {
      await openPage(page);
      await page.getByLabel("Master password", { exact: true }).fill(MASTER);
      await page.getByLabel("Confirm master password").fill(MASTER);
      await page.getByRole("button", { name: "Create vault" }).click();
      await expect(page.getByRole("dialog", { name: "Save your recovery key" })).toBeVisible();
      await expectNoViolations(page);
    });

    test("confirm dialog has no accessibility violations", async ({ page }) => {
      await openVault(page);
      await (await rowAction(page, "API_TOKEN", "Delete")).click();
      await expect(page.getByRole("dialog", { name: "Delete API_TOKEN?" })).toBeVisible();
      await expectNoViolations(page);
    });
  });
}
