import { type Page, expect } from "@ferridriver/test";

import { BUDGET, type Census, census } from "../../../barq/packages/arc-gallery/visual/census.ts";

const ROOT = "[aria-label='PactBox playground']";

/**
 * Until two readings of every element's place and size, a quarter second
 * apart, agree: tables and trees measure themselves after they mount.
 */
export async function settled(page: Page): Promise<void> {
  const LAYOUT = `[...document.querySelectorAll("body *")]
    .filter((one) => one instanceof HTMLElement)
    .map((one) => [one.offsetLeft, one.offsetTop, one.offsetWidth, one.offsetHeight].join(","))
    .join(";")`;
  let before = "";
  for (let attempt = 0; attempt < 40; attempt++) {
    const now = (await page.evaluate(LAYOUT)) as string;
    if (now === before) return;
    before = now;
    await page.waitForTimeout(250);
  }
  throw new Error("the page kept moving for ten seconds");
}

/** The playground on its first example, its editor drawn and its network started. */
export async function openPlayground(page: Page): Promise<void> {
  await page.context().clock.setFixedTime("2026-12-05T10:00:00Z");
  await page.goto("/");
  // The dev server's diagnostics pill counts every module it built, not the page's, and covers the editor.
  await page.addStyleTag({ content: "#barq-diagnostics { display: none !important; }" });
  await expect(page.locator(".monaco-editor .view-lines").first()).toBeVisible({ timeout: 60000 });
  await expect(page.getByText("development · chain 0").first()).toBeVisible({ timeout: 60000 });
  await page.evaluate("document.fonts.ready.then(() => true)");
  await settled(page);
}

/** Runs a palette command by its label. */
export async function command(page: Page, label: string): Promise<void> {
  await page.keyboard.press("Meta+k");
  const dialog = page.getByRole("dialog");
  await dialog.getByRole("combobox").fill(label);
  await dialog.getByRole("option", { name: label }).first().click();
}

/** Opens an example from the Projects dialog. */
export async function openExample(page: Page, title: string): Promise<void> {
  await page.getByRole("button", { name: /Token transfer/ }).first().click();
  const dialog = page.getByRole("dialog", { name: "Projects" });
  await dialog.getByRole("button", { name: "Examples" }).click();
  await dialog.getByText(title, { exact: true }).click();
  await dialog.getByRole("button", { name: "Open example" }).click();
  await expect(page.getByRole("button", { name: new RegExp(title) }).first()).toBeVisible({ timeout: 30000 });
}

/** Holds the screen to the census budget, naming where each value was first seen. */
export async function expectWithinBudget(page: Page): Promise<void> {
  const found = (await page.evaluate(`(${census.toString()})(${JSON.stringify(ROOT)})`)) as Census;
  const where = JSON.stringify(found.seen, null, 2);
  expect(found.fontSizes.length, `text sizes ${found.fontSizes.join(", ")}\n${where}`).toBeLessThanOrEqual(
    BUDGET.fontSizes,
  );
  expect(found.radii.length, `corners ${found.radii.join(", ")}\n${where}`).toBeLessThanOrEqual(BUDGET.radii);
  expect(
    found.controlHeights.length,
    `control heights ${found.controlHeights.join(", ")}\n${where}`,
  ).toBeLessThanOrEqual(BUDGET.controlHeights);
}
