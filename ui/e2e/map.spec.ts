import type { Page } from "@playwright/test";
import { expect, expectNoViolations, firstProject, reset, smallTargets, startRun, test } from "./support";

const SWITCH = "Show what the app only loads to start (282)";

async function open(page: Page, map = "large") {
  await reset(page, { map });
  const project = await firstProject(page);
  await page.goto(`/projects/${project}/endpoint?id=${encodeURIComponent("GET /users/search")}`);
  await expect(page.locator(".react-flow__node").first()).toBeVisible();
}

const node = (page: Page, id: string) => page.locator(`.react-flow__node[data-id="${id}"]`);
const row = (page: Page, name: string) => page.getByRole("row").filter({ has: page.getByRole("button", { name, exact: true }) });

test("what the app only loads to start is out of the map until asked for", async ({ page }) => {
  await open(page);
  const box = page.getByRole("checkbox", { name: SWITCH });
  await expect(box).not.toBeChecked();
  await expect(node(page, "file:routes/mock-001.js")).toHaveCount(0);
  await expect(node(page, "folder:routes")).toHaveCount(0);
  await expect(node(page, "package:mock-startup-1")).toHaveCount(0);
  await expect(row(page, "setup/")).toHaveCount(0);
  // Missing stays in view: it can be what stops the app from starting.
  await expect(node(page, "package:mock-undeclared")).toContainText("missing package, at start");
  await expect(row(page, "mock-undeclared")).toBeVisible();
  await expect(page.getByText("A dashed line passes through something that is not shown.")).toBeVisible();

  await box.check();
  await expect(node(page, "folder:routes")).toContainText("240 files, 240 mocked");
  await expect(node(page, "folder:setup")).toContainText("30 files");
  await expect(node(page, "package:mock-startup-1")).toBeVisible();
  await expect(row(page, "routes/")).toBeVisible();
  await expect(page.getByText("A dashed line passes through")).toHaveCount(0);

  await box.uncheck();
  await expect(node(page, "folder:routes")).toHaveCount(0);
});

test("a folder of more than eight files is one box until it is opened", async ({ page }) => {
  await open(page);
  await expect(node(page, "folder:models")).toContainText("models/");
  await expect(node(page, "folder:models")).toContainText("22 files");
  await expect(node(page, "file:models/mock-001.js")).toHaveCount(0);
  // Six files stay as they are.
  await expect(node(page, "file:lib/mock-001.js")).toBeVisible();

  // From the drawing, and closed again above it.
  // Not a pointer click: the box is below the edge of the map. Playwright would scroll the clipped canvas,
  // which puts itself back, and retry for up to a minute; a drag first can be undone by a late refit.
  await node(page, "folder:data").dispatchEvent("click");
  await expect(node(page, "file:data/mock-001.js")).toHaveCount(1);
  await page.getByRole("button", { name: "Close data/" }).click();
  await expect(node(page, "folder:data")).toHaveCount(1);

  // From the table, by keyboard.
  const toggle = page.getByRole("button", { name: "models/", exact: true });
  await expect(toggle).toHaveAttribute("aria-expanded", "false");
  await toggle.focus();
  await page.keyboard.press("Enter");
  await expect(toggle).toHaveAttribute("aria-expanded", "true");
  await expect(row(page, "models/mock-022.js")).toBeVisible();
  await expect(node(page, "file:models/mock-022.js")).toHaveCount(1);
  await page.keyboard.press("Enter");
  await expect(row(page, "models/mock-022.js")).toHaveCount(0);
});

test("the map of a large app opens at the endpoint and reads at desktop width", async ({ page }) => {
  await page.setViewportSize({ width: 1440, height: 900 });
  await open(page);
  await page.getByRole("checkbox", { name: SWITCH }).check();
  await page.getByRole("checkbox", { name: SWITCH }).uncheck();
  await expect(node(page, "endpoint")).toBeInViewport();
  // Never shrunk below the size at which a label reads.
  const width = await node(page, "endpoint").evaluate((el) => el.getBoundingClientRect().width);
  expect(width).toBeGreaterThanOrEqual(168 * 0.7 - 1);
  await expectNoViolations(page);
  expect(await smallTargets(page)).toEqual([]);
});

test("on a phone the same choices apply to the list", async ({ page }) => {
  await page.setViewportSize({ width: 375, height: 800 });
  await reset(page, { map: "large" });
  const project = await firstProject(page);
  await page.goto(`/projects/${project}/endpoint?id=${encodeURIComponent("GET /users/search")}`);
  await expect(row(page, "models/")).toBeVisible();
  await expect(row(page, "setup/")).toHaveCount(0);
  await page.getByRole("checkbox", { name: SWITCH }).check();
  await expect(row(page, "setup/")).toBeVisible();
  await page.getByRole("button", { name: "setup/", exact: true }).click();
  await expect(row(page, "setup/mock-001.js")).toBeVisible();
  const overflow = await page.evaluate(() => document.documentElement.scrollWidth - document.documentElement.clientWidth);
  expect(overflow).toBeLessThanOrEqual(0);
  await expectNoViolations(page);
  expect(await smallTargets(page)).toEqual([]);
});

test("a graph that does not tell them apart has no switch", async ({ page }) => {
  await open(page, "small");
  await expect(page.getByRole("checkbox", { name: /only loads to start/ })).toHaveCount(0);
});

test("when what the endpoint uses cannot be told, it says so", async ({ page }) => {
  await open(page, "unsure");
  await expect(page.getByText("Everything the app loads is counted as used by this endpoint", { exact: false })).toBeVisible();
  await expect(page.getByRole("checkbox", { name: /only loads to start/ })).toHaveCount(0);
});

test("a failed run shows the line that matters, with the trace folded under Details", async ({ page }) => {
  await reset(page, { crash: true });
  const id = await startRun(page, "GET /users/search");
  const headline = "app stopped while starting (exit code 1): Error: Cannot find module 'mock-missing-module'";
  for (const path of [`/runs/${id}`, `/runs/${id}/result`]) {
    await page.goto(path);
    const alert = page.getByRole("alert");
    await expect(alert).toContainText(headline);
    const trace = alert.getByLabel("Full error");
    await expect(trace).toBeHidden();
    await alert.getByText("Details").click();
    await expect(trace).toContainText("at Module._mock11");
    // The app's own words are text, never markup.
    await expect(trace).toContainText("<img src=x onerror=alert(1)>");
    await expect(alert.locator("img")).toHaveCount(0);
    await expectNoViolations(page);
  }
});

test("a file the endpoint may use is marked so, in words and by its outline", async ({ page }) => {
  await open(page, "maybe");
  await expect(node(page, "f:lib/audit.js")).toContainText("may be used");
  await expect(node(page, "f:lib/audit.js").locator("[title]")).toHaveCSS("border-top-style", "dashed");
  await expect(node(page, "f:server.js").locator("[title]")).toHaveCSS("border-top-style", "solid");
  // In full: the box has no room to say both what it is and that it is real.
  expect(await node(page, "f:lib/audit.js").locator(".text-xs").evaluate((el) => el.scrollWidth <= el.clientWidth)).toBe(true);
  await expect(node(page, "f:lib/audit.js").locator(".border-dashed")).toHaveCount(1);
  await expect(node(page, "f:server.js")).not.toContainText("may be used");
  await expect(row(page, "lib/audit.js")).toContainText("may be used");
});

test("on a phone the test comes first, and the source stays closed until asked for", async ({ page }) => {
  await page.setViewportSize({ width: 375, height: 800 });
  const project = await firstProject(page);
  await page.goto(`/projects/${project}/endpoint?id=${encodeURIComponent("GET /users/search")}`);
  const start = page.getByRole("button", { name: "Start test" });
  const map = page.getByRole("heading", { name: "Dependency map" });
  await expect(map).toBeVisible();
  const top = async (locator: typeof start) => (await locator.boundingBox())?.y ?? Number.NaN;
  expect(await top(start)).toBeLessThan(await top(map));
  await expect(page.locator(".monaco-editor")).toHaveCount(0);

  await page.getByRole("button", { name: "Show source" }).click();
  await expect(page.locator(".monaco-editor")).toBeVisible();
  await page.getByRole("button", { name: "Close source" }).click();
  await expect(page.locator(".monaco-editor")).toHaveCount(0);
  await expectNoViolations(page);
  expect(await smallTargets(page)).toEqual([]);
});

test("pointing at a box of a large map fades the lines that are not its own", async ({ page }) => {
  await page.setViewportSize({ width: 1440, height: 900 });
  await open(page, "wide");
  const lines = page.locator(".react-flow__edge-path");
  await expect(node(page, "file:server.js")).toBeVisible();
  const faded = () => lines.evaluateAll((all) => all.filter((line) => getComputedStyle(line).opacity !== "1").length);
  expect(await faded()).toBe(0);
  await node(page, "folder:lib").hover();
  await expect.poll(faded).toBeGreaterThan(0);
  expect(await faded()).toBeLessThan(await lines.count());
  await page.mouse.move(2, 2);
  await expect.poll(faded).toBe(0);
  // By keyboard the same.
  await node(page, "folder:lib").focus();
  await expect.poll(faded).toBeGreaterThan(0);
  // Opening the folder takes the box away: nothing stays faded on its account.
  await node(page, "folder:lib").click();
  await expect(node(page, "folder:lib")).toHaveCount(0);
  // Another box may have moved under the pointer; step off it.
  await page.mouse.move(2, 2);
  await expect.poll(faded).toBe(0);
});

test("run-time folders by the dozen are a few boxes, with the two top levels in view", async ({ page }) => {
  await page.setViewportSize({ width: 1440, height: 900 });
  await open(page, "wide");
  const frontend = node(page, "folders:frontend/src");
  await expect(frontend).toContainText("frontend/src/");
  await expect(frontend).toContainText("17 folders read");
  await expect(node(page, "file:frontend/src/app/about")).toHaveCount(0);

  // Endpoint, what it uses, and what that uses: all of it without panning.
  for (const id of ["endpoint", "file:server.js", "folders:frontend/src", "file:views", "folder:lib", "package:@ai-sdk/openai-compatible", "env:NODE_ENV"]) {
    // Not 1: the ratio of a box wholly in view comes out a hair under it.
    await expect(node(page, id), id).toBeInViewport({ ratio: 0.99 });
  }

  // The end of a long name shows, and the whole of it on hover.
  const long = node(page, "file:routes/vulnCodeSnippetFixes.js");
  await expect(long).toContainText("Fixes.js");
  await expect(long.getByTitle("routes/vulnCodeSnippetFixes.js")).toBeVisible();

  const more = page.getByRole("button", { name: "15 more" });
  await expect(page.getByText("check.step14")).toHaveCount(0);
  await more.click();
  await expect(page.getByText("check.step14")).toBeVisible();
  await expect(page.getByRole("button", { name: "Show fewer" })).toHaveAttribute("aria-expanded", "true");
  await page.getByRole("button", { name: "Show fewer" }).click();

  await expectNoViolations(page);
  expect(await smallTargets(page)).toEqual([]);

  await frontend.click();
  await expect(node(page, "file:frontend/src/app/about")).toHaveCount(1);
  await page.getByRole("button", { name: "Close frontend/src/" }).click();
  await expect(frontend).toHaveCount(1);
});

test("folders that only may be used are left out, counted, and shown on request", async ({ page }) => {
  await page.setViewportSize({ width: 1440, height: 900 });
  await open(page, "wide");
  const frontend = node(page, "folders:frontend/src");
  const show = page.getByRole("checkbox", { name: "Show 67 folders the endpoint may use" });
  await expect(show).not.toBeChecked();
  await expect(frontend).toContainText("17 folders read");
  // Code stays in view however unsure it is.
  await expect(node(page, "file:routes/verify.js")).toContainText("may be used");

  await show.check();
  await expect(frontend).toContainText("67 of 84 may be used");
  await expect(row(page, "frontend/src/")).toContainText("84 folders read at run time, 67 may be used");
  await expectNoViolations(page);
  expect(await smallTargets(page)).toEqual([]);

  await show.uncheck();
  await expect(frontend).toContainText("17 folders read");
  // The phone's list follows the same switch.
  await page.setViewportSize({ width: 390, height: 800 });
  await expect(show).toBeVisible();
  await expect(row(page, "frontend/src/")).toContainText("17 folders read at run time");
  await expect(row(page, "frontend/src/")).not.toContainText("may be used");
});

test("Enter and Space on a box of the map do what a click does", async ({ page }) => {
  await open(page);
  // A file is chosen, as a click chooses it.
  const file = node(page, "file:lib/mock-001.js");
  await file.focus();
  await page.keyboard.press("Enter");
  await expect(file).toHaveClass(/selected/);
  await expect(page.getByRole("row").filter({ has: page.getByRole("button", { name: "lib/mock-001.js", exact: true }) })).toHaveClass(/bg-raised/);

  // A folder opens, and the keyboard is left on the button that closes it, then on the box again.
  await node(page, "folder:data").focus();
  await page.keyboard.press("Space");
  await expect(node(page, "file:data/mock-001.js")).toHaveCount(1);
  const close = page.getByRole("button", { name: "Close data/" });
  await expect(close).toBeFocused();
  await page.keyboard.press("Enter");
  await expect(node(page, "folder:data")).toBeFocused();
});

test("resizing the map does not set off a loop of the resize observer", async ({ page }) => {
  const notices: string[] = [];
  await page.addInitScript(() => window.addEventListener("error", (e) => console.log(`window-error ${e.message}`)));
  page.on("console", (m) => m.text().startsWith("window-error") && notices.push(m.text()));
  await open(page);
  for (const width of [1440, 1100, 760, 1280, 1360, 720, 1440]) {
    await page.setViewportSize({ width, height: 800 });
    await page.waitForTimeout(150);
  }
  expect(notices).toEqual([]);
});
