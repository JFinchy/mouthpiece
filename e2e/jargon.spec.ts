import { calls, expect, open, test } from "./fixtures";

test.use({ viewport: { width: 880, height: 720 } });

async function openJargon(page: Parameters<typeof open>[0], scenario = {}) {
  await open(page, "settings", scenario);
  await page.locator(".dw-sidebar").getByRole("button", { name: "Jargon", exact: true }).click();
}

test.describe("jargon", () => {
  test("shows the deck with what's due, filters by tag and searches", async ({ page }) => {
    await openJargon(page);
    await expect(page.getByTestId("jargon-counts")).toHaveText("4 cards · 3 due");
    await expect(page.getByTestId("jargon-start")).toHaveText("Quiz 3 due");
    await page.getByRole("group", { name: "Filter by tag" }).getByRole("button", { name: "Engineering" }).click();
    await expect(page.getByTestId("jargon-counts")).toHaveText("1 card · 1 due");
    await page.getByRole("group", { name: "Filter by tag" }).getByRole("button", { name: "All" }).click();
    await page.getByLabel("Search your deck").fill("unrelated task");
    await expect(page.getByTestId("jargon-list").locator("li")).toHaveCount(1);
    await expect(page.getByTestId("jargon-list")).toContainText("Yak Shaving");
  });

  test("adds a phrase and refuses a duplicate", async ({ page }) => {
    await openJargon(page);
    await page.getByLabel("Term or phrase").fill("defined process");
    await page.getByRole("button", { name: "Add card" }).click();
    await expect(page.getByTestId("jargon-list")).toContainText("defined process");
    await expect(page.getByTestId("jargon-list")).toContainText("No definition yet");
    await page.getByLabel("Term or phrase").fill("crdt");
    await page.getByRole("button", { name: "Add card" }).click();
    await expect(page.getByRole("alert")).toHaveText("'CRDT' is already in your deck.");
  });

  test("imports a pasted list", async ({ page }) => {
    await openJargon(page);
    await page.getByText("Paste a list").click();
    await page.getByLabel("List to import").fill("Bikeshedding — arguing over trivia\nBlast radius — dup");
    await page.getByRole("button", { name: "Import" }).click();
    await expect(page.getByTestId("jargon-import-result")).toHaveText(
      "Added 1 card, skipped 1 already in your deck.",
    );
    await expect(page.getByTestId("jargon-counts")).toHaveText("5 cards · 4 due");
  });

  test("a flip-card session: flip, again, got it, and a missed card comes back once", async ({ page }) => {
    await openJargon(page);
    await page.getByTestId("jargon-start").click();
    const quiz = page.getByTestId("jargon-quiz");
    await expect(quiz).toContainText("1 / 3");
    const first = await page.getByTestId("jargon-term").textContent();
    await page.keyboard.press("Space");
    await expect(page.getByTestId("jargon-answer")).toBeVisible();
    await page.keyboard.press("1");
    // Missed: it's queued again at the end.
    await expect(quiz).toContainText("2 / 4");
    await page.getByRole("button", { name: /Flip/ }).click();
    await page.getByRole("button", { name: /Got it/ }).click();
    await page.getByRole("button", { name: /Flip/ }).click();
    await page.getByRole("button", { name: /Got it/ }).click();
    await expect(page.getByTestId("jargon-term")).toHaveText(first!);
    await page.keyboard.press("Space");
    await page.keyboard.press("2");
    await expect(page.getByTestId("jargon-done")).toContainText("3 got it · 1 again");
    const reviews = await calls(page, "review_jargon_card");
    expect(reviews.map((r) => (r as { knew: boolean }).knew)).toEqual([false, true, true, true]);
    await page.getByRole("button", { name: "Back to the deck" }).click();
    await expect(page.getByTestId("jargon-counts")).toHaveText("4 cards · 0 due");
    await expect(page.getByTestId("jargon-start")).toHaveText("Practice anyway");
  });

  test("explain it aloud: what you said is graded by the model", async ({ page }) => {
    await openJargon(page, { jargonGrade: { score: 1, feedback: "Close: mention that it limits how far failures spread." } });
    await page.getByTestId("jargon-start").click();
    const term = await page.getByTestId("jargon-term").textContent();
    await page.getByRole("button", { name: "Explain it aloud" }).click();
    await expect(page.getByTestId("jargon-grade")).toContainText("Partly");
    await expect(page.getByTestId("jargon-grade")).toContainText("limits how far failures spread");
    await expect.poll(() => calls(page, "listen_jargon_explanation")).toEqual([{ term }]);
    const graded = (await calls(page, "grade_jargon_explanation")) as { explanation: string }[];
    expect(graded[0].explanation).toBe("It's how much of the system breaks when one thing fails.");
  });

  test("a typed explanation can be graded, and grading errors are shown", async ({ page }) => {
    await openJargon(page, { failing: { grade_jargon_explanation: "Grading needs a local model (Settings → LLM): not running" } });
    await page.getByTestId("jargon-start").click();
    await page.getByLabel("Your explanation").fill("no idea");
    await page.getByRole("button", { name: "Grade it" }).click();
    await expect(page.getByRole("alert")).toContainText("Grading needs a local model");
    // Still answerable by flipping.
    await page.getByRole("button", { name: /Flip/ }).click();
    await expect(page.getByTestId("jargon-answer")).toBeVisible();
  });
});
