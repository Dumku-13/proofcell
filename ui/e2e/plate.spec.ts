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
  await expect(key).toHaveText(["Never tested", "Worst finding critical"]);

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

test("a run that mostly could not tell is not clear on the plate or in any list", async ({ page }) => {
  await reset(page, { refused: true });
  const project = await firstProject(page);
  const id = await finishedRun(page, "GET /users/search");

  await page.goto("/");
  const well = page.getByRole("link", { name: /^GET \/users\/search: mostly inconclusive/ });
  await expect(well).toHaveAttribute("data-state", "unproven");
  await expect(page.locator('[data-plate] a[data-state="clear"]')).toHaveCount(0);
  await expect(page.getByText("0 of 7 endpoints tested, 6 never tested, 1 inconclusive or not recorded")).toBeVisible();
  await expect(page.getByRole("list", { name: "Key to the plate" })).toContainText("Inconclusive or not recorded");
  const recent = page.getByRole("region", { name: "Recent runs" });
  await expect(recent).toContainText("Mostly inconclusive");
  await expect(recent).not.toContainText("No findings");
  await expectNoViolations(page);

  await page.goto("/history");
  await expect(page.getByRole("row").filter({ hasText: "GET /users/search" })).toContainText("Mostly inconclusive");

  await page.goto(`/projects/${project}/endpoint?id=${encodeURIComponent("GET /users/search")}`);
  await expect(page.getByRole("paragraph").filter({ has: page.locator(`a[href*="${id}"]`) })).toContainText("Mostly inconclusive");
});

test("a large project lists an endpoint to a line, and its plate names every well and takes the same filter", async ({ page }) => {
  // Over a hundred rows, checked by axe twice.
  test.slow();
  await reset(page, { endpoints: 119 });
  await page.setViewportSize({ width: 1440, height: 900 });
  const project = await firstProject(page);
  await page.goto(`/projects/${project}`);
  const rows = page.locator("a[data-endpoint]");
  await expect(rows).toHaveCount(119);
  const inView = await rows.evaluateAll((all) => all.filter((a) => a.getBoundingClientRect().bottom <= window.innerHeight).length);
  expect(inView).toBeGreaterThanOrEqual(15);

  // One middleware is shown, the others on request; the link names them all either way.
  const guarded = rows.filter({ hasText: "isAdmin" }).first();
  await expect(guarded).toContainText("rateLimit({ windowMs: 300000 }), requireAuth, verify.accessControlChallenges(), isAdmin");
  const last = guarded.locator('span[title*="isAdmin"] > span').last();
  const width = async () => (await last.boundingBox())?.width ?? 0;
  expect(await width()).toBeLessThanOrEqual(1);
  const more = page.getByRole("button", { name: /^\+3 more middleware of / }).first();
  await more.click();
  await expect.poll(width).toBeGreaterThan(1);
  await expect(page).toHaveURL(new RegExp(`/projects/${project}$`));
  await page.getByRole("button", { name: /^Show less of / }).click();
  await expect.poll(width).toBeLessThanOrEqual(1);

  // What the filter matched is never among the hidden ones.
  const filter = page.getByRole("searchbox", { name: "Filter endpoints" });
  await filter.fill("isAdmin");
  await expect(rows).toHaveCount(22);
  await expect.poll(width).toBeGreaterThan(1);
  await expectNoViolations(page);
  expect(await smallTargets(page)).toEqual([]);

  // Where the columns are gone, a row still says why the filter kept it.
  await page.setViewportSize({ width: 375, height: 800 });
  await expect(rows.first().getByText("matched isAdmin")).toBeVisible();
  await page.setViewportSize({ width: 1440, height: 900 });
  await expect(rows.first().getByText("matched isAdmin")).toBeHidden();

  // The plate shows the same endpoints, named without pointing.
  await page.getByRole("button", { name: "Plate" }).click();
  await expect(wells(page)).toHaveCount(22);
  await filter.fill("");
  await expect(page).toHaveURL(/view=plate/);
  await expect(wells(page)).toHaveCount(119);
  await expect(wells(page).first()).toContainText("GET /admin/stats");
  await filter.fill("users");
  await expect(wells(page)).toHaveCount(2);
  await expect(page.getByRole("status").filter({ hasText: "2 of 119 endpoints" })).toBeVisible();
  await expect(page.getByText("0 of 119 endpoints tested, 119 never tested")).toBeVisible();
  await filter.press("ArrowDown");
  await expect(wells(page).first()).toBeFocused();
  await filter.fill("no such thing");
  await expect(page.getByText("No endpoint matches the filter")).toBeVisible();
  await filter.fill("");
  await expectNoViolations(page);
  for (const width of [1440, 375]) {
    await page.setViewportSize({ width, height: 800 });
    expect(await page.evaluate(() => document.documentElement.scrollWidth - window.innerWidth)).toBeLessThanOrEqual(0);
    expect(await smallTargets(page)).toEqual([]);
  }
});
