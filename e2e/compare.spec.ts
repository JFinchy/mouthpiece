import { calls, expect, open, test } from "./fixtures";

test.use({ viewport: { width: 880, height: 720 } });

test.describe("compare mode", () => {
  test("turns on, picks how Superwhisper is started and shows saved runs", async ({ page }) => {
    await open(page, "settings");
    await page.locator(".dw-sidebar").getByRole("button", { name: "Advanced", exact: true }).click();
    const section = page.getByTestId("compare-section");
    await expect(section.getByRole("list", { name: "Apps to compare with" })).toContainText(
      "Wispr Flow: installed, started in hands-free mode",
    );
    await expect(section.getByTestId("compare-runs")).toHaveText("2 runs saved");

    const toggle = section.getByLabel("Also run Superwhisper and Wispr Flow on each dictation");
    await toggle.check();
    expect(await calls(page, "set_compare_enabled")).toEqual([{ enabled: true }]);

    await section.getByLabel("Start and stop Superwhisper with").selectOption("shortcut");
    expect(await calls(page, "set_compare_superwhisper_trigger")).toEqual([{ trigger: "shortcut" }]);
    await expect(section.getByRole("option", { name: "its shortcut (⌥Space)" })).toBeAttached();

    await section.getByRole("button", { name: "Show in Finder" }).click();
    expect(await calls(page, "reveal_comparisons")).toHaveLength(1);
  });
});
