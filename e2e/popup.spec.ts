import type { Page } from "@playwright/test";
import { calls, emit, expect, open, test } from "./fixtures";

const rows = (page: Page) => page.getByRole("list", { name: "Clips" }).getByRole("listitem");
// The mock's newest clip is a secret marker, which offers no actions.
const code = (page: Page) => rows(page).filter({ hasText: "const answer" });

test("the Pocket toast tags the clip with one click", async ({ page }) => {
  await open(page, "toast");
  await expect(page.getByRole("status")).toHaveText("Added to Pocket");
  await page.getByRole("button", { name: "#sql" }).click();
  await expect(page.getByRole("status")).toHaveText("Tagged #sql");
  expect(await calls(page, "tag_clipboard_entries")).toEqual([{ ids: ["clip-code"], tag: "sql", add: true }]);
});

test.describe("clipboard popup", () => {
  test("arrows move, Enter pastes the clip by id, ⌘2 pastes the second", async ({ page }) => {
    await open(page, "popup");
    await expect(rows(page).first()).toHaveAttribute("aria-current", "true");
    await page.keyboard.press("ArrowDown");
    await expect(rows(page).nth(1)).toHaveAttribute("aria-current", "true");
    await page.keyboard.press("Enter");
    await page.keyboard.press("Meta+2");
    const used = await calls(page, "use_clipboard_entry");
    expect(used).toHaveLength(2);
    expect(used[0]).toEqual(used[1]);
    expect(used[0]).toMatchObject({ paste: true, transform: null });
  });

  test("⌘D switches density and Escape closes", async ({ page }) => {
    await open(page, "popup");
    await expect(rows(page).first()).toHaveAttribute("data-density", "comfortable");
    await page.keyboard.press("Meta+d");
    await expect(rows(page).first()).toHaveAttribute("data-density", "slim");
    await page.keyboard.press("Escape");
    expect(await calls(page, "hide_popup")).toHaveLength(1);
  });

  test("⌘T tags one clip inline, and the tag can filter the list", async ({ page }) => {
    await open(page, "popup");
    await code(page).click();
    const all = await rows(page).count();
    await page.keyboard.press("Meta+t");
    const input = page.getByRole("complementary").getByRole("combobox", { name: "Add tag" });
    await expect(input).toBeFocused();
    await input.fill("Dev");
    await input.press("Enter");
    await page.getByRole("combobox", { name: "Filter by tag" }).selectOption("dev");
    await expect(rows(page)).toHaveCount(1);
    expect(all).toBeGreaterThan(1);
    expect(await calls(page, "use_clipboard_entry")).toHaveLength(0);
  });

  test("bulk tagging shows partial tags and applies them to all", async ({ page }) => {
    await open(page, "popup");
    await code(page).click();
    const input = page.getByRole("complementary").getByRole("combobox", { name: "Add tag" });
    await input.fill("sql");
    await input.press("Enter");
    await rows(page).filter({ hasText: "TypeError" }).click({ modifiers: ["Meta"] });
    await code(page).getByRole("checkbox").check();
    await expect(page.getByTestId("bulk-bar")).toContainText("2 selected");
    await page.getByRole("button", { name: "Tag (⌘T)" }).click();
    const dialog = page.getByRole("dialog", { name: "Bulk tag" });
    await dialog.getByRole("button", { name: "◐ #sql" }).click();
    await expect(dialog.getByRole("button", { name: "● #sql" })).toBeVisible();
  });

  test("a transform previews, and Paste applies it", async ({ page }) => {
    await open(page, "popup");
    await code(page).click();
    await page.getByRole("button", { name: "Flatten to one line" }).click();
    await expect(page.getByRole("complementary")).toContainText("transformed");
    await page.getByRole("button", { name: "Paste", exact: true }).click();
    expect((await calls(page, "use_clipboard_entry"))[0]).toMatchObject({ transform: "flatten" });
  });

  test("⌘O reads an image clip, which has no text transforms", async ({ page }) => {
    await open(page, "popup", {
      clips: [{ id: "shot", created_ms: 1, preview: "Image 800×600 · abc", source: null, pinned: false, sensitive: false, tags: ["Image"], text: "Image 800×600 · abc" }],
    });
    await expect(page.getByRole("img", { name: "Image 800×600" })).toBeVisible();
    await expect(page.getByRole("button", { name: "Pretty-print JSON" })).toHaveCount(0);
    await page.keyboard.press("Meta+o");
    await expect(page.getByRole("status")).toHaveText("Text added to history");
    expect((await calls(page, "ocr_clipboard_entry"))[0]).toEqual({ id: "shot", keep: true });
  });

  test("Return pastes what the preview shows", async ({ page }) => {
    await open(page, "popup");
    await code(page).click();
    await page.getByRole("button", { name: "Flatten to one line" }).click();
    await expect(page.getByRole("complementary")).toContainText("transformed");
    await page.getByRole("textbox", { name: "Search clips" }).focus();
    await page.keyboard.press("Enter");
    await page.keyboard.press("Meta+3");
    const used = await calls(page, "use_clipboard_entry");
    expect(used).toHaveLength(2);
    for (const call of used) expect(call).toMatchObject({ id: "clip-code", transform: "flatten" });
  });

  test("a Vault clip stays masked and needs unlocking before it pastes", async ({ page }) => {
    await open(page, "popup", {
      clips: [{ id: "v", created_ms: 1, preview: "••••••••", source: null, pinned: false, sensitive: false, tags: ["Vault", "password"] }],
    });
    await expect(page.getByRole("button", { name: "Unlock Vault" })).toBeVisible();
    await page.keyboard.press("Enter");
    expect(await calls(page, "use_clipboard_entry")).toHaveLength(0);
    expect(await calls(page, "unlock_vault")).toHaveLength(1);
    await page.getByRole("button", { name: "Paste", exact: true }).click();
    expect(await calls(page, "use_clipboard_entry")).toHaveLength(1);
    expect(await calls(page, "get_clipboard_text")).toHaveLength(0);
  });

  test("named Pockets hold their own clips and paste combined or one by one", async ({ page }) => {
    await open(page, "popup");
    await page.getByRole("tab", { name: /Pocket/ }).click();
    const name = page.getByRole("textbox", { name: "New Pocket name" });
    await name.fill("Work");
    await name.press("Enter");
    const list = page.getByRole("list", { name: "Pocket" });
    await expect(list.getByRole("listitem")).toHaveCount(0);
    await code(page).getByRole("checkbox").focus();
    await code(page).click();
    await page.getByRole("button", { name: "Add to Pocket" }).click();
    await page.getByRole("tab", { name: "Work (1)" }).click();
    await page.getByRole("button", { name: "Paste combined" }).click();
    expect(await calls(page, "use_pocket_combined")).toEqual([{ pocket: 2, paste: true }]);
    await page.getByRole("button", { name: "Paste one by one" }).click();
    await page.getByRole("button", { name: "Stop sequence (2 left)" }).click();
    expect(await calls(page, "stop_sequence")).toHaveLength(1);
  });

  test("suggested tags are marked, and voice and context act on the clip", async ({ page }) => {
    await open(page, "popup", {
      clips: [{ id: "s", created_ms: 1, preview: "select 1", source: null, pinned: false, sensitive: false, tags: ["Code", "sql"], text: "select 1", ai: ["sql"] }],
    });
    const inspector = page.getByRole("complementary");
    await inspector.getByRole("button", { name: "Keep suggested tag sql" }).click();
    expect((await calls(page, "tag_clipboard_entries"))[0]).toEqual({ ids: ["s"], tag: "sql", add: true });
    await inspector.getByRole("button", { name: "🎙 Voice" }).click();
    await expect(page.getByRole("status")).toHaveText("Tagged #dev");
    expect(await calls(page, "voice_clip_command")).toEqual([{ ids: ["s"] }]);
    await page.getByRole("textbox", { name: "Search clips" }).fill("select");
    await page.getByRole("button", { name: "Copy results as context" }).click();
    await expect(page.getByRole("status")).toHaveText("Copied 1 clips as Markdown");
  });

  test("tagging by keyboard goes into the box and back to the list", async ({ page }) => {
    await open(page, "popup", {
      clips: ["one", "two"].map((id) => ({ id, created_ms: 1, preview: id, source: null, pinned: false, sensitive: false, tags: ["Text"], text: id })),
    });
    const search = page.getByRole("textbox", { name: "Search clips" });
    const box = page.getByRole("combobox", { name: "Add tag" });
    await expect(rows(page)).toHaveCount(2);
    await page.keyboard.press("Meta+t");
    await expect(box).toBeFocused();
    await page.keyboard.type("work");
    await page.keyboard.press("Enter");
    await page.keyboard.press("Enter");
    await expect(search).toBeFocused();
    for (const name of ["Select one", "Select two"]) await page.getByRole("checkbox", { name }).check();
    await search.focus();
    await page.keyboard.press("Meta+t");
    await expect(page.getByRole("dialog", { name: "Bulk tag" }).getByRole("combobox", { name: "Add tag" })).toBeFocused();
    await page.keyboard.press("Escape");
    await expect(search).toBeFocused();
    expect(await calls(page, "hide_popup")).toEqual([]);
  });

  test("⌘A selects what the filter shows, for copying or tagging", async ({ page }) => {
    await open(page, "popup", {
      clips: ["alpha one", "alpha two", "beta"].map((id) => ({ id, created_ms: 1, preview: id, source: null, pinned: false, sensitive: false, tags: ["Text"], text: id })),
    });
    await expect(rows(page)).toHaveCount(3);
    await page.getByRole("textbox", { name: "Search clips" }).fill("alpha");
    await expect(rows(page)).toHaveCount(2);
    await page.keyboard.press("Meta+a");
    await expect(page.getByTestId("bulk-bar")).toContainText("2 selected");
    await page.keyboard.press("Meta+c");
    expect((await calls(page, "copy_clipboard_entries"))[0]).toEqual({ ids: ["alpha one", "alpha two"] });
    await page.keyboard.press("Meta+a");
    await expect(page.getByTestId("bulk-bar")).toHaveCount(0);
    await page.keyboard.press("Meta+c");
    expect((await calls(page, "use_clipboard_entry"))[0]).toMatchObject({ paste: false });
  });

  test("⌘K, ⇧↓ and ⌘P work without the mouse", async ({ page }) => {
    await open(page, "popup", {
      clips: ["a", "b", "c"].map((id) => ({ id, created_ms: 1, preview: id, source: null, pinned: false, sensitive: false, tags: ["Text", "auth"], text: id })),
    });
    await expect(rows(page)).toHaveCount(3);
    await page.keyboard.press("Shift+ArrowDown");
    await expect(page.getByTestId("bulk-bar")).toContainText("2 selected");
    await page.keyboard.press("Meta+p");
    expect((await calls(page, "add_pocket_items"))[0]).toMatchObject({ ids: ["a", "b"] });

    await page.keyboard.press("Meta+k");
    const find = page.getByRole("textbox", { name: "Find an action" });
    await expect(find).toBeFocused();
    await find.fill("pocket from auth");
    await page.keyboard.press("Enter");
    await expect(page.getByRole("dialog", { name: "Actions" })).toHaveCount(0);
    expect((await calls(page, "create_pocket"))[0]).toEqual({ name: "auth", ids: ["c", "b", "a"] });
    await expect(page.getByRole("tab", { name: "auth (3)" })).toBeVisible();
    await page.keyboard.press("Meta+]");
    expect(await calls(page, "set_active_pocket")).toHaveLength(1);
    await page.keyboard.press("Meta+Enter");
    expect((await calls(page, "use_pocket_combined"))[0]).toMatchObject({ paste: true });

    await page.keyboard.press("Meta+k");
    await page.keyboard.press("Escape");
    await expect(page.getByRole("textbox", { name: "Search clips" })).toBeFocused();
    expect(await calls(page, "hide_popup")).toEqual([]);
  });

  test("a locked history shows nothing until unlocked", async ({ page }) => {
    await open(page, "popup", { historyLock: true });
    await expect(page.getByTestId("history-locked")).toBeVisible();
    await expect(rows(page)).toHaveCount(0);
  });

  test("reopening clears the last search", async ({ page }) => {
    await open(page, "popup");
    const search = page.getByRole("textbox", { name: "Search clips" });
    await search.fill("zzz");
    await expect(page.getByText("No clips match.")).toBeVisible();
    await emit(page, "popup-shown");
    await expect(search).toHaveValue("");
  });
});
