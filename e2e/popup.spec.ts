import type { Page } from "@playwright/test";
import { calls, emit, expect, open, test } from "./fixtures";

const rows = (page: Page) => page.getByRole("list", { name: "Clips" }).getByRole("listitem");
// The mock's newest clip is a secret marker, which offers no actions.
const code = (page: Page) => rows(page).filter({ hasText: "const answer" });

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
