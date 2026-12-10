import { calls, expect, open, test } from "./fixtures";

test.use({ viewport: { width: 880, height: 720 } });

test.describe("clipboard", () => {
  test("lists every last-paste edit with an example, and each can be turned off", async ({ page }) => {
    await open(page, "settings");
    await page.locator(".dw-sidebar").getByRole("button", { name: "Clipboard", exact: true }).click();
    await expect(page.locator(".dw-page-title")).toHaveText("Clipboard — fix the last paste by voice");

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
});
