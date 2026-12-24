import { calls, expect, open, test } from "./fixtures";

test.use({ viewport: { width: 880, height: 720 } });

async function openClipboard(page: Parameters<typeof open>[0], scenario: Parameters<typeof open>[2] = {}) {
  await open(page, "settings", scenario);
  await page.locator(".dw-sidebar").getByRole("button", { name: "Clipboard", exact: true }).click();
  await expect(page.locator(".dw-page-title")).toHaveText("Clipboard — OCR, pockets & paste edits");
}

test.describe("clipboard", () => {
  test("lists every last-paste edit with an example, and each can be turned off", async ({ page }) => {
    await openClipboard(page);

    const list = page.getByRole("list", { name: "Paste edits" });
    await expect(list.getByRole("listitem")).toHaveCount(10);
    const after = list.getByRole("listitem").filter({ hasText: "Delete everything after" });
    await expect(after).toContainText("“Fix paste, delete all after the tests”");
    await expect(after).toContainText("Deploy the staging build and run the tests");

    const replace = list.getByRole("listitem").filter({ hasText: "Replace a word or phrase" });
    await replace.getByRole("checkbox").uncheck();
    expect(await calls(page, "set_paste_edit_enabled")).toEqual([{ id: "replace", enabled: false }]);
    await expect(replace.getByRole("checkbox")).not.toBeChecked();
  });

  test("the voice commands list points to it", async ({ page }) => {
    await open(page, "settings");
    await expect(page.getByText("The full list, with switches, is in Settings → Clipboard.")).toBeVisible();
  });

  test("OCR reads an image without copying until Copy is clicked", async ({ page }) => {
    await openClipboard(page);

    await page.getByTestId("ocr-section").getByRole("button", { name: "Read clipboard image" }).click();
    const result = page.getByTestId("ocr-result");
    await expect(result).toContainText("function retry()");
    expect(await calls(page, "copy_ocr_text")).toEqual([]);
    await result.getByRole("button", { name: "Copy text" }).click();
    expect(await calls(page, "copy_ocr_text")).toEqual([{ text: "function retry() {\n  return true;\n}" }]);
  });

  test("OCR distinguishes no text and errors", async ({ page }) => {
    await openClipboard(page, { ocrText: null });
    await page.getByTestId("ocr-section").getByRole("button", { name: "Choose image…" }).click();
    await expect(page.getByTestId("ocr-result")).toContainText("No text found in this image.");
    expect(await calls(page, "copy_ocr_text")).toEqual([]);

    await openClipboard(page, { ocrError: "Those bytes aren't a readable image." });
    await page.getByTestId("ocr-section").getByRole("button", { name: "Choose image…" }).click();
    await expect(page.getByRole("alert")).toContainText("Those bytes aren't a readable image.");
    await expect(page.getByTestId("ocr-result")).toHaveCount(0);
  });

  test("OCR options save, and a shrunk image says so", async ({ page }) => {
    await openClipboard(page, { ocrNote: "Compressed 14.2 MB → 1.1 MB · 42 words read" });
    const section = page.getByTestId("ocr-section");

    await section.getByRole("button", { name: "Read clipboard image" }).click();
    await expect(page.getByTestId("ocr-result")).toContainText("Compressed 14.2 MB → 1.1 MB · 42 words read");

    await section.getByRole("slider", { name: "Shrink images larger than" }).press("ArrowRight");
    await expect.poll(() => calls(page, "set_ocr_max_edge")).toEqual([{ maxEdge: 2720 }]);

    await section.getByRole("checkbox", { name: /Read copied images/ }).check();
    expect(await calls(page, "set_auto_ocr")).toEqual([{ enabled: true }]);
    await section.getByRole("checkbox", { name: /Region OCR shortcut/ }).uncheck();
    expect(await calls(page, "set_region_ocr_enabled")).toEqual([{ enabled: false }]);
    await section.getByRole("button", { name: "Capture a region now" }).click();
    expect(await calls(page, "capture_region_ocr")).toEqual([{}]);
  });

  test("history starts off, can be enabled, and can add the current clip to Pocket", async ({ page }) => {
    await openClipboard(page);
    const manager = page.getByTestId("pocket-manager");
    await expect(manager.getByText("Off", { exact: false }).first()).toBeVisible();
    await manager.getByTestId("clipboard-history-toggle").check();
    expect(await calls(page, "set_clipboard_history_enabled")).toEqual([{ enabled: true }]);
    await expect(manager).toContainText("Capturing");

    await manager.getByTestId("add-current-pocket").click();
    expect(await calls(page, "add_pocket_from_clipboard")).toEqual([{}]);
    await expect(manager.getByRole("list", { name: "Clipboard entries" })).toContainText("Current clipboard clip");
  });

  test("filters are honest about sensitive markers and stored tags", async ({ page }) => {
    await openClipboard(page, { clipboardEnabled: true });
    const manager = page.getByTestId("pocket-manager");
    const list = manager.getByRole("list", { name: "Clipboard entries" });
    await expect(list).toContainText("const answer = 42;");
    await expect(list).toContainText("Visual Studio Code · frontmost when detected");
    await expect(list).toContainText("Code");
    const sensitive = list.locator("[data-sensitive='true']");
    await expect(sensitive).toContainText("Likely sensitive content · not stored");
    await expect(sensitive.getByRole("button", { name: "Copy" })).toHaveCount(0);
    await expect(sensitive.getByRole("button", { name: "Pin" })).toHaveCount(0);

    await manager.getByRole("combobox", { name: "Clipboard view" }).selectOption("sensitive");
    await expect(list.getByRole("listitem")).toHaveCount(1);
    await manager.getByRole("combobox", { name: "Clipboard view" }).selectOption("pocket");
    await expect(list.getByRole("listitem")).toHaveCount(1);
    await expect(list).toContainText("TypeError: checkout failed");
  });

  test("permission-needed history exposes the macOS fix without pretending it is capturing", async ({ page }) => {
    await openClipboard(page, { clipboardEnabled: true, clipboardAccess: "ask" });
    const manager = page.getByTestId("pocket-manager");
    await expect(manager.getByTestId("clipboard-permission")).toContainText("Automatic capture needs Always Allow");
    await manager.getByTestId("clipboard-permission").getByRole("button", { name: "Open Paste from Other Apps" }).click();
    expect(await calls(page, "open_clipboard_access_settings")).toEqual([{}]);
  });

  test("pin, copy and chronological combine send only IDs to the backend", async ({ page }) => {
    await openClipboard(page, { clipboardEnabled: true });
    const manager = page.getByTestId("pocket-manager");
    const list = manager.getByRole("list", { name: "Clipboard entries" });

    const code = list.getByRole("listitem").filter({ hasText: "const answer = 42;" });
    await code.getByRole("button", { name: "Pin" }).click();
    await expect(calls(page, "set_clipboard_entry_pinned")).resolves.toContainEqual({ id: "clip-code", pinned: true });

    await code.getByRole("checkbox").check();
    const error = list.getByRole("listitem").filter({ hasText: "TypeError: checkout failed" });
    await error.getByRole("checkbox").check();
    await manager.getByTestId("copy-selected-clips").click();
    expect(await calls(page, "copy_clipboard_entries")).toEqual([{ ids: ["clip-code", "clip-error"] }]);
    const state = await page.evaluate(() => window.__dw?.state.copiedText);
    expect(state).toBe("const answer = 42;\n\nTypeError: checkout failed");
  });

  test("clear requires confirmation and the locked history stays hidden", async ({ page }) => {
    await openClipboard(page, { clipboardEnabled: true });
    const manager = page.getByTestId("pocket-manager");
    await manager.getByRole("button", { name: "Clear all" }).click();
    expect(await calls(page, "clear_clipboard_entries")).toEqual([]);
    await manager.getByRole("button", { name: "Confirm clear all" }).click();
    expect(await calls(page, "clear_clipboard_entries")).toEqual([{}]);
    await expect(manager.getByTestId("empty-clips")).toContainText("No saved clips yet");

    await openClipboard(page, { clipboardEnabled: true, historyLock: true });
    await expect(page.getByTestId("history-locked")).toContainText("your clipboard history");
    await expect(page.getByText("const answer = 42;")).toHaveCount(0);
    await expect(page.getByTestId("ocr-section")).toContainText("Read text from an image");
  });
});
