import { expect, test } from "@playwright/test";
import { openVault, rowAction, unlock } from "./harness.js";

const DIALOG_SHORTCUTS = [
  ["Control+g", "Password generator"],
  ["Control+k", "Command palette"],
  ["Control+,", "Settings"],
  ["Control+Shift+N", "New project"],
  ["F1", "Keyboard shortcuts"],
  ["?", "Keyboard shortcuts"],
];

const heading = (page, name) => page.getByRole("heading", { level: 1, name });
const row = (page, key) => page.getByRole("row", { name: new RegExp(key) });
const SEARCH = "Search key names in this project";
const searchBox = (page) => page.getByRole("searchbox", { name: SEARCH });
const clipboard = (page) => page.evaluate(() => window.__fake.clipboard);

for (const [keys, title] of DIALOG_SHORTCUTS) {
  test(`${keys} opens ${title}`, async ({ page }) => {
    await openVault(page);
    await page.keyboard.press(keys);
    const dialog = page.getByRole("dialog", { name: title });
    await expect(dialog).toBeVisible();
    await page.keyboard.press("Escape");
    await expect(dialog).toBeHidden();
  });
}

test("Ctrl+L locks the vault", async ({ page }) => {
  await openVault(page);
  await page.keyboard.press("Control+l");
  await expect(heading(page, "Unlock your vault")).toBeVisible();
  expect(await page.evaluate(() => window.__fake.unlocked)).toBe(false);
});

test("Ctrl+N goes to the new key name", async ({ page }) => {
  await openVault(page);
  await page.keyboard.press("Control+n");
  await expect(page.getByLabel("Key name", { exact: true })).toBeFocused();
});

test("Ctrl+F goes to search", async ({ page }) => {
  await openVault(page);
  await page.keyboard.press("Control+f");
  await expect(searchBox(page)).toBeFocused();
});

test("a slash goes to search when no field has focus", async ({ page }) => {
  await openVault(page);
  await heading(page, "default").focus();
  await page.keyboard.press("/");
  await expect(searchBox(page)).toBeFocused();
});

test("typing a slash in a field does not jump to search", async ({ page }) => {
  await openVault(page);
  // The row's edit field sits on the sheet, where the slash shortcut is live.
  await (await rowAction(page, "API_TOKEN", "Edit")).click();
  const name = page.getByLabel("New value for API_TOKEN");
  await name.fill("");
  await page.keyboard.type("a/b");
  await expect(name).toHaveValue("a/b");
  await expect(name).toBeFocused();
});

test("project shortcuts switch the project", async ({ page }) => {
  await openVault(page);
  await page.keyboard.press("Control+2");
  await expect(heading(page, "Work")).toBeVisible();
  await page.keyboard.press("Control+1");
  await expect(heading(page, "default")).toBeVisible();
  await page.keyboard.press("Control+PageDown");
  await expect(heading(page, "Work")).toBeVisible();
  await page.keyboard.press("Control+PageUp");
  await expect(heading(page, "default")).toBeVisible();
});

test("the palette runs a command from its list", async ({ page }) => {
  await openVault(page);
  await page.keyboard.press("Control+k");
  const input = page.getByRole("combobox", { name: "Type a command" });
  await expect(input).toBeFocused();
  await input.fill("lock");
  await page.keyboard.press("Enter");
  await expect(heading(page, "Unlock your vault")).toBeVisible();
});

test("the palette switches project", async ({ page }) => {
  await openVault(page);
  await page.keyboard.press("Control+k");
  await page.getByRole("combobox", { name: "Type a command" }).fill("Switch to project Work");
  await page.keyboard.press("Enter");
  await expect(heading(page, "Work")).toBeVisible();
});

test("arrow keys move between keys; Enter and Escape show and hide a value", async ({ page }) => {
  await openVault(page);
  await page.keyboard.press("Control+f");
  await page.keyboard.press("ArrowDown");
  await expect(row(page, "API_TOKEN")).toBeFocused();
  await page.keyboard.press("ArrowDown");
  await expect(row(page, "DB_PASSWORD")).toBeFocused();
  await page.keyboard.press("Home");
  await expect(row(page, "API_TOKEN")).toBeFocused();
  await page.keyboard.press("End");
  await expect(row(page, "DB_PASSWORD")).toBeFocused();
  await page.keyboard.press("Home");

  await page.keyboard.press("Enter");
  await expect(page.getByText("alpha-secret-1")).toBeVisible();
  await page.keyboard.press("Enter");
  await expect(page.getByText("alpha-secret-1")).toHaveCount(0);

  await page.keyboard.press("Enter");
  await expect(page.getByText("alpha-secret-1")).toBeVisible();
  await page.keyboard.press("Escape");
  await expect(page.getByText("alpha-secret-1")).toHaveCount(0);
  await expect(searchBox(page)).toBeFocused();
});

test("Ctrl+C copies the value and Ctrl+Shift+C the key name", async ({ page }) => {
  await openVault(page);
  await page.keyboard.press("Control+f");
  await page.keyboard.press("ArrowDown");
  await expect(row(page, "API_TOKEN")).toBeFocused();

  await page.keyboard.press("Control+c");
  await expect.poll(() => clipboard(page)).toBe("alpha-secret-1");
  await page.keyboard.press("Control+Shift+C");
  await expect.poll(() => clipboard(page)).toBe("API_TOKEN");
});

test("F2 edits a key and Escape cancels the edit", async ({ page }) => {
  await openVault(page);
  await page.keyboard.press("Control+f");
  await page.keyboard.press("ArrowDown");
  await page.keyboard.press("F2");
  const input = page.getByLabel("New value for API_TOKEN");
  await expect(input).toBeFocused();
  await page.keyboard.press("Escape");
  await expect(input).toHaveCount(0);
  await expect(row(page, "API_TOKEN")).toBeFocused();
});

test("Delete asks first and Escape keeps the key", async ({ page }) => {
  await openVault(page);
  await page.keyboard.press("Control+f");
  await page.keyboard.press("ArrowDown");
  await page.keyboard.press("Delete");
  const dialog = page.getByRole("dialog", { name: "Delete API_TOKEN?" });
  await expect(dialog).toBeVisible();
  await page.keyboard.press("Escape");
  await expect(dialog).toBeHidden();
  await expect(row(page, "API_TOKEN")).toBeFocused();
});

test("only the lock shortcut works while a dialog is open", async ({ page }) => {
  await openVault(page);
  await page.keyboard.press("Control+g");
  await expect(page.getByRole("dialog", { name: "Password generator" })).toBeVisible();
  await page.keyboard.press("Control+l");
  await expect(page.getByRole("dialog")).toHaveCount(0);
  await expect(page.getByRole("heading", { level: 1, name: "Unlock your vault" })).toBeVisible();
  expect(await page.evaluate(() => window.__fake.calls.includes("lock"))).toBe(true);
});

test("single-key shortcuts can be switched off in Settings and stay off", async ({ page }) => {
  await openVault(page);
  await page.keyboard.press("Control+,");
  const settings = page.getByRole("dialog", { name: "Settings" });
  const box = settings.getByRole("checkbox", { name: "Single-key shortcuts (/ and ?)" });
  await expect(box).toBeChecked();
  await box.uncheck();
  expect(await page.evaluate(() => localStorage.getItem("salted.singleKeyShortcuts"))).toBe("off");
  await page.keyboard.press("Escape");
  await expect(settings).toBeHidden();

  const nothingHappens = async () => {
    await heading(page, "default").focus();
    await page.keyboard.press("/");
    await expect(searchBox(page)).not.toBeFocused();
    await page.keyboard.press("?");
    await expect(page.getByRole("dialog")).toHaveCount(0);
  };
  await nothingHappens();
  // Shortcuts that need Ctrl or Cmd, and F1, still work; the list no longer shows / and ?.
  await page.keyboard.press("Control+f");
  await expect(searchBox(page)).toBeFocused();
  await page.keyboard.press("F1");
  const shortcuts = page.getByRole("dialog", { name: "Keyboard shortcuts" });
  await expect(shortcuts).toBeVisible();
  await expect(shortcuts.getByText("/", { exact: true })).toHaveCount(0);
  await expect(shortcuts.getByText("?", { exact: true })).toHaveCount(0);
  await page.keyboard.press("Escape");

  // The choice is kept for the next start of the app.
  await page.reload();
  await unlock(page);
  await nothingHappens();

  // And it can be turned back on.
  await page.keyboard.press("Control+,");
  await page
    .getByRole("dialog", { name: "Settings" })
    .getByRole("checkbox", { name: "Single-key shortcuts (/ and ?)" })
    .check();
  await page.keyboard.press("Escape");
  await expect(page.getByRole("dialog")).toHaveCount(0);
  await heading(page, "default").focus();
  await page.keyboard.press("/");
  await expect(searchBox(page)).toBeFocused();
});

test("going back to a project restores its search", async ({ page }) => {
  await openVault(page);
  await searchBox(page).fill("API");
  await page.keyboard.press("Control+2");
  await expect(heading(page, "Work")).toBeVisible();
  await expect(searchBox(page)).toHaveValue("");
  await page.keyboard.press("Control+1");
  await expect(heading(page, "default")).toBeVisible();
  await expect(searchBox(page)).toHaveValue("API");
});
