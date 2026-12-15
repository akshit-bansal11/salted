import { expect, test } from "@playwright/test";
import { addKey, MASTER, openAddForm, openVault, rowAction, skipTime, UNDO_MS } from "./harness.js";

const SECRET = "fake-token-value-0002";

/** @param {import("@playwright/test").Page} page */
async function vaultWithStripeKey(page) {
  await openVault(page, { rows: [] });
  await addKey(page, "STRIPE_KEY", SECRET);
}

const clipboard = (page) => page.evaluate(() => window.__fake.clipboard);

test("add a key: the value is saved and stays hidden", async ({ page }) => {
  await vaultWithStripeKey(page);
  await expect(page.getByText("Added STRIPE_KEY.")).toBeVisible();
  await expect(page.getByText(SECRET)).toHaveCount(0);
  const saved = await page.evaluate(() => [...window.__fake.rows.values()]);
  expect(saved).toMatchObject([{ project: "default", key: "STRIPE_KEY", value: SECRET }]);
});

test("adding without a name or a value says what is missing", async ({ page }) => {
  await openVault(page, { rows: [] });
  const form = await openAddForm(page);
  await form.getByRole("button", { name: "Add key" }).click();
  await expect(form.getByText("Enter a key name.")).toBeVisible();
  await form.getByLabel("Key name", { exact: true }).fill("NO_VALUE");
  await form.getByRole("button", { name: "Add key" }).click();
  await expect(form.getByText("Enter a value for NO_VALUE.")).toBeVisible();
});

test("adding a name that exists asks before replacing it", async ({ page }) => {
  await vaultWithStripeKey(page);
  const form = await openAddForm(page);
  await form.getByLabel("Key name", { exact: true }).fill("STRIPE_KEY");
  await form.getByLabel("Value", { exact: true }).fill("fake-value-replaced");
  await form.getByRole("button", { name: "Add key" }).click();

  const dialog = page.getByRole("dialog", { name: "Replace STRIPE_KEY?" });
  await expect(dialog).toBeVisible();
  await dialog.getByRole("button", { name: "Replace STRIPE_KEY" }).click();
  await expect(dialog).toBeHidden();
  await expect(page.getByText("Replaced STRIPE_KEY.")).toBeVisible();
  const saved = await page.evaluate(() => [...window.__fake.rows.values()].map((r) => r.value));
  expect(saved).toEqual(["fake-value-replaced"]);
});

test("reveal shows the value, and its control hides it again", async ({ page }) => {
  await vaultWithStripeKey(page);
  const row = page.getByRole("row", { name: /STRIPE_KEY/ });

  await row.getByRole("button", { name: "Show value of STRIPE_KEY" }).click();
  await expect(row.getByText(SECRET)).toBeVisible();

  await row.getByRole("button", { name: "Hide value of STRIPE_KEY" }).click();
  await expect(page.getByText(SECRET)).toHaveCount(0);
  await expect(row.getByRole("button", { name: "Show value of STRIPE_KEY" })).toBeVisible();
});

test("the new-value field has its own show and hide control", async ({ page }) => {
  await openVault(page, { rows: [] });
  const form = await openAddForm(page);
  const value = form.getByLabel("Value", { exact: true });
  await value.fill("typed-by-hand");
  await expect(value).toHaveAttribute("type", "password");
  await expect(form.locator("textarea")).toHaveCount(0);

  await page.getByRole("button", { name: "Show the new value" }).click();
  await expect(value).toHaveJSProperty("localName", "textarea");
  await expect(value).toHaveValue("typed-by-hand");

  await page.getByRole("button", { name: "Hide the new value" }).click();
  await expect(value).toHaveAttribute("type", "password");
  await expect(value).toHaveValue("typed-by-hand");
});

test("copy puts the value on the clipboard", async ({ page }) => {
  await vaultWithStripeKey(page);
  await page.getByRole("button", { name: "Copy value of STRIPE_KEY" }).click();

  await expect.poll(() => clipboard(page)).toBe(SECRET);
  await expect(page.getByText("Copied the value of STRIPE_KEY.")).toBeVisible();
  await expect(page.getByText(/^Clipboard clears in \d+ s$/)).toBeVisible();
});

test("edit replaces the value", async ({ page }) => {
  await vaultWithStripeKey(page);
  await (await rowAction(page, "STRIPE_KEY", "Edit")).click();

  const input = page.getByLabel("New value for STRIPE_KEY");
  await expect(input).toBeFocused();
  await expect(input).toHaveValue(SECRET);
  await input.fill("fake-value-changed");
  await page.getByRole("button", { name: "Save", exact: true }).click();

  await expect(page.getByText("Saved STRIPE_KEY.")).toBeVisible();
  await expect(input).toHaveCount(0);
  await page.getByRole("button", { name: "Show value of STRIPE_KEY" }).click();
  await expect(page.getByText("fake-value-changed")).toBeVisible();
});

test("an empty edit is refused and cancel keeps the old value", async ({ page }) => {
  await vaultWithStripeKey(page);
  await (await rowAction(page, "STRIPE_KEY", "Edit")).click();
  await page.getByLabel("New value for STRIPE_KEY").fill("");
  await page.getByRole("button", { name: "Save", exact: true }).click();
  await expect(page.getByText("Enter a value for STRIPE_KEY, or cancel")).toBeVisible();

  // The empty field differs from the saved value, so leaving asks first.
  await page.getByRole("button", { name: "Cancel", exact: true }).click();
  const discard = page.getByRole("dialog", { name: "Discard what you typed?" });
  await discard.getByRole("button", { name: "Keep editing" }).click();
  await expect(page.getByLabel("New value for STRIPE_KEY")).toBeFocused();
  await page.getByRole("button", { name: "Cancel", exact: true }).click();
  await discard.getByRole("button", { name: "Discard" }).click();
  await expect(page.getByLabel("New value for STRIPE_KEY")).toHaveCount(0);
  await page.getByRole("button", { name: "Copy value of STRIPE_KEY" }).click();
  await expect.poll(() => clipboard(page)).toBe(SECRET);
});

test("delete asks first; cancel keeps the key, confirm removes it", async ({ page }) => {
  await page.clock.install();
  await vaultWithStripeKey(page);
  const dialog = page.getByRole("dialog", { name: "Delete STRIPE_KEY?" });

  await (await rowAction(page, "STRIPE_KEY", "Delete")).click();
  await expect(dialog).toBeVisible();
  await dialog.getByRole("button", { name: "Cancel" }).click();
  await expect(dialog).toBeHidden();
  await expect(page.getByRole("row", { name: /STRIPE_KEY/ })).toBeVisible();

  await (await rowAction(page, "STRIPE_KEY", "Delete")).click();
  await dialog.getByRole("button", { name: "Delete STRIPE_KEY" }).click();
  await expect(dialog).toBeHidden();
  await expect(page.getByRole("row", { name: /STRIPE_KEY/ })).toHaveCount(0);
  await expect(page.getByRole("heading", { name: "No keys in default yet" })).toBeVisible();
  // The row is gone at once; the vault drops it when the time to undo is over.
  expect(await page.evaluate(() => window.__fake.rows.size)).toBe(1);
  await skipTime(page, UNDO_MS);
  await expect.poll(() => page.evaluate(() => window.__fake.rows.size)).toBe(0);
});

/** @param {import("@playwright/test").Page} page @param {string} key */
async function deleteKey(page, key) {
  await (await rowAction(page, key, "Delete")).click();
  const dialog = page.getByRole("dialog", { name: `Delete ${key}?` });
  await dialog.getByRole("button", { name: `Delete ${key}` }).click();
  await expect(dialog).toBeHidden();
}
const storedKeys = (page) =>
  page.evaluate(() => [...window.__fake.rows.values()].map((row) => row.key).sort());
const undo = (page) => page.getByRole("button", { name: "Undo" });

test("delete, then Undo: the key comes back and the vault never heard of it", async ({ page }) => {
  await page.clock.install();
  await openVault(page);
  await deleteKey(page, "API_TOKEN");
  await expect(page.getByRole("row", { name: /API_TOKEN/ })).toHaveCount(0);
  await expect(page.getByText("Deleted API_TOKEN ·")).toBeVisible();
  await expect(page.getByRole("row", { name: /DB_PASSWORD/ })).toBeFocused();

  await undo(page).click();
  await expect(page.getByRole("row", { name: /API_TOKEN/ })).toBeVisible();
  await expect(page.getByRole("row", { name: /API_TOKEN/ })).toBeFocused();
  await expect(page.getByText("Restored API_TOKEN.")).toBeVisible();
  await expect(undo(page)).toBeHidden();
  // Past the old deadline, nothing is sent.
  await skipTime(page, UNDO_MS + 1000);
  expect(await page.evaluate(() => window.__fake.calls.includes("delete_key"))).toBe(false);
  expect(await storedKeys(page)).toEqual(["API_TOKEN", "DB_PASSWORD", "SLACK_WEBHOOK"]);
});

test("delete, then wait: the key is gone for good and Undo goes away", async ({ page }) => {
  await page.clock.install();
  await openVault(page);
  await deleteKey(page, "API_TOKEN");
  await expect(undo(page)).toBeVisible();
  await skipTime(page, UNDO_MS - 3000);
  expect(await storedKeys(page)).toContain("API_TOKEN");
  await skipTime(page, 3000);
  await expect.poll(() => storedKeys(page)).toEqual(["DB_PASSWORD", "SLACK_WEBHOOK"]);
  await expect(undo(page)).toBeHidden();
  await expect(page.getByRole("row", { name: /API_TOKEN/ })).toHaveCount(0);
});

test("delete, then lock: the delete reaches the vault first", async ({ page }) => {
  await page.clock.install();
  await openVault(page);
  await deleteKey(page, "API_TOKEN");
  // The dialog's close event runs after it looks closed; the undo line shows the delete waits.
  await expect(undo(page)).toBeVisible();
  await page.keyboard.press("Control+l");
  await expect(page.getByRole("heading", { level: 1, name: "Unlock your vault" })).toBeVisible();
  expect(await storedKeys(page)).toEqual(["DB_PASSWORD", "SLACK_WEBHOOK"]);
  expect(await page.evaluate(() => window.__fake.calls.indexOf("delete_key"))).toBeLessThan(
    await page.evaluate(() => window.__fake.calls.lastIndexOf("lock")),
  );
});

test("a second delete sends the first at once", async ({ page }) => {
  await page.clock.install();
  await openVault(page);
  await deleteKey(page, "API_TOKEN");
  expect(await storedKeys(page)).toContain("API_TOKEN");
  await deleteKey(page, "DB_PASSWORD");
  await expect.poll(() => storedKeys(page)).toEqual(["DB_PASSWORD", "SLACK_WEBHOOK"]);
  // Only the latest can still be undone.
  await undo(page).click();
  await expect(page.getByRole("row", { name: /DB_PASSWORD/ })).toBeVisible();
  await expect(page.getByRole("row", { name: /API_TOKEN/ })).toHaveCount(0);
});

test("a key re-added under a deleted name is not deleted later", async ({ page }) => {
  await page.clock.install();
  await openVault(page);
  await deleteKey(page, "API_TOKEN");
  await addKey(page, "API_TOKEN", "a-new-value");
  await skipTime(page, UNDO_MS);
  await expect.poll(() => storedKeys(page)).toContain("API_TOKEN");
  const values = await page.evaluate(() => [...window.__fake.rows.values()].map((r) => r.value));
  expect(values).toContain("a-new-value");
});

test("a second project keeps its own keys", async ({ page }) => {
  await openVault(page, { rows: [] });
  await addKey(page, "DEFAULT_KEY", "in-default");

  await page.getByRole("button", { name: "New project" }).click();
  const dialog = page.getByRole("dialog", { name: "New project" });
  await dialog.getByLabel("Project name").fill("Staging");
  await dialog.getByRole("button", { name: "Create project" }).click();
  await expect(dialog).toBeHidden();

  await expect(page.getByRole("heading", { level: 1, name: "Staging" })).toBeVisible();
  await expect(page.getByRole("row", { name: /DEFAULT_KEY/ })).toHaveCount(0);
  await addKey(page, "STAGING_KEY", "in-staging");

  const projects = page.getByRole("navigation", { name: "Projects" });
  const staging = projects.getByRole("button", { name: /^Staging.*1 key/ });
  await expect(staging).toHaveAttribute("aria-current", "true");

  await projects.getByRole("button", { name: /^default/ }).click();
  await expect(page.getByRole("heading", { level: 1, name: "default" })).toBeVisible();
  await expect(page.getByRole("row", { name: /DEFAULT_KEY/ })).toBeVisible();
  await expect(page.getByRole("row", { name: /STAGING_KEY/ })).toHaveCount(0);
});

test("deleting a project removes it and its keys", async ({ page }) => {
  await openVault(page, { rows: [] });
  await page.getByRole("button", { name: "New project" }).click();
  const naming = page.getByRole("dialog", { name: "New project" });
  await naming.getByLabel("Project name").fill("Temp");
  await naming.getByRole("button", { name: "Create project" }).click();
  await addKey(page, "TEMP_KEY", "temp-value");

  await page.getByRole("button", { name: "Delete project" }).click();
  const dialog = page.getByRole("dialog", { name: "Delete project Temp?" });
  await dialog.getByLabel("Project name").fill("Other");
  await dialog.getByRole("button", { name: "Delete project and 1 key" }).click();
  await expect(dialog.getByRole("alert")).toHaveText(
    "That is not the project name. Type Temp to delete it.",
  );
  expect(await page.evaluate(() => window.__fake.rows.size)).toBe(1);

  await dialog.getByLabel("Project name").fill("Temp");
  await dialog.getByRole("button", { name: "Delete project and 1 key" }).click();

  await expect(dialog).toBeHidden();
  await expect(page.getByRole("heading", { level: 1, name: "default" })).toBeVisible();
  const projects = page.getByRole("navigation", { name: "Projects" });
  await expect(projects.getByRole("button", { name: /^Temp/ })).toHaveCount(0);
  expect(await page.evaluate(() => window.__fake.rows.size)).toBe(0);
});

test("a lock from the Rust side during the undo window drops the delete and says so after unlock", async ({
  page,
}) => {
  await page.clock.install();
  await openVault(page);
  await deleteKey(page, "API_TOKEN");
  // The dialog looks closed before its close event queues the delete; wait for the Undo line.
  await expect(undo(page)).toBeVisible();
  await page.evaluate(() => {
    window.__fake.unlocked = false;
    window.__fake.emit("vault-locked", "stale");
  });
  await expect(page.getByRole("heading", { level: 1, name: "Unlock your vault" })).toBeVisible();
  await skipTime(page, UNDO_MS + 1000);
  await page.getByLabel("Master password").fill(MASTER);
  await page.getByRole("button", { name: "Unlock" }).click();
  await expect(page.getByRole("row", { name: /API_TOKEN/ })).toBeVisible();
  await expect(
    page.getByText(
      "Salted locked before “API_TOKEN” was deleted, so it is still there. Delete it again if you want it gone.",
    ),
  ).toBeVisible();
  expect(await page.evaluate(() => window.__fake.calls.includes("delete_key"))).toBe(false);
});

test("Ctrl+Z takes a delete back, and the confirm says how long Undo lasts", async ({ page }) => {
  await page.clock.install();
  await openVault(page);
  await (await rowAction(page, "API_TOKEN", "Delete")).click();
  const dialog = page.getByRole("dialog", { name: "Delete API_TOKEN?" });
  await expect(dialog).toContainText("You can undo for 10 seconds.");
  await dialog.getByRole("button", { name: "Delete API_TOKEN" }).click();
  await expect(undo(page)).toBeVisible();
  await page.keyboard.press("Control+z");
  await expect(page.getByRole("row", { name: /API_TOKEN/ })).toBeVisible();
  await expect(undo(page)).toBeHidden();
});

/**
 * Clicks Undo and counts, in the same task, the row moves the page started itself. Style
 * transitions are not counted: only what `element.animate` made is a plain Animation.
 * @param {import("@playwright/test").Page} page
 * @returns {Promise<number>}
 */
const undoMoves = (page) =>
  page.evaluate(() => {
    document.getElementById("undo-btn")?.click();
    return document.getAnimations().filter((a) => a.constructor.name === "Animation").length;
  });

test("Undo moves the rows back into place", async ({ page }) => {
  await page.clock.install();
  await openVault(page);
  await deleteKey(page, "API_TOKEN");
  await expect(undo(page)).toBeVisible();
  expect(await undoMoves(page)).toBeGreaterThan(0);
  await expect(page.getByRole("row", { name: /API_TOKEN/ })).toBeVisible();
});

test("with reduced motion, Undo puts the rows back at once", async ({ page }) => {
  await page.emulateMedia({ reducedMotion: "reduce" });
  await page.clock.install();
  await openVault(page);
  await deleteKey(page, "API_TOKEN");
  await expect(undo(page)).toBeVisible();
  expect(await undoMoves(page)).toBe(0);
  await expect(page.getByRole("row", { name: /API_TOKEN/ })).toBeVisible();
});

test("pointing at Undo holds the clock", async ({ page }) => {
  await page.clock.install();
  await openVault(page);
  await deleteKey(page, "API_TOKEN");
  await undo(page).hover();
  await skipTime(page, UNDO_MS + 1000);
  await expect(undo(page)).toBeVisible();
  expect(await page.evaluate(() => window.__fake.calls.includes("delete_key"))).toBe(false);
});
