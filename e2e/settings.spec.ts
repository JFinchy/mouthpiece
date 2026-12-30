import { calls, expect, open, test } from "./fixtures";

test.use({ viewport: { width: 880, height: 720 } });

// Sidebar entry, its title, and the tabs on pages that hold two things.
const PAGES: [string, string, string[]?][] = [
  ["Dictation", "Dictation"],
  ["Speech model", "Speech model & voice isolation"],
  ["Vocabulary", "Vocabulary"],
  ["Modes & LLM", "Modes & LLM — formatting by app, local refinement", ["Modes", "LLM"]],
  ["History", "History & usage", ["History", "Insights"]],
  ["Clipboard", "Clipboard — OCR, pockets & paste edits"],
  ["Meetings", "Meetings — transcripts split by speaker"],
  ["Prompter", "Prompter — read a script at the camera"],
  ["Jargon", "Jargon — flash cards for terms and phrases"],
  ["Appearance", "Appearance"],
  ["Integrations", "Integrations — delivery, webhook & coding agents", ["Delivery & webhook", "Coding agents"]],
  ["Advanced", "Advanced"],
  ["About", "About — features & how it works"],
];

test.describe("settings", () => {
  test("every page renders without errors @csp", async ({ page, consoleErrors: _ }) => {
    await open(page, "settings");
    await expect(page.locator(".dw-sidebar .dw-nav-item")).toHaveCount(PAGES.length);
    for (const [nav, title, tabs = []] of PAGES) {
      await page.locator(".dw-sidebar").getByRole("button", { name: nav, exact: true }).click();
      await expect(page.locator(".dw-page-title")).toHaveText(title);
      for (const tab of tabs) {
        await page.getByRole("tab", { name: tab, exact: true }).click();
        await expect(page.getByRole("tab", { name: tab, exact: true })).toHaveAttribute("aria-selected", "true");
      }
    }
    await expect(page.getByTestId("toast")).toHaveCount(0);
  });

  test("pages that were merged keep the tab you chose", async ({ page, consoleErrors: _ }) => {
    await open(page, "settings");
    const sidebar = page.locator(".dw-sidebar");
    for (const group of ["Dictate", "Tools", "App"]) {
      await expect(sidebar.getByRole("group", { name: group })).toBeVisible();
    }
    await sidebar.getByRole("button", { name: "History", exact: true }).click();
    await page.getByRole("tab", { name: "Insights" }).click();
    await sidebar.getByRole("button", { name: "Dictation", exact: true }).click();
    await expect(page.getByRole("tablist")).toHaveCount(0);
    await sidebar.getByRole("button", { name: "History", exact: true }).click();
    await expect(page.getByRole("tab", { name: "Insights" })).toHaveAttribute("aria-selected", "true");
  });

  test("Esc passes through unless switched off", async ({ page, consoleErrors: _ }) => {
    await open(page, "settings");
    await page.locator(".dw-sidebar").getByRole("button", { name: "Dictation", exact: true }).click();
    const pass = page.getByRole("checkbox", { name: /Pass Esc on/ });
    await expect(pass).toBeChecked();
    await pass.uncheck();
    await expect.poll(() => calls(page, "set_esc_passes_through")).toEqual([{ enabled: false }]);
  });

  test("hold to talk starts on and keeping the clipboard starts off", async ({ page, consoleErrors: _ }) => {
    await open(page, "settings");
    const nav = (name: string) => page.locator(".dw-sidebar").getByRole("button", { name, exact: true }).click();

    await nav("Dictation");
    const hold = page.getByRole("checkbox", { name: /Hold the key to talk/ });
    await expect(hold).toBeChecked();
    await hold.uncheck();
    await expect.poll(() => calls(page, "set_hold_to_talk")).toEqual([{ enabled: false }]);

    await nav("Integrations");
    const keep = page.getByRole("checkbox", { name: /Keep my clipboard/ });
    await expect(keep).not.toBeChecked();
    await keep.check();
    await expect.poll(() => calls(page, "set_keep_clipboard")).toEqual([{ enabled: true }]);
  });

  test("Transcribe while you talk is on by default and can be switched off", async ({
    page,
    consoleErrors: _,
  }) => {
    await open(page, "settings");
    await page.locator(".dw-sidebar").getByRole("button", { name: "Speech model", exact: true }).click();
    const toggle = page.getByRole("checkbox", { name: "Transcribe while you talk" });
    await expect(toggle).toBeChecked();

    await toggle.uncheck();
    await expect.poll(() => calls(page, "set_live_transcribe_enabled")).toEqual([{ enabled: false }]);
    await expect(toggle).not.toBeChecked();
  });

  test("the setup checklist stays hidden when everything is ready", async ({ page, consoleErrors: _ }) => {
    await open(page, "settings");
    await expect(page.locator(".dw-page-title")).toHaveText("Dictation");
    await expect(page.getByTestId("readiness-panel")).toHaveCount(0);
  });

  test("a missing model leads straight to the model picker", async ({ page, consoleErrors: _ }) => {
    await open(page, "settings", {
      readiness: [
        { id: "model", level: "error", title: "Download a speech model", detail: "Base (English) isn't downloaded yet.", fix: "download_model" },
        { id: "paste", level: "ok", title: "Pasting allowed", detail: "", fix: null },
      ],
    });
    const panel = page.getByTestId("readiness-panel");
    await expect(panel.getByRole("heading")).toHaveText("Finish setup to start dictating");
    await expect(panel.getByTestId("readiness-paste")).toHaveCount(0);

    await panel.getByRole("button", { name: "Choose a model" }).click();
    await expect(page.locator(".dw-page-title")).toHaveText("Speech model & voice isolation");
  });

  test("the Accessibility fix opens System Settings", async ({ page, consoleErrors: _ }) => {
    await open(page, "settings", {
      readiness: [{ id: "paste", level: "error", title: "Allow pasting", detail: "Needs Accessibility.", fix: "grant_accessibility" }],
    });
    await page.getByRole("button", { name: "Open System Settings" }).click();
    await expect.poll(() => calls(page, "request_accessibility")).toHaveLength(1);
  });

  test("the microphone fixes ask macOS or open its settings", async ({ page, consoleErrors: _ }) => {
    await open(page, "settings", {
      readiness: [
        { id: "mic_access", level: "warn", title: "Allow the microphone", detail: "macOS asks once.", fix: "allow_microphone" },
      ],
    });
    await page.getByRole("button", { name: "Allow microphone" }).click();
    await expect.poll(() => calls(page, "request_microphone_access")).toHaveLength(1);

    await open(page, "settings", {
      readiness: [
        { id: "mic_access", level: "error", title: "Microphone access is off", detail: "Turn it on.", fix: "open_microphone_settings" },
      ],
    });
    await page.getByRole("button", { name: "Open System Settings" }).click();
    await expect.poll(() => calls(page, "open_microphone_settings")).toHaveLength(1);
  });

  test("warnings get a softer heading than blockers", async ({ page, consoleErrors: _ }) => {
    await open(page, "settings", {
      readiness: [{ id: "llm", level: "warn", title: "Ollama isn't running", detail: "No cleanup until it is.", fix: "start_ollama" }],
    });
    await expect(page.getByTestId("readiness-panel").getByRole("heading")).toHaveText("Heads up");
  });

  test("a failed save shows a toast instead of failing silently", async ({ page }) => {
    await open(page, "settings", { failing: { set_vocabulary: "disk full" } });
    await page.locator(".dw-sidebar").getByRole("button", { name: "Vocabulary", exact: true }).click();
    await page.getByPlaceholder("Add a term (e.g. kubectl)").fill("Hammerspoon");
    await page.getByRole("button", { name: "Add", exact: true }).first().click();
    const toast = page.getByTestId("toast");
    await expect(toast).toContainText("Couldn't save your vocabulary");
    await expect(toast).toContainText("Disk full.");
  });

  test("project names can be turned off and show the detected project", async ({ page }) => {
    await open(page, "settings", { projectStatus: { name: "dev-whisper", names: 1240 } });
    await page.locator(".dw-sidebar").getByRole("button", { name: "Vocabulary", exact: true }).click();
    const toggle = page.getByLabel("Use names from your project");
    await expect(toggle).toBeChecked();
    await expect(page.getByTestId("project-status")).toHaveText("Last project: dev-whisper · 1,240 names");
    await toggle.uncheck();
    await expect.poll(() => calls(page, "set_project_names_enabled")).toEqual([{ enabled: false }]);
    await expect(page.getByTestId("project-status")).toHaveCount(0);
  });

  test("AI and Git terms can be turned off and list what's included", async ({ page }) => {
    await open(page, "settings");
    await page.locator(".dw-sidebar").getByRole("button", { name: "Vocabulary", exact: true }).click();
    const toggle = page.getByLabel("Spell AI and Git terms correctly");
    await expect(toggle).toBeChecked();
    await page.getByTestId("ai-terms-list").getByText("What's included").click();
    await expect(page.getByTestId("ai-terms-list")).toContainText("Gemini 4 Argon");
    await toggle.uncheck();
    await expect.poll(() => calls(page, "set_ai_terms_enabled")).toEqual([{ enabled: false }]);
  });

  test("project names say so when no project has been found yet", async ({ page }) => {
    await open(page, "settings");
    await page.locator(".dw-sidebar").getByRole("button", { name: "Vocabulary", exact: true }).click();
    await expect(page.getByTestId("project-status")).toContainText("No project yet");
  });

  test("insights show the typical time to paste @csp", async ({ page, consoleErrors: _ }) => {
    await open(page, "settings");
    await page.locator(".dw-sidebar").getByRole("button", { name: "History", exact: true }).click();
    await page.getByRole("tab", { name: "Insights", exact: true }).click();
    await expect(page.getByText("Time to paste")).toBeVisible();
    await expect(page.getByText("640ms")).toBeVisible();
    await expect(page.getByText(/Slowest 1 in 10: 1\.9s/)).toBeVisible();
  });

  test("the microphone picker opens and switches mics", async ({ page, consoleErrors: _ }) => {
    await open(page, "settings");
    const trigger = page.getByTestId("studio-mic-trigger");
    await trigger.click();
    const list = page.getByRole("listbox", { name: "Input devices" });
    await expect(list).toBeVisible();
    await list.getByRole("option", { name: /AIRHUG 28/ }).click();
    await expect(list).toBeHidden();
    await expect.poll(() => calls(page, "set_input_device")).toEqual([{ name: "AIRHUG 28" }]);
    await expect(trigger).toContainText("AIRHUG 28");
  });

  // Regression: "Choose microphone" only switched to the Dictation page,
  // which is usually the one already showing, so clicking it did nothing.
  for (const from of ["Dictation", "Speech model"] as const) {
    test(`Choose microphone in the setup checklist opens the mic list (from ${from})`, async ({
      page,
      consoleErrors: _,
    }) => {
      await open(page, "settings", {
        devices: ["MacBook Pro Microphone", "Yeti Stereo Microphone"],
        deviceStatus: { kind: "fallback", wanted: "AIRHUG 28", using: "MacBook Pro Microphone" },
        readiness: [
          {
            id: "mic",
            level: "warn",
            title: "AIRHUG 28 isn't connected",
            detail: "Using MacBook Pro Microphone instead.",
            fix: "choose_microphone",
          },
        ],
      });
      await page.locator(".dw-sidebar").getByRole("button", { name: from, exact: true }).click();
      await page.getByTestId("readiness-mic").getByRole("button", { name: "Choose microphone" }).click();
      await expect(page.locator(".dw-page-title")).toHaveText("Dictation");
      const list = page.getByRole("listbox", { name: "Input devices" });
      await expect(list).toBeVisible();
      await expect(list).toBeInViewport();
      await list.getByRole("option", { name: /Yeti Stereo Microphone/ }).click();
      await expect.poll(() => calls(page, "set_input_device")).toEqual([{ name: "Yeti Stereo Microphone" }]);
    });
  }

  // Regression: like "Choose microphone", "Change hotkey" only switched to
  // the page already showing.
  test("Change hotkey in the setup checklist starts listening for the new key", async ({
    page,
    consoleErrors: _,
  }) => {
    await open(page, "settings", {
      readiness: [{ id: "hotkey", level: "error", title: "Pick a different hotkey", detail: "Taken.", fix: "change_shortcut" }],
    });
    await page.getByTestId("readiness-hotkey").getByRole("button", { name: "Change hotkey" }).click();
    await expect(page.getByRole("button", { name: /Press a key combo/ })).toBeVisible();
    await page.keyboard.press("Control+Shift+KeyK");
    await expect
      .poll(() => calls(page, "set_shortcut"))
      .toEqual([{ newCfg: { meta: false, ctrl: true, alt: false, shift: true, code: "KeyK" } }]);
  });

  test("a hotkey that can't be used says why", async ({ page, consoleErrors: _ }) => {
    await open(page, "settings", { failing: { set_shortcut: "That combo is taken by Spotlight." } });
    await page.getByTestId("skip-shortcut-hint").waitFor();
    await page.locator('[data-fix-target="change_shortcut"] button').first().click();
    await page.keyboard.press("Meta+Space");
    await expect(page.getByText("That combo is taken by Spotlight.")).toBeVisible();
  });

  test("the chain layout shows the setup checklist too", async ({ page, consoleErrors: _ }) => {
    await open(page, "settings", {
      layout: "chain",
      readiness: [{ id: "hotkey", level: "error", title: "Pick a different hotkey", detail: "Taken.", fix: "change_shortcut" }],
    });
    await expect(page.getByText("Mouthpiece — signal chain")).toBeVisible();
    await expect(page.getByTestId("readiness-hotkey")).toBeVisible();
  });

  // Regression: daisyUI surfaces followed the OS appearance while the app
  // theme set the text color, so light-mode Macs got light text on white
  // cards under the dark Terminal theme.
  for (const scheme of ["light", "dark"] as const) {
    test(`cards follow the app theme with the OS in ${scheme} mode @csp`, async ({ browser }) => {
      const page = await browser.newPage({ colorScheme: scheme, viewport: { width: 880, height: 720 } });
      await open(page, "settings");
      await page.locator(".dw-sidebar").getByRole("button", { name: "Speech model", exact: true }).click();
      const card = page.locator(".bg-base-100").first();
      await expect(card).toBeVisible();
      // Terminal's card color, #1c1f23.
      await expect(card).toHaveCSS("background-color", "rgb(28, 31, 35)");
      await page.close();
    });
  }

  test("refine-only-when-needed is on by default and can be turned off", async ({ page, consoleErrors: _ }) => {
    await open(page, "settings");
    await page.locator(".dw-sidebar").getByRole("button", { name: "Modes & LLM", exact: true }).click();
    await page.getByRole("tab", { name: "LLM", exact: true }).click();
    const toggle = page.getByRole("checkbox", { name: "Only refine when it's needed (faster)" });
    await expect(toggle).toBeChecked();
    await toggle.uncheck();
    await expect.poll(() => calls(page, "set_llm_only_when_needed")).toEqual([{ enabled: false }]);
  });

  test("models from a local server are listed and a model file can be added to Ollama", async ({ page, consoleErrors: _ }) => {
    await open(page, "settings");
    await page.locator(".dw-sidebar").getByRole("button", { name: "Modes & LLM", exact: true }).click();
    await page.getByRole("tab", { name: "LLM", exact: true }).click();
    // An LM Studio model sits in the list next to Ollama's, tagged with its source.
    const lmStudio = page.locator("li", { hasText: "google/gemma-3-4b" });
    await expect(lmStudio.getByTestId("llm-source")).toHaveText("LM Studio");
    await lmStudio.getByRole("button", { name: "Use" }).click();
    await expect.poll(() => calls(page, "set_llm_model")).toEqual([{ model: "lmstudio::google/gemma-3-4b" }]);

    // A .gguf already on disk is found and added to Ollama in one click.
    const file = page.getByTestId("model-files").locator("li", { hasText: "gemma-3-4b-it-Q4_K_M.gguf" });
    await expect(file).toContainText("LM Studio");
    await file.getByRole("button", { name: "Add to Ollama" }).click();
    await expect(file).toContainText("In Ollama ✓");
    expect(await calls(page, "import_model_file")).toEqual([
      { path: "/Users/me/.lmstudio/models/lmstudio-community/gemma-3-4b-it-GGUF/gemma-3-4b-it-Q4_K_M.gguf" },
    ]);
  });

  test("the paste-as-is shortcut is the hotkey plus Shift (or Option)", async ({ page, consoleErrors: _ }) => {
    await open(page, "settings");
    // The mock hotkey is ⇧⌘Space, which already has Shift, so Option is added.
    await expect(page.getByTestId("skip-shortcut-hint")).toContainText("⌥⇧⌘Space stops and pastes as-is");
  });

  test("the widget style picker shows every style and switches", async ({ page, consoleErrors: _ }) => {
    await open(page, "settings");
    const picker = page.getByRole("radiogroup", { name: "Widget style" });
    await expect(picker.getByRole("radio")).toHaveCount(7);
    await expect(page.getByTestId("style-compact")).toHaveAttribute("aria-checked", "true");
    await page.getByTestId("style-caption").click();
    await expect.poll(() => calls(page, "set_widget_mode")).toEqual([{ mode: "caption" }]);
    await expect(page.getByTestId("style-caption")).toHaveAttribute("aria-checked", "true");
  });

  test("the widget can be set to show only while dictating", async ({ page, consoleErrors: _ }) => {
    await open(page, "settings");
    const toggle = page.getByRole("checkbox", { name: "Show the widget only while dictating" });
    await expect(toggle).not.toBeChecked();
    await toggle.check();
    await expect.poll(() => calls(page, "set_widget_only_while_dictating")).toEqual([{ enabled: true }]);
  });

  test("dictation sounds can be turned on", async ({ page, consoleErrors: _ }) => {
    await open(page, "settings");
    const toggle = page.getByRole("checkbox", { name: "Play sounds while dictating" });
    await expect(toggle).not.toBeChecked();
    await toggle.check();
    await expect.poll(() => calls(page, "set_dictation_sounds")).toEqual([{ enabled: true }]);
  });
});

test("a mode can structure long prompts", async ({ page, consoleErrors: _ }) => {
  await open(page, "settings");
  await page.locator(".dw-sidebar").getByRole("button", { name: "Modes & LLM", exact: true }).click();
  const toggle = page.getByLabel("Structure long prompts in Terminal");
  await expect(toggle).not.toBeChecked();
  await toggle.check();
  await expect
    .poll(async () => {
      const saved = (await calls(page, "set_modes")).at(-1) as { modes: { name: string; structure_long_prompts?: boolean }[] };
      return saved?.modes.find((m) => m.name === "Terminal")?.structure_long_prompts;
    })
    .toBe(true);
});

test("a repo's .mouthpiece.json shows its terms and asks before using its replacements", async ({
  page,
  consoleErrors: _,
}) => {
  await open(page, "settings", {
    projectStatus: {
      name: "api",
      names: 300,
      repo_file: {
        root: "/work/api",
        hash: "abc",
        vocabulary: ["Tauri", "sqlx"],
        replacements: [{ from: "post gress", to: "Postgres" }],
        trusted: false,
        error: null,
      },
    },
  });
  await page.locator(".dw-sidebar").getByRole("button", { name: "Vocabulary", exact: true }).click();
  const card = page.getByTestId("repo-file");
  await expect(card).toContainText("2 vocabulary terms, used automatically. 1 replacement, off until you allow them");
  await expect(page.getByTestId("repo-replacements")).toContainText("“post gress” → Postgres");
  await page.getByTestId("allow-repo-replacements").click();
  await expect
    .poll(() => calls(page, "set_repo_config_trusted"))
    .toEqual([{ root: "/work/api", hash: "abc", trusted: true }]);
  await expect(card).toContainText("1 replacement, allowed.");
});
