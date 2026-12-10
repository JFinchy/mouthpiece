import { calls, expect, open, test } from "./fixtures";

test.use({ viewport: { width: 880, height: 900 } });

async function openVocabulary(page: import("@playwright/test").Page) {
  await open(page, "settings");
  await page.locator(".dw-sidebar").getByRole("button", { name: "Vocabulary", exact: true }).click();
  return page.getByTestId("vocabulary-terms");
}

const order = (list: import("@playwright/test").Locator) =>
  list.locator(".dw-vchip").evaluateAll((chips) => chips.map((c) => c.getAttribute("data-term")));

test.describe("vocabulary list", () => {
  test("colours each term by the set it came from, with a legend", async ({ page }) => {
    const list = await openVocabulary(page);
    await expect(list.locator('[data-term="kubectl"]')).toHaveAttribute("data-set", "starter");
    await expect(list.locator('[data-term="Vite"]')).toHaveAttribute("data-set", "book:frontend");
    await expect(list.locator('[data-term="pgvector"]')).toHaveAttribute("data-set", "learned");
    await expect(list.locator('[data-term="Raycast"]')).toHaveAttribute("data-set", "custom");
    const legend = page.getByRole("group", { name: "Show terms from" });
    await expect(legend.getByRole("button", { name: "Starter 4" })).toBeVisible();
    await expect(legend.getByRole("button", { name: "Frontend 1" })).toBeVisible();

    await legend.getByRole("button", { name: "Learned 1" }).click();
    expect(await order(list)).toEqual(["pgvector"]);
    await legend.getByRole("button", { name: "Learned 1" }).click();
    await expect(list.locator(".dw-vchip")).toHaveCount(7);
  });

  test("a new term goes at the bottom as Yours, and a duplicate points at the existing one", async ({ page }) => {
    const list = await openVocabulary(page);
    const input = page.getByPlaceholder("Add a term (e.g. kubectl)");
    await input.fill("Grafana");
    await input.press("Enter");
    expect((await order(list)).at(-1)).toBe("Grafana");
    await expect(list.locator('[data-term="Grafana"]')).toHaveAttribute("data-set", "custom");
    await expect(list.locator('[data-term="Grafana"]')).toHaveClass(/dw-vchip-new/);
    expect((await calls(page, "set_vocabulary")).at(-1)).toMatchObject({ origins: { Grafana: "custom" } });

    await input.fill("vite");
    await input.press("Enter");
    await expect(page.getByRole("status")).toHaveText("“Vite” is already in the list (Frontend).");
    await expect(list.locator('[data-term="Vite"]')).toHaveClass(/dw-vchip-new/);
  });

  test("sorts by order added, newest first, A to Z, or set, and remembers the choice", async ({ page }) => {
    const list = await openVocabulary(page);
    const sort = page.getByLabel("Sort vocabulary");
    expect(await order(list)).toEqual(["kubectl", "JSON", "macOS", "Tauri", "Vite", "pgvector", "Raycast"]);
    await sort.selectOption("newest");
    expect((await order(list))[0]).toBe("Raycast");
    await sort.selectOption("az");
    expect(await order(list)).toEqual(["JSON", "kubectl", "macOS", "pgvector", "Raycast", "Tauri", "Vite"]);
    await sort.selectOption("set");
    expect(await order(list)).toEqual(["kubectl", "JSON", "macOS", "Tauri", "Vite", "pgvector", "Raycast"]);
    await expect(list.getByText("Starter", { exact: true })).toBeVisible();

    await page.reload();
    await page.locator(".dw-sidebar").getByRole("button", { name: "Vocabulary", exact: true }).click();
    await expect(page.getByLabel("Sort vocabulary")).toHaveValue("set");
  });

  test("adopting a book tags its words with the book", async ({ page }) => {
    const list = await openVocabulary(page);
    await page.getByRole("button", { name: /^Backend/ }).click();
    expect((await calls(page, "set_vocabulary")).at(-1)).toMatchObject({ origins: { PostgreSQL: "book:backend" } });
    await expect(list.locator('[data-term="PostgreSQL"]')).toHaveAttribute("data-set", "book:backend");
  });
});
