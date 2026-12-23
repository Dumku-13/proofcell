import { expect, expectNoViolations, finishedRun, firstProject, reset, smallTargets, test } from "./support";

async function screens(page: import("@playwright/test").Page) {
  const project = await firstProject(page);
  const run = await finishedRun(page, "GET /users/search");
  const result = (await (await page.request.get(`/api/sessions/${run}/result`)).json()) as { findings: { id: string }[] };
  return [
    `/runs/${run}/result?finding=${result.findings[0]?.id ?? ""}`,
    "/",
    "/import",
    "/projects",
    `/projects/${project}`,
    `/projects/${project}?tab=files&file=server.js`,
    `/projects/${project}?tab=scan`,
    `/projects/${project}?tab=dependencies`,
    `/projects/${project}?tab=settings`,
    `/projects/${project}?view=plate`,
    `/projects/${project}/endpoint?id=${encodeURIComponent("GET /orders/:id")}`,
    `/runs/${run}`,
    `/runs/${run}/result`,
    `/runs/${run}/result?tab=checks`,
    `/runs/${run}/result?tab=matrix`,
    `/runs/${run}/result?tab=changes`,
    `/runs/${run}/result?tab=environment`,
    "/findings",
    "/history",
    "/audit",
    "/nowhere",
  ];
}

for (const [name, viewport] of [
  ["desktop", { width: 1440, height: 900 }],
  ["phone", { width: 375, height: 780 }],
] as const) {
  test.describe(name, () => {
    test.use({ viewport });

    test("an empty installation passes axe and fits the width", async ({ page }) => {
      await reset(page, { empty: true });
      for (const path of ["/", "/projects", "/findings", "/history", "/audit", "/import"]) {
        await test.step(path, async () => {
          await page.goto(path);
          await expect(page.getByRole("heading", { level: 1 })).toBeVisible();
          await expect(page.locator('[aria-busy="true"]')).toHaveCount(0);
          expect(await page.evaluate(() => document.documentElement.scrollWidth - window.innerWidth)).toBeLessThanOrEqual(0);
          await expectNoViolations(page);
        });
      }
    });

    test("every screen passes axe, fits the width and has targets big enough", async ({ page }) => {
      test.setTimeout(150_000);
      for (const path of await screens(page)) {
        await test.step(path, async () => {
          await page.goto(path);
          await expect(page.getByRole("heading", { level: 1 })).toBeVisible();
          await expect(page.locator('[aria-busy="true"]')).toHaveCount(0);
          expect(await page.evaluate(() => document.documentElement.scrollWidth - window.innerWidth)).toBeLessThanOrEqual(0);
          await expectNoViolations(page);
          if (name === "phone") expect.soft(await smallTargets(page), path).toEqual([]);
        });
      }
    });
  });
}
