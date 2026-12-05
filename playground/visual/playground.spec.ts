import { expect, test } from "@ferridriver/test";

import { command, expectWithinBudget, openExample, openPlayground, settled } from "./support.ts";

test("editor", async ({ page }) => {
  await openPlayground(page);
  await expect(page).toHaveScreenshot("editor.png");
  await expectWithinBudget(page);
});

test("analysis on the Kadena target", async ({ page }) => {
  await openPlayground(page);
  await page.getByRole("tab", { name: /Analysis/ }).click();
  await expect(page.getByText("Gas", { exact: true })).toBeVisible({ timeout: 30000 });
  await page.getByText("Gas", { exact: true }).click();
  await settled(page);
  await expect(page).toHaveScreenshot("analysis-kadena.png");
  await expectWithinBudget(page);
});

test("analysis on a ZK target", async ({ page }) => {
  await openPlayground(page);
  await openExample(page, "Shielded transfer");
  await page.getByRole("tab", { name: /Analysis/ }).click();
  await page.getByText("prove-spend", { exact: true }).click();
  await settled(page);
  await expect(page).toHaveScreenshot("analysis-zk.png");
  await expectWithinBudget(page);
});

test("tests with coverage", async ({ page }) => {
  await openPlayground(page);
  await page.getByRole("button", { name: "Tests", exact: true }).click();
  await page.getByRole("button", { name: "Run all" }).click();
  await expect(page.getByText("Coverage", { exact: true })).toBeVisible({ timeout: 30000 });
  await page.getByText("token.pact", { exact: true }).last().click();
  await command(page, "Show coverage");
  await settled(page);
  await expect(page).toHaveScreenshot("tests-coverage.png");
  await expectWithinBudget(page);
});

test("problems", async ({ page }) => {
  await openPlayground(page);
  await page.getByText("token.pact", { exact: true }).first().dblclick();
  await page.getByRole("tab", { name: /token.pact/ }).click();
  await page.locator(".monaco-editor .view-line").filter({ visible: true }).first().click();
  await page.keyboard.press("Meta+ArrowDown");
  await page.keyboard.type('\n(defun broken (x:integer) (+ x "one"))');
  await page.getByRole("tab", { name: /Problems/ }).click();
  await expect(page.getByText(/Expected a top-level declaration/)).toBeVisible({ timeout: 30000 });
  await settled(page);
  await expect(page).toHaveScreenshot("problems.png");
  await expectWithinBudget(page);
});

test("wallet and the Fund dialog", async ({ page }) => {
  await openPlayground(page);
  await page.keyboard.press("Meta+Shift+k");
  await page.getByRole("button", { name: "Fund", exact: true }).first().click();
  await expect(page.getByRole("dialog", { name: "Fund an account" })).toBeVisible();
  await settled(page);
  await expect(page).toHaveScreenshot("wallet-fund.png");
  await expectWithinBudget(page);
});

test("deploy", async ({ page }) => {
  await openPlayground(page);
  await page.keyboard.press("Meta+Shift+d");
  await page.getByRole("button", { name: "Deploy", exact: true }).click();
  await expect(page.getByText(/sent/)).toBeVisible({ timeout: 60000 });
  await settled(page);
  await expect(page).toHaveScreenshot("deploy.png");
  await expectWithinBudget(page);
});

test("module page and a call's result", async ({ page }) => {
  await openPlayground(page);
  await page.keyboard.press("Meta+Shift+m");
  await page.getByText("coin", { exact: true }).first().dblclick();
  await page.getByRole("tab", { name: /Functions/ }).click();
  await page.getByText("validate-account", { exact: true }).filter({ visible: true }).first().click();
  await page.getByRole("textbox", { name: /account/ }).first().fill("sender00");
  await page.getByRole("button", { name: "Read", exact: true }).first().click();
  await expect(page.getByText(/Read on chain 0/)).toBeVisible({ timeout: 30000 });
  await settled(page);
  await expect(page).toHaveScreenshot("module-call.png");
  await expectWithinBudget(page);
});

test("REPL after a run", async ({ page }) => {
  await openPlayground(page);
  await page.locator(".monaco-editor .view-lines").first().click();
  await page.keyboard.press("Meta+Enter");
  await expect(page.getByText(/expectations passed/)).toBeVisible({ timeout: 30000 });
  await settled(page);
  await expect(page).toHaveScreenshot("repl.png");
  await expectWithinBudget(page);
});

test("settings", async ({ page }) => {
  await openPlayground(page);
  await page.getByRole("button", { name: "Settings" }).first().click();
  await expect(page.getByText("Reference counts").first()).toBeVisible();
  await settled(page);
  await expect(page).toHaveScreenshot("settings.png");
  await expectWithinBudget(page);
});
