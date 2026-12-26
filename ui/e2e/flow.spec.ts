import { expect, finishedRun, firstProject, FIXTURE, reset, startRun, test } from "./support";

test("import, choose an endpoint, run it and read the result", async ({ page }) => {
  await reset(page, { empty: true });
  await page.goto("/");
  await expect(page.getByText("Mock data.")).toBeVisible();
  await expect(page.getByRole("heading", { name: "Import a project to start" })).toBeVisible();

  await page.getByRole("link", { name: /Import/ }).first().click();
  await page.getByLabel("Folder path").fill(FIXTURE);
  await page.getByRole("button", { name: "Import", exact: true }).click();
  await expect(page.getByRole("heading", { name: "vuln-express" })).toBeVisible();

  // Keyboard only: filter the list, move to the match, open it.
  await expect(page.getByText("7 endpoints", { exact: true })).toBeVisible();
  await page.keyboard.press("/");
  await page.keyboard.type("search");
  await page.keyboard.press("ArrowDown");
  await page.keyboard.press("Enter");
  await expect(page.getByRole("heading", { name: "GET /users/search" })).toBeVisible();
  await expect(page.getByText("Mocked").first()).toBeVisible();

  await page.getByRole("button", { name: "Start test" }).click();
  await expect(page).toHaveURL(/\/runs\/[^/]+$/);
  await page.getByRole("link", { name: "View result" }).click();

  await expect(page.getByRole("tab", { name: /Findings/ })).toHaveAttribute("aria-selected", "true");
  await page.getByRole("tab", { name: /Checks/ }).click();
  for (const outcome of ["Failed", "Passed", "Inconclusive", "Skipped"]) {
    await expect(page.getByText(outcome, { exact: true }).first()).toBeVisible();
  }
  await page.getByRole("tab", { name: /Access/ }).click();
  await expect(page.getByRole("table")).toBeVisible();

  const download = page.waitForEvent("download");
  await page.getByRole("group", { name: "Export report" }).getByRole("link", { name: "Markdown" }).click();
  expect((await download).suggestedFilename()).toMatch(/\.md$/);
});

test("a live run survives a reload", async ({ page }) => {
  const id = await startRun(page, "GET /users/search");
  await page.goto(`/runs/${id}`);
  await expect(page.getByRole("listbox").getByRole("option").first()).toBeVisible();
  await page.reload();
  await expect(page.getByRole("link", { name: "View result" })).toBeVisible();
  // Replayed and live events together, each request once.
  const numbers = await page.getByRole("listbox").getByRole("option").evaluateAll((rows) => rows.map((row) => row.id));
  expect(new Set(numbers).size).toBe(numbers.length);
  await page.getByRole("listbox").getByRole("option").first().click();
  await expect(page.getByRole("heading", { name: /^Request \d+$/ })).toBeVisible();
});

test("thousands of requests stay virtualized", async ({ page }) => {
  await reset(page, { flood: 4000 });
  const id = await startRun(page, "GET /users/search");
  await page.goto(`/runs/${id}`);
  await expect(page.getByRole("link", { name: "View result" })).toBeVisible({ timeout: 45_000 });
  await expect(page.getByRole("heading", { name: /^Requests 4,0\d\d$/ })).toBeVisible();
  expect(await page.getByRole("listbox").getByRole("option").count()).toBeLessThan(80);
  const list = page.getByRole("listbox");
  await list.focus();
  await page.keyboard.press("Home");
  await expect(page.getByRole("heading", { name: "Request 1" })).toBeVisible();
});

test("the kill switch is shown everywhere and blocks new runs", async ({ page }) => {
  const project = await firstProject(page);
  await page.goto(`/projects/${project}/endpoint?id=${encodeURIComponent("GET /users/search")}`);
  await page.getByRole("button", { name: "Kill switch" }).click();
  await page.getByRole("button", { name: "Engage kill switch" }).click();
  await expect(page.getByText("Kill switch engaged.", { exact: true })).toBeVisible();
  await expect(page.getByRole("button", { name: "Start test" })).toBeDisabled();
  await page.getByRole("button", { name: "Kill switch engaged" }).click();
  await page.getByRole("button", { name: "Release kill switch" }).click();
  await expect(page.getByRole("button", { name: "Start test" })).toBeEnabled();
});

test("text from the tested app is shown as text, never run or linked", async ({ page }) => {
  const id = await finishedRun(page, "GET /users/search");
  const hostile = '<img src=x onerror="window.pwned=1"><a href="https://evil.example/">open</a> javascript:alert(1)';
  await page.route(`**/api/sessions/${id}/result`, async (route) => {
    const response = await route.fetch();
    const result = (await response.json()) as { findings: { id: string; evidence: { response?: { body: string } | null } }[] };
    for (const finding of result.findings) if (finding.evidence.response) finding.evidence.response.body = hostile;
    await route.fulfill({ response, json: result });
  });
  await page.goto(`/runs/${id}/result`);
  await expect(page.getByText("onerror=").first()).toBeVisible();
  await expect(page.locator('img[src="x"], a[href*="evil.example"], a[href^="javascript:"]')).toHaveCount(0);
  expect(await page.evaluate(() => "pwned" in window)).toBe(false);
});

/** By path: a glob would also catch the dev server's own `src/api/` modules. */
const isApi = (url: URL) => url.pathname.startsWith("/api/");

test("says when Docker is off, the server is gone or the window is signed out", async ({ page }) => {
  await reset(page, { docker: false });
  const project = await firstProject(page);
  await page.goto(`/projects/${project}/endpoint?id=${encodeURIComponent("GET /users/search")}`);
  await expect(page.getByText("Docker is not running.")).toBeVisible();
  await expect(page.getByText("Only source analysis can run without Docker.")).toBeVisible();

  await page.route(isApi, (route) => route.abort());
  await page.goto("/history");
  await expect(page.getByText("Server offline")).toBeVisible();

  await page.unroute(isApi);
  await page.route(isApi, (route) => route.fulfill({ status: 401, json: { error: "unauthorized" } }));
  await page.goto("/findings");
  await expect(page.getByRole("heading", { name: "Open Proofcell with the link it printed when it started." })).toBeVisible();
});

test("the dependency map keeps a margin as the window changes", async ({ page }) => {
  const project = await firstProject(page);
  await page.goto(`/projects/${project}/endpoint?id=${encodeURIComponent("GET /orders/:id")}`);
  const nodes = page.locator(".react-flow__node");
  // 1360 and up has the endpoint list beside the map, 1280 has not.
  for (const width of [1440, 1100, 760, 1280, 1360]) {
    await page.setViewportSize({ width, height: 900 });
    await expect(nodes.first()).toBeVisible();
    // Polled: the map refits a frame after the panel changes size.
    await expect
      .poll(
        () =>
          page.locator(".react-flow").evaluate((map) => {
          const edge = map.getBoundingClientRect();
          return Math.min(
            ...[...map.querySelectorAll(".react-flow__node")].map((node) => {
              const box = node.getBoundingClientRect();
              return Math.min(box.left - edge.left, edge.right - box.right, box.top - edge.top, edge.bottom - box.bottom);
            }),
          );
        }),
        { message: `smallest margin at ${String(width)} px wide` },
      )
      .toBeGreaterThanOrEqual(24);
  }
});

test("a second run is compared with the first, problems first", async ({ page }) => {
  await finishedRun(page, "GET /users/search");
  const second = await finishedRun(page, "GET /users/search");
  await page.goto(`/runs/${second}/result?tab=changes`);
  const panel = page.getByRole("tabpanel");
  await expect(panel.getByText("Compared with the run of")).toBeVisible();
  const order = await panel.innerText();
  const at = ["New", "Not verified", "Still there", "Fixed"].map((title) => order.search(new RegExp(`^${title}\\b`, "m")));
  expect(at.every((position) => position >= 0)).toBe(true);
  expect([...at].sort((a, b) => a - b)).toEqual(at);
  await expect(panel.getByRole("button", { name: "Copy again" })).toBeVisible();
  // Two problems can share a title; how each was found tells them apart.
  await expect(panel.getByRole("link").filter({ hasText: "by request" }).first()).toBeVisible();
  await expect(panel.getByRole("link").filter({ hasText: "in source" }).first()).toBeVisible();

  // On a phone every tab is in view, not only the open one.
  await page.setViewportSize({ width: 375, height: 780 });
  await page.reload();
  await expect(page.getByRole("tab", { name: "Changes" })).toBeInViewport({ ratio: 1 });
  for (const tab of await page.getByRole("tablist").first().getByRole("tab").all()) await expect(tab).toBeInViewport({ ratio: 1 });
});

test("with no earlier run the comparison is not asked for", async ({ page }) => {
  const id = await finishedRun(page, "GET /users/search");
  const asked: number[] = [];
  page.on("response", (r) => r.url().includes("/diff") && asked.push(r.status()));
  await page.goto(`/runs/${id}/result?tab=changes`);
  await expect(page.getByText("Nothing to compare with")).toBeVisible();
  expect(asked).toEqual([]);
});

test("a comparison that fails for another reason says so", async ({ page }) => {
  await finishedRun(page, "GET /users/search");
  const second = await finishedRun(page, "GET /users/search");
  await page.route(`**/api/sessions/${second}/diff`, (route) => route.fulfill({ status: 500, json: { error: "the store could not be read" } }));
  await page.goto(`/runs/${second}/result?tab=changes`);
  await expect(page.getByRole("tabpanel").getByRole("alert")).toContainText("the store could not be read");
});
