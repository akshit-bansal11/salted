import { expect, test } from "@playwright/test";
import { enforceCsp, openAddForm, openVault, rowAction } from "./harness.js";

const ORIGIN = "http://127.0.0.1:4173/";
const SECRET = "alpha-secret-1";

test("the page makes no request outside its own origin", async ({ page }) => {
  const urls = [];
  const sockets = [];
  page.on("request", (request) => urls.push(request.url()));
  page.on("websocket", (socket) => sockets.push(socket.url()));

  await openVault(page);
  await page.getByRole("button", { name: "Show value of API_TOKEN" }).click();
  await page.getByRole("button", { name: "Copy value of API_TOKEN" }).click();
  await page.getByRole("button", { name: "Password generator", exact: true }).click();
  await expect(page.getByRole("dialog", { name: "Password generator" })).toBeVisible();
  await page.keyboard.press("Escape");
  await page.getByRole("button", { name: "Settings", exact: true }).click();
  await expect(page.getByRole("dialog", { name: "Settings" })).toBeVisible();
  await page.keyboard.press("Escape");
  await page.getByRole("button", { name: "Lock", exact: true }).click();
  await expect(page.getByRole("heading", { level: 1, name: "Unlock your vault" })).toBeVisible();

  expect(urls.length).toBeGreaterThan(0);
  expect(urls.filter((url) => !url.startsWith(ORIGIN))).toEqual([]);
  expect(sockets).toEqual([]);
});

test("the page runs under the shipped Content-Security-Policy without a violation", async ({
  page,
}) => {
  const violations = await enforceCsp(page);
  await openVault(page, { notes: [["Router", "admin password is on the sticker"]] });
  // Dialogs, the palette, the Notes view, a reveal, an edit and an undo: every kind of screen
  // that sets a style, builds an element or opens a popover.
  await page.getByRole("button", { name: "Show value of API_TOKEN" }).click();
  await expect(page.getByText(SECRET)).toBeVisible();
  await page.keyboard.press("Control+k");
  await expect(page.getByRole("combobox", { name: "Type a command" })).toBeFocused();
  await page.keyboard.press("Escape");
  await page.keyboard.press("Control+g");
  await expect(page.getByRole("dialog", { name: "Password generator" })).toBeVisible();
  await page.keyboard.press("Escape");
  await (await rowAction(page, "DB_PASSWORD", "Edit")).click();
  await page.getByRole("button", { name: "Cancel", exact: true }).click();
  await page.getByRole("button", { name: /^Notes\b/ }).click();
  await page
    .getByRole("list", { name: "Notes" })
    .getByRole("button", { name: /^Router/ })
    .click();
  await expect(page.getByLabel("Title", { exact: true })).toHaveValue("Router");
  await page.getByRole("button", { name: /^default\b/ }).click();
  await (await rowAction(page, "API_TOKEN", "Delete")).click();
  const sure = page.getByRole("dialog", { name: "Delete API_TOKEN?" });
  await sure.getByRole("button", { name: "Delete API_TOKEN" }).click();
  await page.getByRole("button", { name: "Undo" }).click();
  await expect(page.getByRole("row", { name: /API_TOKEN/ })).toBeVisible();

  expect(await violations()).toEqual([]);
});

test("after locking, no revealed, edited or typed secret is left in the page", async ({ page }) => {
  await openVault(page);
  // A value typed in the add dialog and abandoned with Escape.
  const form = await openAddForm(page);
  await form.getByLabel("Value", { exact: true }).fill("typed-but-unsaved");
  await page.keyboard.press("Escape");
  // Typed input is not thrown away without asking.
  const discard = page.getByRole("dialog", { name: "Discard what you typed?" });
  await discard.getByRole("button", { name: "Discard" }).click();
  await expect(form).toBeHidden();
  await (await rowAction(page, "DB_PASSWORD", "Edit")).click();
  await expect(page.getByLabel("New value for DB_PASSWORD")).toHaveValue("fake-db-value-0001");
  await page.getByRole("button", { name: "Show value of API_TOKEN" }).click();
  await expect(page.getByText(SECRET)).toBeVisible();

  await page.getByRole("button", { name: "Lock", exact: true }).click();
  await expect(page.getByRole("heading", { level: 1, name: "Unlock your vault" })).toBeVisible();

  await expect(page.locator("body")).not.toContainText(SECRET);
  const left = await page.evaluate(() => ({
    html: document.documentElement.outerHTML,
    inputs: [...document.querySelectorAll("input")].map((input) => input.value),
  }));
  for (const secret of [SECRET, "fake-db-value-0001", "typed-but-unsaved"]) {
    expect(left.html).not.toContain(secret);
    expect(left.inputs).not.toContain(secret);
  }
});
