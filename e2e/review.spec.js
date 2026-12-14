import { expect, test } from "@playwright/test";
import {
  MASTER,
  openAddForm,
  openVault,
  RECOVERY,
  rowAction,
  skipTime,
  UNDO_MS,
} from "./harness.js";

const unlockHeading = (page) => page.getByRole("heading", { level: 1, name: "Unlock your vault" });
/** Resolves once every command the fake was delaying has answered, as the lock overtook it. */
const answered = (page) =>
  expect.poll(() => page.evaluate(() => window.__fake.pending.size)).toBe(0);

test("a lock during a reveal leaves no secret behind", async ({ page }) => {
  await openVault(page);
  await page.evaluate(() => {
    window.__fake.delay.reveal = 400;
  });
  await page.getByRole("button", { name: "Show value of API_TOKEN" }).click();
  await page.keyboard.press("Control+l");
  await expect(unlockHeading(page)).toBeVisible();
  // The reveal answers after the lock.
  await answered(page);
  expect(await page.content()).not.toContain("alpha-secret-1");

  await page.evaluate(() => {
    window.__fake.delay.reveal = 0;
  });
  await page.getByLabel("Master password").fill(MASTER);
  await page.getByRole("button", { name: "Unlock" }).click();
  await expect(page.getByRole("heading", { level: 1, name: "default" })).toBeVisible();
  await expect(page.getByRole("button", { name: "Hide value of API_TOKEN" })).toHaveCount(0);
  await expect(page.getByText("alpha-secret-1")).toHaveCount(0);
});

test("a key issued as a lock lands is not shown; unlock asks again", async ({ page }) => {
  const next = "a brand new master password";
  await openVault(page, { recovery: true });
  await page.evaluate(() => {
    window.__fake.delay.change_master = 500;
  });
  await page.getByRole("button", { name: "Settings", exact: true }).click();
  await page.getByRole("button", { name: "Change master password…" }).click();
  const dialog = page.getByRole("dialog", { name: "Change master password" });
  await dialog.getByLabel("Current master password", { exact: true }).fill(MASTER);
  await dialog.getByLabel("New master password", { exact: true }).fill(next);
  await dialog.getByLabel("Confirm new master password", { exact: true }).fill(next);
  await dialog.getByRole("button", { name: "Change password" }).click();
  // The vault locks on its own (stale) while the call is in flight, the way Rust would.
  await page.evaluate(() => {
    window.__fake.unlocked = false;
    window.__fake.emit("vault-locked", "stale");
  });
  await expect(unlockHeading(page)).toBeVisible();
  await answered(page);
  await expect(page.getByRole("dialog")).toHaveCount(0);
  expect(await page.content()).not.toContain(RECOVERY.slice(0, 9));
  expect(await page.evaluate(() => window.__fake.calls.includes("confirm_recovery"))).toBe(false);

  await page.getByLabel("Master password").fill(next);
  await page.getByRole("button", { name: "Unlock" }).click();
  await expect(page.getByRole("dialog", { name: "Replace recovery key" })).toBeVisible();
});

test("adding api_token over API_TOKEN offers Replace and leaves one row", async ({ page }) => {
  await openVault(page);
  const form = await openAddForm(page);
  await form.getByLabel("Key name", { exact: true }).fill("api_token");
  await form.getByLabel("Value", { exact: true }).fill("replacement-value");
  await form.getByRole("button", { name: "Add key" }).click();
  const dialog = page.getByRole("dialog", { name: "Replace api_token?" });
  await dialog.getByRole("button", { name: "Replace api_token" }).click();
  await expect(dialog).toBeHidden();
  await expect(page.getByRole("row", { name: /api_token/i })).toHaveCount(1);
  expect(await page.evaluate(() => window.__fake.rows.size)).toBe(3);
});

test("a failed save shows its error in the dialog and keeps the value", async ({ page }) => {
  await openVault(page, { rows: [] });
  const form = await openAddForm(page);
  await page.evaluate(() => {
    window.__fake.fail.save = { message: "The disk is full." };
  });
  await form.getByLabel("Key name", { exact: true }).fill("KEEP_ME");
  await form.getByLabel("Value", { exact: true }).fill("value-to-keep");
  await form.getByRole("button", { name: "Add key" }).click();
  await expect(form.getByText("The disk is full.")).toBeVisible();
  await expect(form).toBeVisible();
  await expect(form.getByLabel("Value", { exact: true })).toHaveValue("value-to-keep");
});

test("a failed reveal, copy and delete each show an error in the status bar", async ({ page }) => {
  await page.clock.install();
  await openVault(page);
  // The only alert with text in it: the form error lines are empty here.
  const err = page.getByRole("alert").filter({ hasText: /\S/ });

  await page.evaluate(() => {
    window.__fake.fail.reveal = { message: "Reveal failed." };
    window.__fake.fail.copy = { message: "Copy failed." };
    window.__fake.fail.delete_key = { message: "Delete failed." };
  });
  await page.getByRole("button", { name: "Show value of API_TOKEN" }).click();
  await expect(err).toHaveText("Reveal failed.");

  await page.getByRole("button", { name: "Copy value of API_TOKEN" }).click();
  await expect(err).toHaveText("Copy failed.");

  await (await rowAction(page, "API_TOKEN", "Delete")).click();
  const sure = page.getByRole("dialog", { name: "Delete API_TOKEN?" });
  await sure.getByRole("button", { name: "Delete API_TOKEN" }).click();
  // The delete is sent when the time to undo is over; a failure puts the row back.
  await expect(page.getByRole("row", { name: /API_TOKEN/ })).toHaveCount(0);
  await skipTime(page, UNDO_MS);
  await expect(err).toHaveText("Delete failed.");
  await expect(page.getByRole("row", { name: /API_TOKEN/ })).toBeVisible();
  // An error stays until it is dismissed.
  await skipTime(page, 60_000);
  await expect(err).toHaveText("Delete failed.");
  await page.getByRole("button", { name: "Dismiss" }).click();
  await expect(err).toHaveCount(0);
});

test("a multi-line value is saved, revealed and copied exactly", async ({ page }) => {
  const value = "a\nb  c ";
  await openVault(page, { rows: [] });
  const form = await openAddForm(page);
  await form.getByLabel("Key name", { exact: true }).fill("MULTI");
  // Hidden, the field is a password input, which holds one line. Showing it gives a textarea.
  await expect(form.getByRole("textbox", { name: "Value", exact: true })).toHaveCount(0);
  await form.getByRole("button", { name: "Show the new value" }).click();
  await form.getByLabel("Value", { exact: true }).fill(value);
  await form.getByRole("button", { name: "Add key" }).click();
  await expect(form).toBeHidden();
  const saved = await page.evaluate(() => [...window.__fake.rows.values()][0]?.value);
  expect(saved).toBe(value);

  await page.getByRole("button", { name: "Show value of MULTI" }).click();
  const shown = page.getByRole("row", { name: /MULTI/ }).locator(".value");
  await expect(shown).toBeVisible();
  expect(await shown.evaluate((el) => el.textContent)).toBe(value);

  await page.getByRole("button", { name: "Copy value of MULTI" }).click();
  await expect.poll(() => page.evaluate(() => window.__fake.clipboard)).toBe(value);
});

test("a value with several lines is not put in the edit field until asked", async ({ page }) => {
  const value = "line one\nline two";
  await openVault(page, { rows: [["default", "MULTI", value]] });
  await (await rowAction(page, "MULTI", "Edit")).click();
  const field = page.getByLabel("New value for MULTI");
  await expect(field).toHaveValue("");
  await page.getByRole("button", { name: "Show current value" }).click();
  await expect(field).toHaveValue(value);
  await page.getByRole("button", { name: "Save", exact: true }).click();
  await expect(page.getByText("Saved MULTI.")).toBeVisible();
  const saved = await page.evaluate(() => [...window.__fake.rows.values()][0]?.value);
  expect(saved).toBe(value);
});

test("project names: Devanagari passes, bad characters and case twins do not", async ({ page }) => {
  await openVault(page, { rows: [] });
  const name = async (text) => {
    await page.keyboard.press("Control+Shift+N");
    const dialog = page.getByRole("dialog", { name: "New project" });
    await dialog.getByLabel("Project name").fill(text);
    await dialog.getByRole("button", { name: "Create project" }).click();
    return dialog;
  };

  const bad = await name("a=b");
  await expect(bad.getByText(/uses letters, digits/)).toBeVisible();
  await bad.getByRole("button", { name: "Cancel" }).click();

  const dupe = await name("DEFAULT");
  await expect(dupe.getByText(/already exists/)).toBeVisible();
  await dupe.getByRole("button", { name: "Cancel" }).click();

  const ok = await name("परियोजना");
  await expect(ok).toBeHidden();
  await expect(page.getByRole("heading", { level: 1, name: "परियोजना" })).toBeVisible();
});

test("a dialog cannot be closed while its request runs", async ({ page }) => {
  const next = "a brand new master password";
  await openVault(page);
  await page.evaluate(() => {
    window.__fake.delay.change_master = 600;
  });
  await page.getByRole("button", { name: "Settings", exact: true }).click();
  await page.getByRole("button", { name: "Change master password…" }).click();
  const dialog = page.getByRole("dialog", { name: "Change master password" });
  await dialog.getByLabel("Current master password", { exact: true }).fill(MASTER);
  await dialog.getByLabel("New master password", { exact: true }).fill(next);
  await dialog.getByLabel("Confirm new master password", { exact: true }).fill(next);
  await dialog.getByRole("button", { name: "Change password" }).click();
  await expect(dialog.getByRole("button", { name: "Cancel" })).toBeDisabled();
  await page.keyboard.press("Escape");
  await expect(dialog).toBeVisible();
  await expect(dialog).toBeHidden();
  await expect(page.getByText("Master password changed.")).toBeVisible();
});

test("Show current value keeps the newlines even after the eye toggle hid the field", async ({
  page,
}) => {
  const value = "line one\nline two";
  await openVault(page, { rows: [["default", "MULTI", value]] });
  await (await rowAction(page, "MULTI", "Edit")).click();
  await page.getByRole("button", { name: "Hide the value being edited" }).click();
  await page.getByRole("button", { name: "Show current value" }).click();
  await expect(page.getByLabel("New value for MULTI")).toHaveValue(value);
  await page.getByRole("button", { name: "Save", exact: true }).click();
  await expect(page.getByText("Saved MULTI.")).toBeVisible();
  const saved = await page.evaluate(() => [...window.__fake.rows.values()][0]?.value);
  expect(saved).toBe(value);
});

test("pasting several lines into the hidden field shows it and keeps every line", async ({
  page,
}) => {
  const pem = "-----BEGIN KEY-----\nabc\n-----END KEY-----";
  await openVault(page, { rows: [] });
  const form = await openAddForm(page);
  await form.getByLabel("Key name", { exact: true }).fill("PEM");
  await form.getByLabel("Value", { exact: true }).focus();
  await page.evaluate((text) => {
    const data = new DataTransfer();
    data.setData("text", text);
    document.activeElement?.dispatchEvent(
      new ClipboardEvent("paste", { clipboardData: data, bubbles: true, cancelable: true }),
    );
  }, pem);
  await expect(form.getByLabel("Value", { exact: true })).toHaveJSProperty("localName", "textarea");
  await expect(form.getByLabel("Value", { exact: true })).toHaveValue(pem);
  await form.getByRole("button", { name: "Add key" }).click();
  await expect(form).toBeHidden();
  const saved = await page.evaluate(() => [...window.__fake.rows.values()][0]?.value);
  expect(saved).toBe(pem);
});
