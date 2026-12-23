import { expectNoViolations, expect, finishedRun, firstProject, reset, startRun, test } from "./support";

test("lanes show what each check sent, and why a skipped one sent nothing", async ({ page }) => {
  const id = await finishedRun(page, "GET /users/search");
  await page.goto(`/runs/${id}`);
  const lane = page.locator('li[data-outcome="failed"]').first();
  await expect(lane.getByRole("img")).toHaveAttribute("aria-label", /request/);
  expect(await lane.locator("rect[data-answer]").count()).toBeGreaterThan(0);
  const skipped = page.locator('li[data-outcome="skipped"]').first();
  await expect(skipped).toBeVisible();
  await expect(skipped.locator("rect[data-answer]")).toHaveCount(0);

  // A lane narrows the request list to its own requests.
  await lane.getByRole("button", { name: /show its requests/ }).click();
  await expect(page.getByText(/Showing the requests of .* only\./)).toBeVisible();
  await page.getByRole("button", { name: "Show all requests" }).click();
  await expect(page.getByText(/Showing the requests of/)).toHaveCount(0);

  // The same lanes in the result, from the stored events.
  await page.goto(`/runs/${id}/result?tab=checks`);
  await expect(page.locator('li[data-outcome="failed"] rect[data-answer]').first()).toBeAttached();
});

test("four thousand requests fit their lanes", async ({ page }) => {
  await reset(page, { flood: 4000 });
  const id = await startRun(page, "GET /users/search");
  await page.goto(`/runs/${id}`);
  await expect(page.getByRole("link", { name: "View result" })).toBeVisible({ timeout: 45_000 });
  expect(await page.locator("rect[data-answer]").count()).toBeLessThan(1500);
  await expect(page.getByText(/stands for up to \d+ requests/)).toBeVisible();
});

test("a clean-up failure stays in sight, also after a cancelled run", async ({ page }) => {
  await reset(page, { leftBehind: true });
  const id = await startRun(page, "GET /users/search");
  await page.request.post(`/api/sessions/${id}/cancel`, { data: {} });
  for (const path of [`/runs/${id}`, `/runs/${id}/result`]) {
    await page.goto(path);
    await expect(page.getByRole("alert").filter({ hasText: "The sandbox could not be removed" })).toBeVisible();
  }
  await page.goto("/history");
  await expect(page.getByText("The sandbox could not be removed")).toBeVisible();
});

test("a sandbox that could not be removed is never called destroyed", async ({ page }) => {
  await reset(page, { leftBehind: true });
  const id = await startRun(page, "GET /users/search");
  await page.goto(`/runs/${id}`);
  await expect(page.getByRole("alert").filter({ hasText: "The sandbox could not be removed" })).toBeVisible();
  const sandbox = page.getByRole("region", { name: "Sandbox", exact: true });
  await expect(sandbox).toContainText("Not removed. Its containers or network may still exist.");
  await expect(sandbox).not.toContainText("Destroyed");
  const steps = page.getByRole("list", { name: "Run progress" }).getByRole("listitem");
  await expect(steps.filter({ hasText: "Cleaning up" })).toContainText("stopped here");
  await expect(steps.filter({ hasText: "Testing" })).toContainText("done");

  await page.goto(`/runs/${id}/result?tab=environment`);
  await expect(sandbox).toContainText("Not removed.");
});

test("a run that failed before any check says nothing is known, not that nothing was found", async ({ page }) => {
  await reset(page, { crash: true });
  const id = await startRun(page, "GET /users/search");
  await page.goto(`/runs/${id}/result`);
  await expect(page.getByRole("region", { name: "Summary" })).toContainText("No check ran");
  await expect(page.getByRole("region", { name: "Summary" })).not.toContainText("passed");
  await expect(page.getByRole("tabpanel")).toContainText("The run failed before any check ran, so nothing is known about this endpoint.");
});

test("a replay that does not reproduce is not presented as fixed", async ({ page }) => {
  const id = await finishedRun(page, "GET /users/search");
  // The mock always reproduces; answer as the server does when it does not.
  await page.route("**/api/findings/*/replay", (route) =>
    route.fulfill({
      json: {
        request: { method: "GET", path: "/users/search", headers: {}, body: null },
        response: { status: 200, headers: {}, body: "[]", duration_ms: 1, truncated: false },
        reproduced: false,
      },
    }),
  );
  await page.goto(`/runs/${id}/result`);
  await page.getByRole("button", { name: "Replay request" }).click();
  await expect(page.getByRole("status").filter({ hasText: "Did not reproduce" })).toContainText("does not show it is fixed");
});

test("a result names the suites that were not run", async ({ page }) => {
  const project = await firstProject(page);
  const response = await page.request.post("/api/sessions", {
    data: { project_id: project, endpoint_id: "GET /users/search", suites: ["injection", "static"] },
  });
  const { id } = (await response.json()) as { id: string };
  await page.goto(`/runs/${id}`);
  await page.getByRole("link", { name: "View result" }).click();
  const summary = page.getByRole("region", { name: "Summary" });
  await expect(summary).toContainText("Not run: Input validation, Authentication, Authorization, Secret canaries");

  await page.goto(`/runs/${await finishedRun(page, "GET /users/search")}/result`);
  await expect(summary).not.toContainText("Not run");
});

test("stand-ins are named in the result and listed with the sandbox", async ({ page }) => {
  await reset(page, { standins: true });
  const id = await finishedRun(page, "GET /users/search");
  await page.goto(`/runs/${id}/result`);
  await expect(page.getByRole("link", { name: "Made-up environment values were used" })).toBeVisible();
  await page.getByRole("link", { name: /2 stand-ins ran in place of the original/ }).click();
  await expect(page.getByRole("list", { name: "Stand-ins" }).getByRole("listitem")).toHaveCount(2);
  // Values that were made up are not code that was replaced.
  await expect(page.getByRole("list", { name: "Made-up values" })).toContainText("PAYMENT_KEY, REPORT_REGION");
});

test("settings are saved, refused with the server's reason, and given up again", async ({ page }) => {
  const project = await firstProject(page);
  await page.goto(`/projects/${project}?tab=settings`);
  await expect(page.getByText("The project's own proofcell.json is in use")).toBeVisible();
  const save = page.getByRole("button", { name: "Save settings" });
  await expect(save).toBeDisabled();

  const replace = async (text: string) => {
    await page.locator(".monaco-editor .view-lines").click();
    await page.keyboard.press("Control+a");
    await page.keyboard.press("Delete");
    await page.keyboard.insertText(text);
  };
  await replace("{ not json");
  await save.click();
  // The editor keeps alert regions of its own.
  const refused = page.getByRole("alert").filter({ hasText: "Not saved. Nothing changed." });
  await expect(refused).toContainText("invalid proofcell.json");

  await replace('{"port":4100}');
  await save.click();
  await expect(page.getByText("Settings saved in Proofcell are in use")).toBeVisible();
  await expect(page.getByRole("definition").filter({ hasText: "4100" })).toBeVisible();

  await page.getByRole("button", { name: "Use the project's own file again" }).click();
  await page.getByRole("button", { name: "Delete saved settings" }).click();
  await expect(page.getByText("The project's own proofcell.json is in use")).toBeVisible();
  // The editor shows that file again, with nothing left to save.
  await expect(save).toBeDisabled();
  await expect(page.locator(".monaco-editor .view-lines")).not.toContainText("4100");
});

test("a run that could prove nothing says so before its figures, and where to fix it", async ({ page }) => {
  await reset(page, { refused: true });
  const id = await finishedRun(page, "GET /users/search");
  const doubt = "Most checks could not tell";
  // Where a test ends up once it has started one.
  await page.goto(`/runs/${id}`);
  await expect(page.getByText(doubt)).toBeVisible();

  await page.goto(`/runs/${id}/result`);
  const summary = page.getByRole("region", { name: "Summary" });
  await expect(summary).toContainText(doubt);
  await expect(summary).toContainText("This is not a clean result.");
  await expect(summary).toContainText("Add a request that works under samples");
  // Said first.
  expect((await summary.innerText()).startsWith(doubt)).toBe(true);
  await expectNoViolations(page);
  await summary.getByRole("link", { name: "Open the project settings" }).click();
  await expect(page).toHaveURL(/tab=settings/);
});

test("a run that sent nothing is not dressed as a pass", async ({ page }) => {
  await reset(page, { strict: true });
  const id = await startRun(page, "GET /users/search");
  // What to do about it is in sight, not folded away with the trace.
  await page.goto(`/runs/${id}`);
  await expect(page.getByRole("alert").getByRole("paragraph").filter({ hasText: "The app was given made-up values for PAYMENT_KEY." })).toBeVisible();
  await page.goto(`/runs/${id}/result`);
  const summary = page.getByRole("region", { name: "Summary" });
  await expect(summary).toContainText("Not tested: no request was sent.");
  await expect(summary.getByText("1 passed")).toHaveClass(/text-ink-3/);
  await expect(summary).toContainText("Made-up environment values were used");
});

test("a finished run that proved something carries no such note", async ({ page }) => {
  const id = await finishedRun(page, "GET /users/search");
  await page.goto(`/runs/${id}/result`);
  await expect(page.getByRole("region", { name: "Summary" })).not.toContainText("Most checks could not tell");
  await expect(page.getByRole("region", { name: "Summary" })).not.toContainText("Not tested");
});
