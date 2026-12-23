import { expect, expectNoViolations, finishedRun, firstProject, reset, smallTargets, startRun, test } from "./support";

const wells = (page: import("@playwright/test").Page) => page.locator("[data-plate] a[data-well]");

test("the plate shows every endpoint, what was found and what was never tested", async ({ page }) => {
  await finishedRun(page, "GET /users/search");
  await page.goto("/");
  await expect(wells(page)).toHaveCount(7);
  await expect(page.getByText("1 of 7 endpoints tested, 6 never tested")).toBeVisible();
  const found = page.getByRole("link", { name: /^GET \/users\/search: critical finding/ });
  await expect(found).toHaveAttribute("data-state", "found");
  await expect(page.locator('[data-plate] a[data-state="untested"]')).toHaveCount(6);

  // The key explains what is on screen, and nothing else.
  const key = page.getByRole("list", { name: "Key to the plate" }).getByRole("listitem");
  await expect(key).toHaveText([/Never tested$/, /Worst finding critical$/]);

  // Arrows walk the wells, Enter opens the endpoint.
  await wells(page).first().focus();
  await page.keyboard.press("ArrowRight");
  await expect(wells(page).nth(1)).toBeFocused();
  await page.keyboard.press("End");
  await page.keyboard.press("Enter");
  await expect(page).toHaveURL(/\/endpoint\?id=/);
});

test("a cancelled run is not shown as tested, and a new copy marks older results", async ({ page }) => {
  const project = await firstProject(page);
  await finishedRun(page, "GET /users/search");
  const cancelled = await startRun(page, "GET /debug");
  await page.request.post(`/api/sessions/${cancelled}/cancel`, { data: {} });
  await page.goto(`/projects/${project}`);
  await expect(page.getByRole("link", { name: /Run cancelled.*GET \/debug/ })).toBeVisible();
  await expect(page.getByText("code copied since")).toHaveCount(0);

  await page.getByRole("button", { name: "Copy again" }).click();
  await expect(page.getByRole("link", { name: /code copied since.*GET \/users\/search/ })).toBeVisible();
  await page.getByRole("button", { name: "Plate" }).click();
  await expect(page.getByRole("link", { name: /^GET \/users\/search:.*the code was copied again since/ })).toBeVisible();
});

test("a large project is bare wells that are still named, readable and easy to hit", async ({ page }) => {
  await reset(page, { endpoints: 119 });
  await page.setViewportSize({ width: 1440, height: 900 });
  await page.goto("/");
  await expect(page.locator('[data-plate="bare"] a[data-well]')).toHaveCount(119);
  const last = wells(page).last();
  await last.focus();
  await expect(page.getByText((await last.getAttribute("aria-label")) ?? "", { exact: true })).toBeVisible();
  await expectNoViolations(page);
  for (const width of [1440, 375]) {
    await page.setViewportSize({ width, height: 800 });
    expect(await page.evaluate(() => document.documentElement.scrollWidth - window.innerWidth)).toBeLessThanOrEqual(0);
    expect(await smallTargets(page)).toEqual([]);
  }
});
