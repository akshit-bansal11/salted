import AxeBuilder from "@axe-core/playwright";
import { expect, test } from "@playwright/test";
import { MASTER, openVault, skipTime, UNDO_MS, unlock } from "./harness.js";

const NOTES = [
  ["Router", "admin password is on the sticker"],
  ["Recipes", "salt to taste"],
  ["Wi-Fi", "guest network"],
];
const SHRED_WORDING =
  "Salted overwrites the file, renames it and deletes it. On SSDs, and where Windows, backup or sync tools kept copies, the old text may still be recoverable. Full-disk encryption (BitLocker, FileVault, LUKS) protects those copies.";

/** @param {import("@playwright/test").Page} page */
const titleField = (page) => page.getByLabel("Title", { exact: true });
/** @param {import("@playwright/test").Page} page */
const textField = (page) => page.getByLabel("Text", { exact: true });
/** @param {import("@playwright/test").Page} page */
const noteStatus = (page) => page.getByRole("status", { name: "Note status" });
/** @param {import("@playwright/test").Page} page */
const noteList = (page) => page.getByRole("list", { name: "Notes" });
/**
 * @param {import("@playwright/test").Page} page
 * @param {string} title
 */
const noteItem = (page, title) =>
  noteList(page).getByRole("button", { name: new RegExp(`^${title}`) });
/** @param {import("@playwright/test").Page} page */
const calls = (page) => page.evaluate(() => window.__fake.calls);
/** @param {import("@playwright/test").Page} page */
const storedNotes = (page) =>
  page.evaluate(() => [...window.__fake.notes.values()].map((n) => [n.title, n.text]));

/** @param {import("@playwright/test").Page} page */
async function openNotes(page) {
  await page.getByRole("button", { name: /^Notes\b/ }).click();
  await expect(page.getByRole("heading", { level: 1, name: "Notes" })).toBeVisible();
}

/**
 * @param {import("@playwright/test").Page} page
 * @param {string} title
 */
async function openNote(page, title) {
  await openNotes(page);
  await noteItem(page, title).click();
  await expect(titleField(page)).toHaveValue(title);
}

test("a new note saves as you type and is still there after a lock", async ({ page }) => {
  await openVault(page);
  await expect(page.getByRole("button", { name: "Notes 0 notes" })).toBeVisible();
  await openNotes(page);
  await page.getByRole("button", { name: "New note", exact: true }).click();
  await expect(titleField(page)).toBeFocused();
  await expect(titleField(page)).toHaveValue("Untitled note");
  await titleField(page).fill("Server");
  await textField(page).fill("ssh deploy@example.test\nport 2222");
  await expect(noteStatus(page)).toHaveText("Saved");
  await expect(page.getByText("33 bytes of 1 MiB")).toBeVisible();
  expect(await storedNotes(page)).toEqual([["Server", "ssh deploy@example.test\nport 2222"]]);
  await expect(page.getByRole("button", { name: "Notes 1 note" })).toBeVisible();

  await page.getByRole("button", { name: "Lock", exact: true }).click();
  await expect(page.getByRole("heading", { level: 1, name: "Unlock your vault" })).toBeVisible();
  await unlock(page);
  await openNote(page, "Server");
  await expect(textField(page)).toHaveValue("ssh deploy@example.test\nport 2222");
});

test("search finds notes by title or text", async ({ page }) => {
  await openVault(page, { notes: NOTES });
  await openNotes(page);
  await expect(noteList(page).getByRole("button")).toHaveCount(3);
  const search = page.getByRole("searchbox", { name: "Search notes" });
  await search.fill("STICKER");
  await expect(noteList(page).getByRole("button")).toHaveCount(1);
  await expect(noteItem(page, "Router")).toBeVisible();
  await search.fill("wi-fi");
  await expect(noteList(page).getByRole("button")).toHaveCount(1);
  await expect(noteItem(page, "Wi-Fi")).toBeVisible();
  await search.fill("nothing like this");
  await expect(page.getByText("No note contains “nothing like this”.")).toBeVisible();
  await search.fill("");
  await expect(noteList(page).getByRole("button")).toHaveCount(3);
  expect(await calls(page)).toContain("search_notes");
});

test("text past 1 MiB is refused before it is sent", async ({ page }) => {
  await openVault(page, { notes: NOTES });
  await openNote(page, "Recipes");
  await textField(page).fill("x".repeat(1024 * 1024 + 1));
  await expect(page.getByText("1024.0 KiB of 1 MiB")).toBeVisible();
  await expect(noteStatus(page)).toHaveText(
    "Not saved: A note can hold at most 1 MiB of text. Split it into two notes.",
  );
  await expect(textField(page)).toHaveAttribute("aria-invalid", "true");
  // Leaving the editor saves at once; this text is still refused.
  await page.getByRole("searchbox", { name: "Search notes" }).focus();
  await expect(noteStatus(page)).toHaveText(/^Not saved: /);
  expect(await calls(page)).not.toContain("update_note");

  await textField(page).fill("pinch of salt");
  await expect(noteStatus(page)).toHaveText("Saved");
  await expect(textField(page)).toHaveAttribute("aria-invalid", "false");
});

for (const [choice, shown] of [
  ["Keep mine", "mine"],
  ["Load the other version", "theirs"],
]) {
  test(`a conflict with another window: ${choice}`, async ({ page }) => {
    await openVault(page, { notes: [["Shared", "first"]] });
    await openNote(page, "Shared");
    // Another window saves the note; this one has not heard yet.
    await page.evaluate(() => {
      const [id] = window.__fake.notes.keys();
      window.__fake.changeNote(id, "theirs");
    });
    await textField(page).fill("mine");
    const dialog = page.getByRole("dialog", { name: "This note was changed in another window." });
    await expect(dialog).toBeVisible();
    await expect(dialog.getByRole("button", { name: "Keep mine" })).toBeFocused();
    await dialog.getByRole("button", { name: choice }).click();
    await expect(dialog).toBeHidden();
    await expect(textField(page)).toHaveValue(shown);
    await expect.poll(() => storedNotes(page)).toEqual([["Shared", shown]]);
    if (choice === "Keep mine") await expect(noteStatus(page)).toHaveText("Saved");
  });
}

test("import, then keep the original", async ({ page }) => {
  await openVault(page);
  await page.evaluate(() => {
    window.__fake.importFile = { fileName: "wifi.txt", text: "guest: hunter2\n" };
  });
  await openNotes(page);
  await page.getByRole("button", { name: "Import a text file" }).click();
  const dialog = page.getByRole("dialog", { name: "Imported “wifi.txt” (15 bytes)" });
  await expect(dialog).toBeVisible();
  await expect(dialog).toContainText("The original is still on disk, unencrypted.");
  await expect(dialog).toContainText(SHRED_WORDING);
  await expect(dialog.getByRole("button", { name: "Keep it" })).toBeFocused();
  // A choice is required: Escape does not close it.
  await page.keyboard.press("Escape");
  await expect(dialog).toBeVisible();
  await dialog.getByRole("button", { name: "Keep it" }).click();
  await expect(dialog).toBeHidden();
  await expect(textField(page)).toHaveValue("guest: hunter2\n");
  await expect(titleField(page)).toHaveValue("wifi");
  await expect.poll(() => calls(page)).toContain("forget_imported");
  expect(await calls(page)).not.toContain("shred_imported");
  expect(await page.evaluate(() => window.__fake.imported)).toBeNull();
});

test("import, then overwrite and delete the original", async ({ page }) => {
  await openVault(page);
  await page.evaluate(() => {
    window.__fake.importFile = { fileName: "wifi.txt", text: "guest: hunter2\n" };
  });
  await openNotes(page);
  await page.getByRole("button", { name: "Import a text file" }).click();
  const dialog = page.getByRole("dialog", { name: /^Imported “wifi.txt”/ });
  await dialog.getByRole("button", { name: "Overwrite and delete original" }).click();
  await expect(dialog).toBeHidden();
  expect(await page.evaluate(() => window.__fake.shredded)).toEqual(["wifi.txt"]);
  await expect(page.getByText("Overwrote and deleted the original wifi.txt.")).toBeVisible();
});

test("a failed overwrite is shown and the original can still be kept", async ({ page }) => {
  await openVault(page);
  await page.evaluate(() => {
    window.__fake.importFile = { fileName: "wifi.txt", text: "guest: hunter2\n" };
    window.__fake.fail.shred_imported = {
      code: "unsupported",
      message: "The original file changed after import, so Salted left it alone.",
    };
  });
  await openNotes(page);
  await page.getByRole("button", { name: "Import a text file" }).click();
  const dialog = page.getByRole("dialog", { name: /^Imported “wifi.txt”/ });
  await dialog.getByRole("button", { name: "Overwrite and delete original" }).click();
  await expect(dialog.getByRole("alert")).toHaveText(
    "The original file changed after import, so Salted left it alone.",
  );
  await expect(dialog.getByRole("button", { name: "Keep it" })).toBeFocused();
  expect(await page.evaluate(() => window.__fake.shredded)).toEqual([]);
  await dialog.getByRole("button", { name: "Keep it" }).click();
  await expect(dialog).toBeHidden();
  await expect.poll(() => calls(page)).toContain("forget_imported");
});

test("a cancelled import changes nothing", async ({ page }) => {
  await openVault(page);
  await openNotes(page);
  await page.getByRole("button", { name: "Import a text file" }).click();
  await expect.poll(() => calls(page)).toContain("import_text_file");
  await expect(page.getByRole("dialog")).toHaveCount(0);
  expect(await storedNotes(page)).toEqual([]);
});

test("export asks first, and Cancel exports nothing", async ({ page }) => {
  await openVault(page, { notes: NOTES });
  await openNote(page, "Router");
  const exportButton = page.getByRole("button", { name: "Export as plain text" });
  const exported = () => page.evaluate(() => window.__fake.exported);

  await exportButton.click();
  let dialog = page.getByRole("dialog", { name: "Save as plain text?" });
  await expect(dialog).toContainText(
    "The file will not be encrypted. Anyone who can open it can read it.",
  );
  await dialog.getByLabel("Master password").fill(MASTER);
  await dialog.getByRole("button", { name: "Save as plain text" }).click();
  await expect(dialog).toBeHidden();
  await expect
    .poll(exported)
    .toEqual([{ title: "Router", text: "admin password is on the sticker" }]);
  await expect(page.getByText("Saved “Router” as a plain text file.")).toBeVisible();

  await exportButton.click();
  dialog = page.getByRole("dialog", { name: "Save as plain text?" });
  await dialog.getByRole("button", { name: "Cancel" }).click();
  await expect(dialog).toBeHidden();
  expect(await exported()).toHaveLength(1);
  expect((await calls(page)).filter((c) => c === "export_note_plain")).toHaveLength(1);
});

test("export asks for the master password again and writes nothing on a wrong one", async ({
  page,
}) => {
  await openVault(page, { notes: NOTES });
  await openNote(page, "Router");
  await page.getByRole("button", { name: "Export as plain text" }).click();
  const dialog = page.getByRole("dialog", { name: "Save as plain text?" });

  await dialog.getByRole("button", { name: "Save as plain text" }).click();
  await expect(dialog.getByRole("alert")).toHaveText("Enter your master password.");

  await dialog.getByLabel("Master password").fill("not the master password");
  await dialog.getByRole("button", { name: "Save as plain text" }).click();
  await expect(dialog.getByRole("alert")).toHaveText("That password is not right.");
  expect(await page.evaluate(() => window.__fake.exported)).toEqual([]);
});

test("delete asks first, then removes the note", async ({ page }) => {
  await page.clock.install();
  await openVault(page, { notes: NOTES });
  await openNote(page, "Router");
  await page.getByRole("button", { name: "Delete note" }).click();
  const dialog = page.getByRole("dialog", { name: "Delete “Router”?" });
  await expect(dialog).toContainText(
    "This removes it from the vault and its backup. You can undo for 10 seconds.",
  );
  await dialog.getByRole("button", { name: "Delete note" }).click();
  await expect(dialog).toBeHidden();
  await expect(noteItem(page, "Router")).toHaveCount(0);
  await expect(textField(page)).toBeHidden();
  await expect(noteItem(page, "Recipes")).toBeFocused();
  await expect(page.getByRole("button", { name: "Notes 2 notes" })).toBeVisible();
  // The note leaves the list at once; the vault drops it when the time to undo is over.
  expect(await storedNotes(page)).toHaveLength(3);
  await skipTime(page, UNDO_MS);
  await expect
    .poll(async () => (await storedNotes(page)).map(([title]) => title))
    .toEqual(["Recipes", "Wi-Fi"]);
});

test("delete a note, then Undo: it is back in the list and the vault never heard of it", async ({
  page,
}) => {
  await page.clock.install();
  await openVault(page, { notes: NOTES });
  await openNote(page, "Router");
  await page.getByRole("button", { name: "Delete note" }).click();
  await page
    .getByRole("dialog", { name: "Delete “Router”?" })
    .getByRole("button", { name: "Delete note" })
    .click();
  await expect(noteItem(page, "Router")).toHaveCount(0);
  await expect(page.getByText("Deleted “Router” ·")).toBeVisible();

  await page.getByRole("button", { name: "Undo" }).click();
  await expect(noteItem(page, "Router")).toBeFocused();
  await expect(page.getByText("Restored “Router”.")).toBeVisible();
  await skipTime(page, UNDO_MS + 1000);
  expect(await calls(page)).not.toContain("delete_note");
  expect(await storedNotes(page)).toHaveLength(3);
});

test("delete a note, then lock: the delete reaches the vault first", async ({ page }) => {
  await page.clock.install();
  await openVault(page, { notes: NOTES });
  await openNote(page, "Router");
  await page.getByRole("button", { name: "Delete note" }).click();
  await page
    .getByRole("dialog", { name: "Delete “Router”?" })
    .getByRole("button", { name: "Delete note" })
    .click();
  await expect(noteItem(page, "Router")).toHaveCount(0);
  await page.keyboard.press("Control+l");
  await expect(page.getByRole("heading", { level: 1, name: "Unlock your vault" })).toBeVisible();
  expect((await storedNotes(page)).map(([title]) => title)).toEqual(["Recipes", "Wi-Fi"]);
});

test("a lock drops the open note's text and its pending save", async ({ page }) => {
  await page.clock.install();
  await openVault(page, { notes: NOTES });
  await openNote(page, "Router");
  const typed = "typed just before the lock";
  const editor = await textField(page).elementHandle();
  await textField(page).fill(typed);
  // The Rust side locks (idle); the autosave has not fired yet.
  await page.evaluate(() => window.__fake.emit("vault-locked", "idle"));
  await expect(page.getByRole("heading", { level: 1, name: "Unlock your vault" })).toBeVisible();
  await expect(textField(page)).toHaveCount(0);
  // The textarea that held the note was emptied, not only taken off the page.
  expect(await editor.evaluate((el) => el.value)).toBe("");
  const values = await page.evaluate(() =>
    [...document.querySelectorAll("input, textarea")].map((el) => el.value),
  );
  const stored = "admin password is on the sticker";
  for (const value of values) {
    expect(value).not.toContain(typed);
    expect(value).not.toContain(stored);
  }
  expect(await page.locator("body").innerText()).not.toContain(stored);
  // Time to let a leftover autosave fire, if the lock had not cancelled it.
  await skipTime(page, 2000);
  expect(await calls(page)).not.toContain("update_note");
});

test("the Notes view with a note open has no accessibility violations", async ({ page }) => {
  await openVault(page, { notes: NOTES });
  await openNote(page, "Router");
  await page.evaluate(() =>
    Promise.all(document.getAnimations().map((a) => a.finished.catch(() => undefined))),
  );
  const { violations } = await new AxeBuilder({ page }).analyze();
  expect(violations).toEqual([]);
});

test("keyboard only: New note, type, back to the list", async ({ page }) => {
  await openVault(page);
  await page.keyboard.press("Control+k");
  await page.keyboard.type("New note");
  await page.keyboard.press("Enter");
  await expect(titleField(page)).toBeFocused();
  await page.keyboard.type("Keyboard note");
  await page.keyboard.press("Tab");
  await expect(textField(page)).toBeFocused();
  await page.keyboard.type("typed with keys only");
  await page.keyboard.press("Escape");
  await expect(noteItem(page, "Keyboard note")).toBeFocused();
  await expect(noteStatus(page)).toHaveText("Saved");
  expect(await storedNotes(page)).toEqual([["Keyboard note", "typed with keys only"]]);
});

for (const [fileName, title] of [
  [".env", ".env"],
  ["backup.tar.gz", "backup.tar"],
  [" .txt", "Imported note"],
]) {
  test(`an imported "${fileName}" is titled "${title}"`, async ({ page }) => {
    await openVault(page);
    await page.evaluate((name) => {
      window.__fake.importFile = { fileName: name, text: "A=1\n" };
    }, fileName);
    await openNotes(page);
    await page.getByRole("button", { name: "Import a text file" }).click();
    const dialog = page.getByRole("dialog", { name: /^Imported “/ });
    await dialog.getByRole("button", { name: "Keep it" }).click();
    await expect(titleField(page)).toHaveValue(title);
  });
}

test("export cancelled at the Save dialog shows no error and no message", async ({ page }) => {
  await openVault(page, { notes: NOTES });
  await openNote(page, "Router");
  await page.evaluate(() => {
    window.__fake.exportResult = false;
  });
  await page.getByRole("button", { name: "Export as plain text" }).click();
  const dialog = page.getByRole("dialog", { name: "Save as plain text?" });
  await dialog.getByLabel("Master password").fill(MASTER);
  await dialog.getByRole("button", { name: "Save as plain text" }).click();
  await expect(dialog).toBeHidden();
  await expect.poll(() => calls(page)).toContain("export_note_plain");
  expect(await page.evaluate(() => window.__fake.exported)).toEqual([]);
  await expect(page.locator("#err")).toHaveText("");
  await expect(page.locator("#msg")).toHaveText("");
});

test("vault-changed reloads the open note when it has no unsaved edits", async ({ page }) => {
  await openVault(page, { notes: [["Shared", "first"]] });
  await openNote(page, "Shared");
  await page.evaluate(() => {
    const fake = window.__fake;
    const [id] = fake.notes.keys();
    fake.changeNote(id, "saved in another window");
    fake.emit("vault-changed", fake.snapshot());
  });
  await expect(textField(page)).toHaveValue("saved in another window");
  await expect(page.getByRole("dialog")).toHaveCount(0);
});

test("vault-changed never overwrites unsaved edits", async ({ page }) => {
  await openVault(page, { notes: [["Shared", "first"]] });
  await openNote(page, "Shared");
  await textField(page).fill("mine, not saved yet");
  await page.evaluate(() => {
    const fake = window.__fake;
    const [id] = fake.notes.keys();
    fake.changeNote(id, "saved in another window");
    fake.emit("vault-changed", fake.snapshot());
  });
  await expect(textField(page)).toHaveValue("mine, not saved yet");
  // The autosave then meets the other window's version and asks.
  const dialog = page.getByRole("dialog", { name: "This note was changed in another window." });
  await expect(dialog).toBeVisible();
  await expect(textField(page)).toHaveValue("mine, not saved yet");
});

test("two saves in the same second both land, and a stale save conflicts", async ({ page }) => {
  await openVault(page, { notes: [["Shared", "first"]] });
  const result = await page.evaluate(async () => {
    const invoke = window.__TAURI__.core.invoke;
    const [id] = window.__fake.notes.keys();
    const start = window.__fake.notes.get(id).updated;
    const save = (text, expectedUpdated) =>
      invoke("update_note", { id, title: "Shared", text, expectedUpdated });
    const one = (await save("one", start)).notes[0].updated;
    const two = (await save("two", one)).notes[0].updated;
    const stale = await save("three", one).then(
      () => "",
      (err) => err.code,
    );
    return { one, two, stale };
  });
  expect(result.two).toBeGreaterThan(result.one);
  expect(result.stale).toBe("note-conflict");

  // Through the page: two quick saves of the same note never conflict with each other.
  await openNote(page, "Shared");
  await textField(page).fill("first save");
  await expect(noteStatus(page)).toHaveText("Saved");
  await textField(page).fill("second save");
  await expect.poll(() => storedNotes(page)).toEqual([["Shared", "second save"]]);
  await expect(noteStatus(page)).toHaveText("Saved");
  await expect(page.getByRole("dialog")).toHaveCount(0);
});

for (const choice of ["Keep editing", "Lock and lose changes"]) {
  test(`Lock with edits that cannot be saved asks first: ${choice}`, async ({ page }) => {
    await openVault(page, { notes: NOTES });
    await openNote(page, "Router");
    await titleField(page).fill("");
    await expect(noteStatus(page)).toHaveText("Not saved: A note needs a title.");
    await page.getByRole("button", { name: "Lock", exact: true }).click();
    const dialog = page.getByRole("dialog", { name: "Lock and lose changes?" });
    await expect(dialog).toContainText(
      "This note has changes that are not saved: A note needs a title. Lock anyway and lose them?",
    );
    await dialog.getByRole("button", { name: choice }).click();
    await expect(dialog).toBeHidden();
    if (choice === "Keep editing") {
      await expect(page.getByRole("heading", { level: 1, name: "Notes" })).toBeVisible();
      await expect(titleField(page)).toHaveValue("");
      await expect(textField(page)).toHaveValue("admin password is on the sticker");
      expect(await calls(page)).not.toContain("lock");
    } else {
      await expect(
        page.getByRole("heading", { level: 1, name: "Unlock your vault" }),
      ).toBeVisible();
      await expect(textField(page)).toHaveCount(0);
    }
  });
}

/** @param {import("@playwright/test").Page} page */
const deleteElsewhere = (page) =>
  page.evaluate(() => {
    const [id] = window.__fake.notes.keys();
    window.__fake.notes.delete(id);
  });

test("edits to a note deleted elsewhere can be saved as a new note", async ({ page }) => {
  await openVault(page, { notes: [["Router", "admin"]] });
  await openNote(page, "Router");
  await deleteElsewhere(page);
  await textField(page).fill("my edits");
  const dialog = page.getByRole("dialog", { name: "This note was deleted in another window." });
  await expect(dialog).toBeVisible();
  await expect(dialog.getByRole("button", { name: "Save as a new note" })).toBeFocused();
  await dialog.getByRole("button", { name: "Save as a new note" }).click();
  await expect(dialog).toBeHidden();
  await expect(noteStatus(page)).toHaveText("Saved");
  await expect(textField(page)).toHaveValue("my edits");
  expect(await storedNotes(page)).toEqual([["Router", "my edits"]]);
  // The new note saves as usual afterwards: nothing is left blocked.
  await textField(page).fill("my edits, then more");
  await expect.poll(() => storedNotes(page)).toEqual([["Router", "my edits, then more"]]);
});

test("edits to a note deleted elsewhere can be discarded", async ({ page }) => {
  await openVault(page, { notes: [["Router", "admin"]] });
  await openNote(page, "Router");
  await deleteElsewhere(page);
  await textField(page).fill("my edits");
  const dialog = page.getByRole("dialog", { name: "This note was deleted in another window." });
  await dialog.getByRole("button", { name: "Discard my changes" }).click();
  await expect(dialog).toBeHidden();
  await expect(textField(page)).toBeHidden();
  expect(await storedNotes(page)).toEqual([]);
  expect((await calls(page)).filter((c) => c === "create_note")).toHaveLength(0);
});

test("a conflict, then the note deleted, still ends in a working editor", async ({ page }) => {
  await openVault(page, { notes: [["Shared", "first"]] });
  await openNote(page, "Shared");
  await page.evaluate(() => {
    const [id] = window.__fake.notes.keys();
    window.__fake.changeNote(id, "theirs");
  });
  await textField(page).fill("mine");
  const conflict = page.getByRole("dialog", { name: "This note was changed in another window." });
  await expect(conflict).toBeVisible();
  await deleteElsewhere(page);
  await conflict.getByRole("button", { name: "Keep mine" }).click();
  const deleted = page.getByRole("dialog", { name: "This note was deleted in another window." });
  await deleted.getByRole("button", { name: "Save as a new note" }).click();
  await expect(deleted).toBeHidden();
  await expect(noteStatus(page)).toHaveText("Saved");
  await textField(page).fill("mine, edited again");
  await expect.poll(() => storedNotes(page)).toEqual([["Shared", "mine, edited again"]]);
});
