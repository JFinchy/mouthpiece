import type { Page } from "@playwright/test";
import { calls, emit, expect, open, test } from "./fixtures";

test.use({ viewport: { width: 280, height: 360 } });

// Hovering opens the flyout, which in a tall browser viewport moves the
// vertically-centered record button (the real window grows downward
// instead). Settle the hover first so the click lands.
async function clickRecord(page: Page) {
  await page.locator("main").hover();
  await page.getByRole("button", { name: "Start recording" }).click();
}

test.describe("widget", () => {
  test("idle widget is ready and names the mic", async ({ page, consoleErrors: _ }) => {
    await open(page, "widget");
    await expect(page.getByText("Ready")).toBeVisible();
    await expect(page.getByRole("button", { name: "Start recording" })).toHaveAttribute(
      "title",
      /Mic: MacBook Pro Microphone/,
    );
  });

  test("a full dictation walks through every phase @csp", async ({ page, consoleErrors: _ }) => {
    await open(page, "widget");
    await clickRecord(page);
    await expect.poll(() => calls(page, "toggle_recording_command")).toHaveLength(1);

    await emit(page, "recording-started");
    await expect(page.getByTestId("level-meter")).toBeVisible();
    await emit(page, "audio-level", 0.8);

    await emit(page, "recording-stopped", "/tmp/x.wav");
    await expect(page.getByRole("button", { name: "Stop recording" })).toBeDisabled();
    await expect(page.getByText("Transcribing…")).toBeVisible();

    await emit(page, "refining-started", "qwen3.5:4b");
    await expect(page.getByRole("progressbar", { name: "Refining" })).toBeVisible();

    await emit(page, "transcript-ready", "Ship it.");
    await expect(page.getByText("Pasted")).toBeVisible();
    await expect(page.getByText("Ready")).toBeVisible({ timeout: 4000 });
  });

  test("a clipboard or OCR notice leaves a live dictation recording", async ({ page, consoleErrors: _ }) => {
    await open(page, "widget");
    await emit(page, "recording-started");
    await emit(page, "widget-notice", { message: "Added to Pocket", error: false });
    await expect(page.getByRole("button", { name: "Stop recording" })).toBeEnabled();
    await expect(page.getByTestId("level-meter")).toBeVisible();
  });

  test("a silent mic is called out while recording and clears when sound returns", async ({
    page,
    consoleErrors: _,
  }) => {
    await open(page, "widget");
    await emit(page, "recording-started");
    await emit(page, "mic-silent", "No sound from Microsoft Teams Audio. Check it's on and unmuted.");
    await expect(page.getByText("No sound", { exact: true })).toBeVisible();
    await expect(page.getByTestId("level-meter")).toHaveCount(0);

    await emit(page, "mic-silent-cleared");
    await expect(page.getByText("No sound", { exact: true })).toHaveCount(0);
    await expect(page.getByTestId("level-meter")).toBeVisible();
  });

  test("a silent mic offers the others, during and after the recording", async ({ page, consoleErrors: _ }) => {
    await open(page, "widget");
    await emit(page, "recording-started");
    await emit(page, "mic-silent", "No sound from Jake’s AirPods #2. Is it muted? Switch mics to keep going.");
    await page.locator("main").hover();
    await page.getByTestId("switch-mic").click();
    await expect.poll(() => calls(page, "show_mic_menu")).toHaveLength(1);

    // Picked from the menu (or swapped automatically): the warning goes.
    await emit(page, "mic-switched", { from: "Jake’s AirPods #2", to: "MacBook Pro Microphone" });
    await expect(page.getByTestId("switch-mic")).toHaveCount(0);
    await expect(page.getByTestId("recording-elapsed")).toContainText("Mic switched");

    await emit(page, "recording-stopped", "/tmp/x.wav");
    await emit(page, "mic-dead");
    await emit(page, "transcript-error", "Jake’s AirPods #2 sent no audio. Switch mics, or check it isn't muted.");
    await expect(page.getByTestId("switch-mic")).toBeVisible();
    await emit(page, "recording-started");
    await expect(page.getByTestId("switch-mic")).toHaveCount(0);
  });

  test("a silent mic in the pill still offers the others", async ({ page, consoleErrors: _ }) => {
    await page.setViewportSize({ width: 156, height: 34 });
    await open(page, "widget", { widgetMode: "pill" });
    await emit(page, "recording-started");
    await emit(page, "mic-silent", "No sound from Jake’s AirPods #2.");
    await expect(page.getByTestId("switch-mic")).toBeVisible();
    await page.getByTestId("switch-mic").click();
    await expect.poll(() => calls(page, "show_mic_menu")).toHaveLength(1);
  });

  for (const style of ["pill", "notch", "minimal", "caption", "detailed", "compact", "stacked"] as const) {
    test(`the ${style} style opens the widget menu on right-click`, async ({ page, consoleErrors: _ }) => {
      await open(page, "widget", { widgetMode: style });
      await page.locator("main").click({ button: "right" });
      await expect.poll(() => calls(page, "show_widget_menu")).toHaveLength(1);
    });
  }

  test("the pill shows a menu button on hover", async ({ page, consoleErrors: _ }) => {
    await page.setViewportSize({ width: 156, height: 34 });
    await open(page, "widget", { widgetMode: "pill" });
    await page.mouse.move(150, 300);
    await expect(page.getByTestId("widget-menu")).toBeHidden();
    await page.locator("main").hover();
    await page.getByTestId("widget-menu").click();
    await expect.poll(() => calls(page, "show_widget_menu")).toHaveLength(1);
  });

  test("choices made in the native menu show in the hover panel", async ({ page, consoleErrors: _ }) => {
    await open(page, "widget");
    await emit(page, "mic-mode-changed", true);
    await emit(page, "next-mode-changed", "Terminal");
    await page.locator("main").hover();
    await expect(page.getByRole("button", { name: "Voice Isolation" })).toHaveClass(/sel/);
    await expect(page.getByRole("button", { name: "Terminal", exact: true })).toHaveClass(/sel/);
  });

  test("errors from the pipeline are shown, then fade back to ready", async ({ page, consoleErrors: _ }) => {
    await open(page, "widget");
    await emit(page, "recording-started");
    await emit(page, "recording-stopped", "/tmp/x.wav");
    await emit(page, "transcript-error", "no speech detected");
    await expect(page.getByText("no speech detected")).toBeVisible();
  });

  test("hovering lists every mic and switching one updates the highlight @csp", async ({
    page,
    consoleErrors: _,
  }) => {
    await open(page, "widget");
    await page.locator("main").hover();
    await expect(page.getByText("Microphone", { exact: true })).toBeVisible();
    const airhug = page.getByRole("button", { name: "AIRHUG 28" });
    await expect(airhug).not.toHaveClass(/\bsel\b/);

    await airhug.click();
    await expect.poll(() => calls(page, "set_input_device")).toEqual([{ name: "AIRHUG 28" }]);
    await expect(airhug).toHaveClass(/\bsel\b/);
  });

  test("errors read as a headline and detail, and the small styles grow to show them", async ({
    page,
    consoleErrors: _,
  }) => {
    await open(page, "widget", { widgetMode: "pill" });
    await emit(page, "recording-started");
    await emit(page, "recording-stopped", "/tmp/x.wav");
    await emit(page, "transcript-error", "no speech detected. Check that the right microphone is selected (os error 2)");
    const note = page.getByTestId("error-note");
    await expect(note).toBeVisible();
    await expect(note.locator(".dw-error-headline")).toHaveText("No speech detected");
    await expect(note.locator(".dw-error-detail")).toHaveText("Check that the right microphone is selected.");
    await expect
      .poll(async () => (await calls(page, "set_widget_size")).some((size) => (size as { width: number }).width === 280))
      .toBe(true);
  });

  // Every style offers the same hover menu; the small ones grow into the
  // Compact layout while it's open, and go back when the mouse leaves.
  for (const style of ["minimal", "pill", "compact", "stacked", "notch", "caption", "detailed"] as const) {
    test(`hovering the ${style} widget opens the menu and picks a mic`, async ({ page, consoleErrors: _ }) => {
      await open(page, "widget", { widgetMode: style });
      await page.locator("main").hover();
      const flyout = page.getByTestId("widget-flyout");
      await expect(flyout).toBeVisible();
      await flyout.getByRole("button", { name: "AIRHUG 28" }).click();
      await expect.poll(() => calls(page, "set_input_device")).toEqual([{ name: "AIRHUG 28" }]);
      await page.mouse.move(2000, 2000);
      await expect(flyout).toBeHidden();
    });
  }

  test("Voice Isolation in the hover menu switches and follows changes made elsewhere", async ({
    page,
    consoleErrors: _,
  }) => {
    await open(page, "widget");
    await page.locator("main").hover();
    const isolation = page.getByRole("button", { name: "Voice Isolation" });
    const standard = page.getByRole("button", { name: "Standard" });
    await isolation.click();
    await expect.poll(() => calls(page, "set_isolated_voice_enabled")).toEqual([{ enabled: true }]);
    await expect(isolation).toHaveClass(/\bsel\b/);
    // Switched off in Settings > Speech model.
    await emit(page, "mic-mode-changed", false);
    await expect(standard).toHaveClass(/\bsel\b/);
  });

  // Regression: picking a mic mid-recording only saved it for the next
  // recording, so the menu kept highlighting the old mic and nothing
  // happened. A real switch takes a moment, so the picked row has to show
  // it took straight away.
  test("picking a mic while recording highlights it at once, then switches", async ({
    page,
    consoleErrors: _,
  }) => {
    await open(page, "widget", {
      devices: ["iPhone Microphone", "Yeti Stereo Microphone"],
      deviceStatus: { kind: "preferred", using: "iPhone Microphone" },
      micSwitchMs: 800,
    });
    await emit(page, "recording-started");
    await page.locator("main").hover();
    const yeti = page.getByRole("button", { name: "Yeti Stereo Microphone" });
    const iphone = page.getByRole("button", { name: "iPhone Microphone" });
    await expect(iphone).toHaveClass(/\bsel\b/);

    await yeti.click();
    await expect(yeti).toHaveClass(/\bsel\b/, { timeout: 300 });
    await expect(iphone).not.toHaveClass(/\bsel\b/);
    await expect.poll(() => calls(page, "set_input_device")).toEqual([{ name: "Yeti Stereo Microphone" }]);
    // Still highlighted once the backend reports the switch.
    await expect(yeti).toHaveClass(/\bsel\b/);
    await expect.poll(() => page.evaluate(() => window.__dw!.state.deviceStatus)).toEqual({
      kind: "preferred",
      using: "Yeti Stereo Microphone",
    });
  });

  // Regression: the first, slower pick finishing cleared the pending
  // highlight, so it jumped back to the first mic while the second switched.
  test("two quick mic picks keep the second one highlighted", async ({ page, consoleErrors: _ }) => {
    await open(page, "widget", {
      devices: ["iPhone Microphone", "Yeti Stereo Microphone", "AIRHUG 28"],
      deviceStatus: { kind: "preferred", using: "iPhone Microphone" },
      micSwitchMs: 800,
    });
    await emit(page, "recording-started");
    await page.locator("main").hover();
    const yeti = page.getByRole("button", { name: "Yeti Stereo Microphone" });
    const airhug = page.getByRole("button", { name: "AIRHUG 28" });
    await yeti.click();
    await page.waitForTimeout(300);
    await airhug.click();
    await expect(airhug).toHaveClass(/\bsel\b/);
    // From here on, Yeti's row must never light up again, even when its
    // (earlier, slower) switch reports in before AIRHUG's.
    await yeti.evaluate((el) => {
      const w = window as unknown as { yetiLit: boolean };
      w.yetiLit = false;
      new MutationObserver(() => {
        if (/\bsel\b/.test(el.className)) w.yetiLit = true;
      }).observe(el, { attributes: true, attributeFilter: ["class"] });
    });
    await expect
      .poll(() => page.evaluate(() => window.__dw!.state.deviceStatus))
      .toEqual({ kind: "preferred", using: "AIRHUG 28" });
    await expect(airhug).toHaveClass(/\bsel\b/);
    expect(await page.evaluate(() => (window as unknown as { yetiLit: boolean }).yetiLit)).toBe(false);
  });

  // Regression: Minimal's dot stopped pulsing after the hover menu had been
  // open, because the dot it animated was the one from before the menu.
  test("Minimal's record dot keeps pulsing after the hover menu closes", async ({ page, consoleErrors: _ }) => {
    await open(page, "widget", { widgetMode: "minimal" });
    await emit(page, "recording-started");
    await page.locator("main").hover();
    await expect(page.getByTestId("widget-flyout")).toBeVisible();
    await page.mouse.move(2000, 2000);
    await expect(page.getByTestId("widget-flyout")).toBeHidden();
    const dot = page.getByRole("button", { name: "Stop recording" }).locator("span").first();
    await emit(page, "audio-level", 0.8);
    await expect.poll(() => dot.evaluate((el) => (el as HTMLElement).style.transform)).toMatch(/scale\(1\.4/);
  });

  test("a mic that fails to switch goes back to the real one and says so", async ({ page, consoleErrors }) => {
    await open(page, "widget", {
      devices: ["iPhone Microphone", "Yeti Stereo Microphone"],
      deviceStatus: { kind: "preferred", using: "iPhone Microphone" },
      failing: { set_input_device: "The device isn't available." },
    });
    await page.locator("main").hover();
    await page.getByRole("button", { name: "Yeti Stereo Microphone" }).click();
    await expect(page.getByRole("button", { name: "iPhone Microphone" })).toHaveClass(/\bsel\b/);
    await expect(page.getByText(/switch microphone/i)).toBeVisible();
    consoleErrors.length = 0;
  });

  test("a missing preferred mic is visible, not silent", async ({ page, consoleErrors: _ }) => {
    await open(page, "widget", {
      devices: ["MacBook Pro Microphone"],
      deviceStatus: { kind: "fallback", wanted: "AIRHUG 28", using: "MacBook Pro Microphone" },
    });
    await expect(page.getByText("Using MacBook Pro Microphone")).toBeVisible();
    await page.locator("main").hover();
    await expect(page.getByRole("button", { name: "AIRHUG 28 (not connected)" })).toBeDisabled();
    await expect(page.getByRole("button", { name: "MacBook Pro Microphone" })).toHaveClass(/\bsel\b/);
  });

  test("a fresh install says what's missing and opens Settings", async ({ page, consoleErrors: _ }) => {
    await open(page, "widget", {
      readiness: [
        {
          id: "model",
          level: "error",
          title: "Download a speech model",
          detail: "Base (English) isn't downloaded yet.",
          fix: "download_model",
        },
      ],
    });
    const setup = page.getByTestId("widget-setup");
    await expect(setup).toHaveText("Finish setup");
    await expect(setup).toHaveAttribute("title", /Download a speech model/);
    await page.locator("main").hover();
    await setup.click();
    await expect.poll(() => calls(page, "open_settings")).toHaveLength(1);
  });

  test("a rejected action is reported in the widget", async ({ page }) => {
    await open(page, "widget", { failing: { toggle_recording_command: "mic busy" } });
    await clickRecord(page);
    await expect(page.getByText("Couldn't start recording: mic busy")).toBeVisible();
  });

  test("detailed mode explains a blocking setup problem", async ({ page, consoleErrors: _ }) => {
    await open(page, "widget", {
      widgetMode: "detailed",
      readiness: [
        {
          id: "paste",
          level: "error",
          title: "Allow pasting",
          detail: "Mouthpiece needs Accessibility permission.",
          fix: "grant_accessibility",
        },
      ],
    });
    await expect(page.getByText("Allow pasting. Mouthpiece needs Accessibility permission.")).toBeVisible();
  });

  test("transcription shows a percentage and a filling bar", async ({ page, consoleErrors: _ }) => {
    await open(page, "widget");
    await emit(page, "recording-started");
    await emit(page, "recording-stopped", "/tmp/x.wav");
    await emit(page, "transcribe-progress", 37);
    const bar = page.getByRole("progressbar", { name: "Transcribing" });
    await expect(bar).toHaveAttribute("aria-valuenow", "37");
    await expect(bar).toContainText("37%");
    await emit(page, "transcribe-progress", 82);
    await expect(bar).toHaveAttribute("aria-valuenow", "82");

    await emit(page, "transcript-ready", "Ship it.");
    await expect(bar).toHaveCount(0);
  });

  for (const mode of ["compact", "pill"] as const) {
    test(`${mode}: without the LLM, Transcribing fills the whole bar`, async ({ page, consoleErrors: _ }) => {
      await open(page, "widget", { widgetMode: mode });
      const bar = page.getByRole("progressbar", { name: "Transcribing" });

      // A mode that can refine keeps room for the Refining half.
      await emit(page, "recording-started");
      await emit(page, "refine-expected", true);
      await emit(page, "recording-stopped", "/tmp/x.wav");
      await emit(page, "transcribe-progress", 40);
      await expect(bar.getByTestId("refine-segment")).toHaveCount(1);
      await emit(page, "transcript-ready", "Ship it.");

      // LLM off for this mode: just Transcribing, full width.
      await emit(page, "recording-started");
      await emit(page, "refine-expected", false);
      await emit(page, "recording-stopped", "/tmp/x.wav");
      await emit(page, "transcribe-progress", 40);
      await expect(bar).toBeVisible();
      await expect(bar.getByTestId("refine-segment")).toHaveCount(0);

      // A spoken "generate boilerplate" still uses the LLM: the split comes back.
      await emit(page, "refining-started", "qwen3.5:4b");
      const refine = page.getByRole("progressbar", { name: "Refining" });
      await expect(refine.getByTestId("refine-segment")).toHaveCount(1);
    });
  }

  test("minimal mode fills a ring while transcribing", async ({ page, consoleErrors: _ }) => {
    await open(page, "widget", { widgetMode: "minimal" });
    await emit(page, "recording-started");
    await emit(page, "recording-stopped", "/tmp/x.wav");
    await emit(page, "transcribe-progress", 50);
    await expect(page.getByTestId("transcribe-progress-ring")).toBeVisible();
  });

  test("recording shows elapsed time", async ({ page, consoleErrors: _ }) => {
    await open(page, "widget");
    await emit(page, "recording-started");
    await expect(page.getByTestId("recording-elapsed")).toHaveText("0:00");
    await expect(page.getByTestId("recording-elapsed")).toHaveText("0:01", { timeout: 3000 });
  });

  test("detailed mode shows the live transcript while recording and clears it on stop", async ({
    page,
    consoleErrors: _,
  }) => {
    await open(page, "widget", { widgetMode: "detailed" });
    await emit(page, "recording-started");
    await expect(page.getByTestId("live-transcript")).toHaveCount(0);

    await emit(page, "live-transcript", "Refactor the auth middleware.");
    await expect(page.getByTestId("live-transcript")).toHaveText("Refactor the auth middleware.");

    await emit(page, "live-transcript", "Refactor the auth middleware. Then run the migration.");
    await expect(page.getByTestId("live-transcript")).toContainText("Then run the migration.");

    await emit(page, "recording-stopped", "/tmp/x.wav");
    await expect(page.getByTestId("live-transcript")).toHaveCount(0);
  });

  test("compact mode keeps the live transcript out of the small widget", async ({ page, consoleErrors: _ }) => {
    await open(page, "widget");
    await emit(page, "recording-started");
    await emit(page, "live-transcript", "Refactor the auth middleware.");
    await expect(page.getByTestId("level-meter")).toBeVisible();
    await expect(page.getByText("Refactor the auth middleware.")).toHaveCount(0);
  });

  test("detailed mode names the real hotkey", async ({ page, consoleErrors: _ }) => {
    await open(page, "widget", { widgetMode: "detailed" });
    await expect(page.getByText(/Press ⇧⌘Space or click the button to start/)).toBeVisible();
  });

  test("LLM refining is its own stage: violet, sparkle, its own percentage", async ({
    page,
    consoleErrors: _,
  }) => {
    await open(page, "widget");
    await emit(page, "recording-started");
    await emit(page, "recording-stopped", "/tmp/x.wav");
    await emit(page, "transcribe-progress", 100);
    const transcribe = page.getByRole("progressbar", { name: "Transcribing" });
    await expect(transcribe).toBeVisible();

    await emit(page, "refining-started", "qwen3.5:4b");
    await expect(transcribe).toHaveCount(0);
    const refine = page.getByRole("progressbar", { name: "Refining" });
    await expect(refine).toHaveAttribute("title", /^Cleaning up with qwen3\.5:4b\./);
    await emit(page, "refine-progress", 40);
    await expect(refine).toHaveAttribute("aria-valuenow", "40");
    await expect(refine).toContainText("40%");
    // Violet (--dw-refine), not the amber transcribe accent.
    await expect(refine.locator(".dw-shimmer")).toHaveCSS("background-color", "rgb(167, 139, 250)");

    await emit(page, "transcript-ready", "Done.");
    await expect(refine).toHaveCount(0);
  });

  test("boilerplate refining without progress shows an indeterminate bar", async ({
    page,
    consoleErrors: _,
  }) => {
    await open(page, "widget");
    await emit(page, "recording-started");
    await emit(page, "recording-stopped", "/tmp/x.wav");
    await emit(page, "refining-started", "qwen3.5:4b");
    const refine = page.getByRole("progressbar", { name: "Refining" });
    await expect(refine).toBeVisible();
    await expect(refine).not.toContainText("%");
  });

  test("clicking the refining bar pastes as-is", async ({ page, consoleErrors: _ }) => {
    await open(page, "widget");
    await emit(page, "recording-started");
    await emit(page, "recording-stopped", "/tmp/x.wav");
    await emit(page, "refining-started", "qwen3.5:4b");
    const refine = page.getByRole("progressbar", { name: "Refining" });
    await expect(refine).toHaveAttribute("title", /Click to paste as-is \(⌥⇧⌘Space\)/);
    await page.locator("main").hover();
    await refine.click();
    await expect.poll(() => calls(page, "paste_as_is_command")).toHaveLength(1);
  });

  test("Esc pauses, then the widget offers resume, transcribe and delete", async ({ page, consoleErrors: _ }) => {
    await open(page, "widget");
    await emit(page, "recording-started");
    // Entering the widget opens its hover menu, which moves the row.
    await page.getByTestId("pause-dictation").hover();
    await page.getByTestId("pause-dictation").click();
    await expect.poll(() => calls(page, "pause_dictation")).toHaveLength(1);
    const controls = page.getByRole("group", { name: "Recording paused" });
    await expect(controls).toBeVisible();
    await expect(page.getByTestId("pause-dictation")).toHaveCount(0);

    await controls.getByRole("button", { name: "Resume" }).click();
    await expect.poll(() => calls(page, "resume_dictation")).toHaveLength(1);
    await expect(controls).toHaveCount(0);
    await expect(page.getByTestId("pause-dictation")).toBeVisible();

    // The backend pauses on Esc and tells the widget.
    await emit(page, "dictation-paused");
    await controls.getByRole("button", { name: "Transcribe" }).click();
    await expect.poll(() => calls(page, "toggle_recording_command")).toHaveLength(1);

    await emit(page, "dictation-paused");
    await controls.getByRole("button", { name: "Delete" }).click();
    await expect.poll(() => calls(page, "delete_dictation")).toHaveLength(1);
    await expect(page.getByText("Recording deleted")).toBeVisible();
    await expect(controls).toHaveCount(0);
  });

  test("Esc on an empty recording closes it without a message", async ({ page, consoleErrors: _ }) => {
    await open(page, "widget", { widgetMode: "detailed" });
    await emit(page, "recording-started");
    await expect(page.getByTestId("pause-dictation")).toBeVisible();
    await emit(page, "dictation-discarded", "empty");
    await expect(page.getByTestId("pause-dictation")).toHaveCount(0);
    await expect(page.getByText("Recording deleted")).toHaveCount(0);
    await expect(page.getByTestId("paused-hint")).toHaveCount(0);
  });

  test("the paused choices show their keys", async ({ page, consoleErrors: _ }) => {
    await open(page, "widget", { widgetMode: "detailed" });
    await emit(page, "recording-started");
    await emit(page, "dictation-paused");
    await expect(page.getByTestId("paused-resume")).toContainText("⇧Esc");
    await expect(page.getByTestId("paused-transcribe")).toContainText("⇧⌘Space");
    await expect(page.getByTestId("paused-delete")).toContainText("Esc");
    await expect(page.getByTestId("paused-hint")).toBeVisible();
    await emit(page, "recording-stopped", "/tmp/x.wav");
    await expect(page.getByTestId("paused-hint")).toHaveCount(0);
  });

  // Pill, Notch and Minimal have no room for three buttons, so they show
  // the Compact layout while paused, keys included.
  for (const style of ["pill", "notch", "minimal"] as const) {
    test(`the ${style} widget shows the paused choices and their keys`, async ({ page, consoleErrors: _ }) => {
      await open(page, "widget", { widgetMode: style });
      await emit(page, "recording-started");
      await emit(page, "dictation-paused");
      await expect(page.getByTestId("paused-resume")).toContainText("⇧Esc");
      await page.getByTestId("paused-resume").click();
      await expect.poll(() => calls(page, "resume_dictation")).toHaveLength(1);
    });
  }

  test("cancelling a paste is offered while it's prepared", async ({ page, consoleErrors: _ }) => {
    await open(page, "widget");
    await emit(page, "recording-started");
    await emit(page, "recording-stopped", "/tmp/x.wav");
    await page.getByTestId("cancel-paste").hover();
    await page.getByTestId("cancel-paste").click();
    await expect.poll(() => calls(page, "cancel_paste_command")).toHaveLength(1);
    await emit(page, "dictation-discarded", "cancelled");
    await expect(page.getByText("Paste cancelled")).toBeVisible();
  });

  test("the hover menu switches the widget style", async ({ page, consoleErrors: _ }) => {
    await open(page, "widget");
    await page.locator("main").hover();
    const picker = page.getByTestId("style-picker");
    await expect(picker.getByRole("button", { name: "Compact" })).toHaveAttribute("aria-pressed", "true");
    await picker.getByRole("button", { name: "Notch" }).click();
    await expect.poll(() => calls(page, "set_widget_mode")).toEqual([{ mode: "notch" }]);
  });

  for (const style of ["pill", "notch", "caption", "stacked"] as const) {
    test(`the ${style} style records, shows progress and offers pause`, async ({ page, consoleErrors: _ }) => {
      await open(page, "widget", { widgetMode: style });
      await emit(page, "recording-started");
      await expect(page.getByTestId("pause-dictation")).toBeVisible();
      await emit(page, "dictation-paused");
      await expect(page.getByRole("group", { name: "Recording paused" })).toBeVisible();
      await emit(page, "recording-stopped");
      await emit(page, "transcribe-progress", 40);
      await expect(page.getByTestId("transcribe-progress")).toBeVisible();
      await emit(page, "transcript-ready", "Look at @recording.rs");
      await expect(page.getByTestId("cancel-paste")).toHaveCount(0);
    });
  }

  test("live caption shows your words, then what was pasted", async ({ page, consoleErrors: _ }) => {
    await open(page, "widget", { widgetMode: "caption" });
    await emit(page, "recording-started");
    await emit(page, "live-transcript", "fix the stop path");
    await expect(page.getByTestId("live-transcript")).toContainText("fix the stop path");
    await emit(page, "recording-stopped");
    await emit(page, "transcript-ready", "Fix the stop path.");
    await expect(page.getByTestId("last-pasted")).toHaveText("Fix the stop path.");
  });

  test("without Accessibility the words are copied and the widget offers the fix", async ({ page, consoleErrors: _ }) => {
    await open(page, "widget");
    await emit(page, "recording-stopped", "/tmp/x.wav");
    await emit(page, "paste-needs-access");
    const fix = page.getByTestId("widget-setup");
    await expect(fix).toHaveText("Copied · Allow pasting");
    await expect(fix).toHaveAttribute("title", /on the clipboard: press ⌘V/);
    await expect(fix).toHaveAttribute("title", /switch it off and on again/);
    // Hovering opens the panel, which moves the row: settle it first.
    await page.locator("main").hover();
    await fix.click();
    await expect.poll(() => calls(page, "request_accessibility")).toHaveLength(1);

    await emit(page, "accessibility-granted");
    await expect(page.getByText("Pasting is on")).toBeVisible();
    await expect(page.getByTestId("widget-setup")).toHaveCount(0);
  });

  test("the pill offers the same fix in fewer words", async ({ page, consoleErrors: _ }) => {
    await open(page, "widget", { widgetMode: "pill" });
    await emit(page, "paste-needs-access");
    await expect(page.getByTestId("widget-setup")).toHaveText("Allow pasting");
    await page.getByTestId("widget-setup").click();
    await expect.poll(() => calls(page, "request_accessibility")).toHaveLength(1);
  });

  test("set to show only while dictating, the widget hides once the words are pasted", async ({
    page,
    consoleErrors: _,
  }) => {
    await open(page, "widget", { onlyWhileDictating: true });
    await emit(page, "recording-started");
    await emit(page, "recording-stopped", "/tmp/x.wav");
    await page.waitForTimeout(800);
    expect(await calls(page, "hide_idle_widget")).toHaveLength(0);

    await emit(page, "transcript-ready", "Ship it.");
    await expect.poll(() => calls(page, "hide_idle_widget")).toHaveLength(1);
  });

  test("an error stays up before the widget hides, and it stays put when the setting is off", async ({
    page,
    consoleErrors: _,
  }) => {
    await open(page, "widget", { onlyWhileDictating: true });
    await emit(page, "recording-started");
    await emit(page, "transcript-error", "no speech detected");
    await page.waitForTimeout(1500);
    expect(await calls(page, "hide_idle_widget")).toHaveLength(0);
    await expect.poll(() => calls(page, "hide_idle_widget"), { timeout: 8000 }).toHaveLength(1);

    await emit(page, "widget-only-while-dictating-changed", false);
    await emit(page, "recording-started");
    await emit(page, "transcript-ready", "Ship it.");
    await page.waitForTimeout(1200);
    expect(await calls(page, "hide_idle_widget")).toHaveLength(1);
  });
});
