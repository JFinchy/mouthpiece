import type { Page } from "@playwright/test";
import { calls, expect, open, test } from "./fixtures";

test.use({ viewport: { width: 280, height: 360 } });

const drags = (page: Page) => calls(page, "plugin:window|start_dragging");

// The flyout opens on hover and moves things; settle it before measuring.
// Pointed at the middle of the left edge, which is inside even a round
// widget (a corner isn't).
async function settle(page: Page) {
  const box = (await page.locator("main").first().boundingBox())!;
  await page.mouse.move(box.x + 6, box.y + box.height / 2);
  await page.waitForTimeout(400);
}

test.describe("dragging the widget", () => {
  for (const widgetMode of ["compact", "detailed", "pill", "minimal", "stacked"] as const) {
    test(`${widgetMode}: the edge drags, a still press on a button clicks, a moving one drags`, async ({ page }) => {
      await open(page, "widget", { widgetMode });
      await settle(page);
      const main = page.locator("main").first();
      const box = (await main.boundingBox())!;

      // Padding at the very edge used to be dead space.
      await page.mouse.move(box.x + 2, box.y + box.height / 2);
      await page.mouse.down();
      await page.mouse.up();
      expect(await drags(page)).toHaveLength(1);

      // A press that stays put is a click: it records, no drag.
      const record = page.getByRole("button", { name: "Start recording" });
      const rb = (await record.boundingBox())!;
      await page.mouse.move(rb.x + rb.width / 2, rb.y + rb.height / 2);
      await page.mouse.down();
      await page.mouse.move(rb.x + rb.width / 2 + 2, rb.y + rb.height / 2);
      await page.mouse.up();
      expect(await drags(page)).toHaveLength(1);
      expect(await calls(page, "toggle_recording_command")).toHaveLength(1);

      // Moving past the threshold while pressed drags instead of clicking.
      await page.mouse.move(rb.x + rb.width / 2, rb.y + rb.height / 2);
      await page.mouse.down();
      await page.mouse.move(rb.x + rb.width / 2 + 12, rb.y + rb.height / 2, { steps: 3 });
      await page.mouse.up();
      expect(await drags(page)).toHaveLength(2);
      expect(await calls(page, "toggle_recording_command")).toHaveLength(1);
    });
  }

  test("the notch stays put under the menu bar", async ({ page }) => {
    await open(page, "widget", { widgetMode: "notch" });
    const box = (await page.locator("main").first().boundingBox())!;
    await page.mouse.move(box.x + box.width / 2, box.y + 4);
    await page.mouse.down();
    await page.mouse.up();
    expect(await drags(page)).toHaveLength(0);
  });
});
