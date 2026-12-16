import { expect, test } from "@playwright/test";
import { openPage, openVault } from "./harness.js";

// The app's smallest window (tauri.conf.json).
test.use({ viewport: { width: 640, height: 480 } });

/** @param {import("@playwright/test").Page} page */
async function expectNoSideScroll(page) {
  const widths = await page.evaluate(() => ({
    content: document.documentElement.scrollWidth,
    window: window.innerWidth,
  }));
  expect(widths.content).toBeLessThanOrEqual(widths.window);
}

test("create screen fits a 640 px window", async ({ page }) => {
  await openPage(page);
  await expect(page.getByRole("heading", { level: 1, name: "Create your vault" })).toBeVisible();
  await expectNoSideScroll(page);
});

test("unlock screen fits a 640 px window", async ({ page }) => {
  await openPage(page, {});
  await expect(page.getByRole("heading", { level: 1, name: "Unlock your vault" })).toBeVisible();
  await expectNoSideScroll(page);
});

test("vault sheet fits a 640 px window", async ({ page }) => {
  await openVault(page);
  await expect(page.getByRole("row", { name: /API_TOKEN/ })).toBeVisible();
  await expectNoSideScroll(page);
});

test.describe("beside the sidebar at 800 px", () => {
  test.use({ viewport: { width: 800, height: 600 } });

  test("the Updated column gives way to the date under the key name", async ({ page }) => {
    await openVault(page);
    await expect(page.getByRole("columnheader", { name: "Updated" })).toBeHidden();
    await expect(page.locator(".when-inline").first()).toBeVisible();
    await expectNoSideScroll(page);
  });
});

test("vault sheet fits with a long value revealed", async ({ page }) => {
  const long = "x".repeat(200);
  await openVault(page, { rows: [["default", "LONG_VALUE", long]] });
  await page.getByRole("button", { name: "Show value of LONG_VALUE" }).click();
  await expect(page.getByText(long)).toBeVisible();
  await expectNoSideScroll(page);
});
