import { calls, expect, open, test } from "./fixtures";

test.use({ viewport: { width: 880, height: 720 } });

test.describe("Cohere Nano", () => {
  test("is listed with the speech models, downloads and can be made active", async ({ page }) => {
    await open(page, "settings");
    await page.locator(".dw-sidebar").getByRole("button", { name: "Speech model", exact: true }).click();
    const row = page.getByRole("listitem").filter({ hasText: "Cohere Nano (English) — most accurate, fast" });
    await expect(row).toContainText("528MB");
    await expect(row).toContainText("only near-spellings are corrected afterwards");
    await expect(row).not.toContainText("Managed by macOS");

    await row.getByRole("button", { name: "Download" }).click();
    expect(await calls(page, "download_model")).toEqual([{ id: "cohere-nano" }]);
    await row.getByRole("button", { name: "Use" }).click();
    expect(await calls(page, "set_active_model")).toEqual([{ id: "cohere-nano" }]);
    await expect(row.getByText("Active")).toBeVisible();
  });

  test("on a new install, the default it hasn't downloaded yet can be downloaded", async ({ page }) => {
    await open(page, "settings", { activeModel: "cohere-nano" });
    await page.locator(".dw-sidebar").getByRole("button", { name: "Speech model", exact: true }).click();
    const row = page.getByRole("listitem").filter({ hasText: "Cohere Nano (English) — most accurate, fast" });
    await expect(row.getByText("Active")).toHaveCount(0);
    await row.getByRole("button", { name: "Download" }).click();
    expect(await calls(page, "download_model")).toEqual([{ id: "cohere-nano" }]);
    await expect(row.getByText("Active")).toBeVisible();
  });

  test("can be picked as a mode's model", async ({ page }) => {
    await open(page, "settings");
    await page.locator(".dw-sidebar").getByRole("button", { name: "Modes & LLM", exact: true }).click();
    await expect(
      page.getByRole("option", { name: "Cohere Nano (English) — most accurate, fast" }).first(),
    ).toBeAttached();
  });
});
