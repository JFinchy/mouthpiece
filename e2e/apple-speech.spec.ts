import { calls, expect, open, test } from "./fixtures";

test.use({ viewport: { width: 880, height: 720 } });

test.describe("Apple Speech", () => {
  test("is listed with the speech models, downloads through macOS and can be made active", async ({ page }) => {
    await open(page, "settings");
    await page.locator(".dw-sidebar").getByRole("button", { name: "Speech model", exact: true }).click();
    const row = page.getByRole("listitem").filter({ hasText: "Apple Speech — built into macOS, fastest" });
    await expect(row).toContainText("Managed by macOS");
    await expect(row).toContainText("It ignores your vocabulary list");
    await expect(row).not.toContainText("0MB");

    await row.getByRole("button", { name: "Download" }).click();
    expect(await calls(page, "download_model")).toEqual([{ id: "apple" }]);
    await row.getByRole("button", { name: "Use" }).click();
    expect(await calls(page, "set_active_model")).toEqual([{ id: "apple" }]);
    await expect(row.getByText("Active")).toBeVisible();
  });

  test("can be picked as a mode's model", async ({ page }) => {
    await open(page, "settings");
    await page.locator(".dw-sidebar").getByRole("button", { name: "Modes & LLM", exact: true }).click();
    await expect(page.getByRole("option", { name: "Apple Speech — built into macOS, fastest" }).first()).toBeAttached();
  });
});
