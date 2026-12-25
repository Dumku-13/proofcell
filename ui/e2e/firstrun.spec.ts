import { expect, expectNoViolations, reset, smallTargets, test } from "./support";
import type { Page } from "@playwright/test";

const samples = (page: Page) => page.getByRole("region", { name: "Sample apps" });

test("from an empty start to a first result, with what each step takes", async ({ page }) => {
  await reset(page, { empty: true });
  await page.goto("/");
  await expect(samples(page)).toContainText("security flaws planted on purpose");
  await expect(samples(page)).toContainText("only ever run inside the sandbox");
  const steps = page.getByRole("region", { name: "Steps to a first result" });
  await expect(steps).toContainText("About 10 seconds");
  await expect(steps).toContainText("one to two minutes");
  await expect(steps).toContainText("well under a minute");

  // One click to an imported project.
  await samples(page).getByRole("button", { name: "Import the Express sample" }).click();
  await expect(page.getByRole("heading", { level: 1, name: "vuln-express" })).toBeVisible();

  const next = page.getByRole("region", { name: "First result" });
  await expect(next).toContainText("About 10 seconds");
  await expect(next).toContainText("one to two minutes");
  await next.getByRole("link", { name: "Scan the source" }).click();
  await page.getByRole("button", { name: "Scan whole project" }).click();
  await expect(page.getByText("Scan finished:")).toBeVisible();
  // A result now exists: the way to it has nothing left to say.
  await page.getByRole("tab", { name: /Endpoints/ }).click();
  await expect(page.getByRole("link", { name: /\/users\/search/ }).first()).toBeVisible();
  await expect(next).toHaveCount(0);

  await page.getByRole("link", { name: /\/users\/search/ }).first().click();
  await expect(page.getByRole("button", { name: "Start test" })).toBeVisible();
  await expect(page.getByText("one to two minutes")).toBeVisible();
});

test("the import screen offers the sample apps", async ({ page }) => {
  await reset(page, { empty: true });
  await page.goto("/import");
  await samples(page).getByRole("button", { name: "Import the FastAPI sample" }).click();
  await expect(page.getByRole("heading", { level: 1, name: "vuln-fastapi" })).toBeVisible();
});

for (const [name, answer] of [
  ["a server without sample apps", { status: 200, json: { samples: [] } }],
  ["an older server", { status: 404, json: { error: "No such thing." } }],
] as const) {
  test(`${name} offers none`, async ({ page }) => {
    await reset(page, { empty: true });
    await page.route("**/api/samples", (route) => route.fulfill(answer));
    for (const path of ["/", "/import"]) {
      const asked = page.waitForResponse("**/api/samples");
      await page.goto(path);
      await asked;
      await expect(page.getByRole("heading", { level: 1 })).toBeVisible();
      await expect(samples(page)).toHaveCount(0);
    }
  });
}

test.describe("phone", () => {
  test.use({ viewport: { width: 375, height: 780 } });

  test("the first screens fit, pass axe and have targets big enough", async ({ page }) => {
    await reset(page, { empty: true });
    for (const path of ["/", "/import", "sample"]) {
      if (path === "sample") await samples(page).getByRole("button", { name: "Import the Express sample" }).click();
      else await page.goto(path);
      await expect(page.getByRole("region", { name: path === "sample" ? "First result" : "Sample apps" })).toBeVisible();
      await expect(page.locator('[aria-busy="true"]')).toHaveCount(0);
      expect(await page.evaluate(() => document.documentElement.scrollWidth - window.innerWidth)).toBeLessThanOrEqual(0);
      await expectNoViolations(page);
      expect(await smallTargets(page)).toEqual([]);
    }
  });
});
