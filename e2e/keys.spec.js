import { expect, test } from "@playwright/test";
import { addKey, openAddForm, openVault, rowAction } from "./harness.js";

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
  await expect(page.locator("textarea.secret")).toHaveCount(0);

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

  await page.getByRole("button", { name: "Cancel", exact: true }).click();
  await expect(page.getByLabel("New value for STRIPE_KEY")).toHaveCount(0);
  await page.getByRole("button", { name: "Copy value of STRIPE_KEY" }).click();
  await expect.poll(() => clipboard(page)).toBe(SECRET);
});

test("delete asks first; cancel keeps the key, confirm removes it", async ({ page }) => {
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
  expect(await page.evaluate(() => window.__fake.rows.size)).toBe(0);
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
  await dialog.getByRole("button", { name: "Delete project and 1 key" }).click();

  await expect(dialog).toBeHidden();
  await expect(page.getByRole("heading", { level: 1, name: "default" })).toBeVisible();
  const projects = page.getByRole("navigation", { name: "Projects" });
  await expect(projects.getByRole("button", { name: /^Temp/ })).toHaveCount(0);
  expect(await page.evaluate(() => window.__fake.rows.size)).toBe(0);
});
