import { expect, expectNoViolations, finishedRun, firstProject, reset, smallTargets, test } from "./support";

// The fixture's proofcell.json has no sample for this one.
const ENDPOINT = "GET /orders/:id";

async function savedSample(page: Parameters<typeof firstProject>[0]) {
  const id = await firstProject(page);
  const response = await page.request.get(`/api/projects/${id}/samples?endpoint=${encodeURIComponent(ENDPOINT)}`);
  return ((await response.json()) as { sample: unknown }).sample;
}

test("a refused run offers the request it sent, and tests again with a better one", async ({ page }) => {
  await reset(page, { refused: true });
  const first = await finishedRun(page, ENDPOINT);
  await page.goto(`/runs/${first}/result`);
  await page.getByRole("button", { name: "Give a request that works" }).click();

  const dialog = page.getByRole("dialog", { name: "A request that works" });
  await expect(dialog).toContainText("answered with status 406");
  // A paragraph may not hold a dialog or a form.
  await expect(page.locator("p dialog, p form")).toHaveCount(0);
  await expect(dialog).toContainText("Use made-up credentials only.");
  await expect(dialog).toContainText("take the place of the project's own proofcell.json");
  await expect(dialog).toContainText("The source names: 7, 8");
  const q = dialog.getByLabel("id", { exact: true });
  // What was refused: the mock's ordinary request.
  await expect(q).toHaveValue("1");
  await page.screenshot({ path: "test-results/sample-desk.png" });
  await expectNoViolations(page);
  expect(await smallTargets(page)).toEqual([]);

  await q.fill("7");
  await dialog.getByRole("button", { name: "Add header" }).click();
  await dialog.getByLabel("Name of the new header").fill("x-tenant");
  await dialog.getByLabel("Value of x-tenant").fill("one");
  await dialog.getByRole("button", { name: "Save and test again" }).click();

  await page.waitForURL((url) => url.pathname.startsWith("/runs/") && !url.pathname.includes(first));
  expect(await savedSample(page)).toEqual({ params: { id: "7" }, query: {}, headers: { "x-tenant": "one" }, body: null });
  await expect(page.getByRole("link", { name: "View result" })).toBeVisible();
  await expect(page.getByText("Most checks could not tell")).toHaveCount(0);
});

test("on the endpoint page a sample is saved, shown again and removed", async ({ page }) => {
  const project = await firstProject(page);
  await page.goto(`/projects/${project}/endpoint?id=${encodeURIComponent(ENDPOINT)}`);
  const open = page.getByRole("button", { name: "Give a request that works" });
  await open.click();
  const dialog = page.getByRole("dialog", { name: "A request that works" });

  // Nothing filled in is nothing to save.
  await expect(dialog.getByRole("button", { name: "Save", exact: true })).toBeDisabled();
  await dialog.getByLabel("id", { exact: true }).fill("8");
  await dialog.getByRole("button", { name: "Save", exact: true }).click();
  await expect(dialog).toBeHidden();
  expect(await savedSample(page)).toMatchObject({ params: { id: "8" } });

  await page.getByRole("button", { name: "Edit the request that works" }).click();
  await expect(dialog.getByLabel("id", { exact: true })).toHaveValue("8");
  // Saved once: the settings already are Proofcell's.
  await expect(dialog).not.toContainText("take the place of");
  await dialog.getByRole("button", { name: "Remove this request" }).click();
  await expect(open).toBeVisible();
  expect(await savedSample(page)).toBeNull();
});

test("a body that is not JSON is not sent, and a refusal to save is said", async ({ page }) => {
  const project = await firstProject(page);
  await page.goto(`/projects/${project}/endpoint?id=${encodeURIComponent("POST /tools/ping")}`);
  await page.getByRole("button", { name: "Edit the request that works" }).click();
  const dialog = page.getByRole("dialog", { name: "A request that works" });
  // From the project's own file.
  await expect(dialog.getByLabel("Body, as JSON")).toHaveValue(/"localhost"/);
  const save = dialog.getByRole("button", { name: "Save", exact: true });
  await dialog.getByLabel("Body, as JSON").fill("{host");
  await expect(dialog).toContainText("The body is not valid JSON.");
  await expect(save).toBeDisabled();

  await dialog.getByLabel("Body, as JSON").fill('{"host":"a.test"}');
  await page.route("**/samples?**", (route) =>
    route.request().method() === "PUT" ? route.fulfill({ status: 409, json: { error: "This project is in use by a run." } }) : route.fallback(),
  );
  await save.click();
  await expect(dialog.getByRole("alert")).toContainText("This project is in use by a run.");
  await expect(dialog.getByLabel("Body, as JSON")).toHaveValue('{"host":"a.test"}');
});

test("the form fits a phone", async ({ page }) => {
  await page.setViewportSize({ width: 375, height: 780 });
  await reset(page, { refused: true });
  const id = await finishedRun(page, ENDPOINT);
  await page.goto(`/runs/${id}/result`);
  await page.getByRole("button", { name: "Give a request that works" }).click();
  await expect(page.getByRole("dialog").getByLabel("id", { exact: true })).toBeVisible();
  const wider = await page.evaluate(() => [document.documentElement, document.querySelector("dialog")].map((el) => (el ? el.scrollWidth - el.clientWidth : 0)));
  expect(wider.every((over) => over <= 1)).toBe(true);
  await page.screenshot({ path: "test-results/sample-phone.png" });
});
