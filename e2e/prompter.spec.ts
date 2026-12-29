import type { Page } from "@playwright/test";
import { calls, emit, expect, open, test } from "./fixtures";

const SCRIPT = "Hello there everyone. [pause] Welcome to the demo.\n---\nThis is page two.";
const next = (page: Page) => page.locator('[aria-current="true"]');
const at = (position: number) => ({ position, paused: false, speaking: true, error: null });
const LIST = "Pricing\nWhy we built it\nLive demo";

test.describe("prompter window", () => {
  test("waits for Start, lights the next word and dims what's been read", async ({ page }) => {
    await open(page, "prompter", { script: SCRIPT });
    await expect(next(page)).toHaveText("Hello");
    expect(await calls(page, "prompter_control")).toEqual([]);
    await page.getByRole("button", { name: "Start", exact: true }).click();
    expect(await calls(page, "prompter_control")).toEqual([{ action: "toggle" }]);

    await emit(page, "prompter-progress", at(3));
    await expect(next(page)).toHaveText("[pause]");
    await expect(page.locator("[data-read]")).toHaveText(["Hello", "there", "everyone."]);
    await expect(page.getByLabel("Hearing you")).toBeVisible();
  });

  test("shows one page at a time", async ({ page }) => {
    await open(page, "prompter", { script: SCRIPT });
    const text = page.getByLabel("Script");
    await expect(text).not.toContainText("page two");
    await emit(page, "prompter-progress", at(8));
    await expect(text).toContainText("This is page two.");
    await expect(text).not.toContainText("Hello");
    await expect(page.getByText("2/2")).toBeVisible();
  });

  test("keys drive it and a click jumps", async ({ page }) => {
    await open(page, "prompter", { script: SCRIPT });
    await expect(next(page)).toHaveText("Hello");
    for (const key of ["Space", "ArrowLeft", "PageDown", "Escape"]) await page.keyboard.press(key);
    expect(await calls(page, "prompter_control")).toEqual(
      ["toggle", "back", "next_page", "close"].map((action) => ({ action })),
    );
    await page.getByText("Welcome").click();
    expect(await calls(page, "prompter_jump")).toEqual([{ position: 4 }]);
    await expect(next(page)).toHaveText("Welcome");
  });

  test("shows why it couldn't start", async ({ page }) => {
    await open(page, "prompter", { script: SCRIPT });
    await emit(page, "prompter-progress", { position: 0, paused: true, speaking: false, error: "No microphone." });
    const alert = page.getByRole("alert");
    await expect(alert).toHaveText("No microphone.");
    // In the text is not enough: the controls mustn't be drawn over it.
    const onTop = await alert.evaluate((el) => {
      const box = el.getBoundingClientRect();
      return document.elementFromPoint(box.x + box.width / 2, box.y + box.height / 2) === el;
    });
    expect(onTop).toBe(true);
  });
});

test.describe("prompter checklist", () => {
  test("strikes through what's covered and says what's judging", async ({ page }) => {
    await open(page, "prompter", { checklist: LIST });
    const items = page.getByLabel("Script").getByRole("button");
    await expect(items).toHaveText(["○Pricing", "○Why we built it", "○Live demo"]);
    await expect(next(page)).toHaveText("Pricing");

    await emit(page, "prompter-progress", { ...at(0), ticked: [1], checking: "checking with qwen" });
    await expect(items.nth(1)).toHaveAttribute("aria-pressed", "true");
    await expect(page.getByText("Why we built it")).toHaveCSS("text-decoration-line", "line-through");
    await expect(page.getByText("1 of 3")).toBeVisible();
    await expect(page.getByText("checking with qwen")).toBeVisible();

    await emit(page, "prompter-progress", { ...at(0), ticked: [1, 0, 2], checking: "" });
    await expect(page.getByText("Done")).toBeVisible();
    // Once any scrolling has settled, the finished list is still there to see.
    await page.waitForTimeout(800);
    await expect(page.getByRole("button", { name: "Live demo" })).toBeInViewport();
  });

  test("a click ticks and unticks an item", async ({ page }) => {
    await open(page, "prompter", { checklist: LIST });
    const demo = page.getByRole("button", { name: "Live demo" });
    await demo.click();
    await expect(demo).toHaveAttribute("aria-pressed", "true");
    await demo.click();
    await expect(demo).toHaveAttribute("aria-pressed", "false");
    expect(await calls(page, "prompter_jump")).toEqual([{ position: 2 }, { position: 2 }]);
    await expect(page.getByRole("button", { name: "Tick the next" })).toBeVisible();
  });

  test("keeps its own text and is read as a list", async ({ page }) => {
    await page.clock.install();
    await open(page, "settings");
    await page.getByRole("button", { name: "Prompter", exact: true }).click();
    await page.getByRole("textbox", { name: "Script" }).fill("Read this out.");
    // Stops the delayed save from going by itself: showing has to send it.
    await page.clock.pauseAt(new Date(Date.now() + 60_000));
    await page.getByRole("combobox", { name: "Mode", exact: true }).selectOption("checklist");
    const list = page.getByRole("textbox", { name: "Checklist" });
    await expect(list).toHaveValue("");
    await list.fill(LIST);
    await expect(page.getByRole("checkbox", { name: /local AI model/ })).toBeChecked();
    await expect(page.getByLabel("Speed")).toBeHidden();
    await page.getByRole("button", { name: "Show prompter" }).click();
    await expect.poll(() => calls(page, "prompter_load")).toEqual([{ text: LIST }]);
    // The mode was saved before the list was sent, or it'd be read as a script.
    const sent = await page.evaluate(() =>
      window.__dw!.calls.map((c) => c.cmd).filter((c) => c === "set_prompter_settings" || c === "prompter_load"),
    );
    expect(sent).toEqual(["set_prompter_settings", "prompter_load"]);
    expect(await calls(page, "set_prompter_settings")).toEqual([
      { settings: expect.objectContaining({ mode: "checklist", use_model: true }) },
    ]);

    await page.clock.resume();
    await page.getByRole("combobox", { name: "Mode", exact: true }).selectOption("follow");
    await expect(page.getByRole("textbox", { name: "Script" })).toHaveValue("Read this out.");
  });
});

test.describe("prompter settings", () => {
  test("sends the script and saves how it scrolls", async ({ page }) => {
    await open(page, "settings");
    await page.getByRole("button", { name: "Prompter", exact: true }).click();
    const show = page.getByRole("button", { name: "Show prompter" });
    await expect(show).toBeDisabled();
    await page.getByRole("textbox", { name: "Script" }).fill("Read this out.");
    await show.click();
    expect(await calls(page, "prompter_load")).toEqual([{ text: "Read this out." }]);

    await expect(page.getByRole("checkbox", { name: /Only my voice/ })).toBeDisabled();
    await page.getByRole("combobox", { name: "Mode", exact: true }).selectOption("steady");
    await expect(page.getByLabel("Speed")).toBeVisible();
    await expect
      .poll(() => calls(page, "set_prompter_settings"))
      .toEqual([{ settings: expect.objectContaining({ mode: "steady", placement: "notch" }) }]);
  });

  test("opens a script file and reports a refusal", async ({ page }) => {
    await open(page, "settings", { failing: { prompter_load: "There's nothing to read in that script." } });
    await page.getByRole("button", { name: "Prompter", exact: true }).click();
    await page
      .getByLabel("Open script file")
      .setInputFiles({ name: "talk.md", mimeType: "text/markdown", buffer: Buffer.from("[pause]") });
    await expect(page.getByRole("textbox", { name: "Script" })).toHaveValue("[pause]");
    await page.getByRole("button", { name: "Show prompter" }).click();
    await expect(page.getByRole("alert")).toHaveText("There's nothing to read in that script.");
  });
});
