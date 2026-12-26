/** The states a first walk does not pass through: dialogs, errors, empty lists and outages. */
import type { Page } from "@playwright/test";
import { expect, expectNoViolations, finishedRun, firstProject, reset, startRun, test } from "./support";

const fits = async (page: Page) => expect(await page.evaluate(() => document.documentElement.scrollWidth - window.innerWidth)).toBeLessThanOrEqual(0);
const calm = async (page: Page) => {
  await expect(page.locator('[aria-busy="true"]')).toHaveCount(0);
  await fits(page);
  await expectNoViolations(page);
};
const isApi = (url: URL) => url.pathname.startsWith("/api/");
const endpoint = (project: string, id: string) => `/projects/${project}/endpoint?id=${encodeURIComponent(id)}`;

for (const [size, viewport] of [
  ["desktop", { width: 1440, height: 900 }],
  ["phone", { width: 375, height: 780 }],
] as const) {
  test.describe(size, () => {
    test.use({ viewport });

    test("dialogs pass axe, take the keyboard and give it back", async ({ page }) => {
      const project = await firstProject(page);

      /** Opened and closed by keyboard: focus goes in, and returns to what opened it. */
      const dialog = async (opener: string, name: string | RegExp) => {
        const button = page.getByRole("button", { name: opener, exact: true });
        await button.focus();
        await page.keyboard.press("Enter");
        const box = page.getByRole("dialog", { name });
        await expect(box).toBeVisible();
        expect(await box.evaluate((el) => el.contains(document.activeElement))).toBe(true);
        await calm(page);
        await page.keyboard.press("Escape");
        await expect(box).toBeHidden();
        await expect(button).toBeFocused();
      };

      await page.goto(`/projects/${project}`);
      await dialog("Remove project", /^Remove /);
      await dialog("Kill switch", "Engage the kill switch?");
      await page.goto(`/projects/${project}?tab=dependencies`);
      await dialog("Check for known vulnerabilities", "Send the package list to api.osv.dev?");
      await page.goto(endpoint(project, "GET /users/search"));
      await dialog("Edit the request that works", "A request that works");

      await page.goto("/");
      await page.keyboard.press("Control+K");
      await expect(page.getByRole("combobox")).toBeFocused();
      await page.keyboard.type("zzzz-nothing");
      await calm(page);
      await page.keyboard.press("Escape");
    });

    test("lists with nothing to show say so and pass axe", async ({ page }) => {
      await finishedRun(page, "GET /users/search");
      for (const [path, says] of [
        ["/findings?q=zzzz", "No finding matches these filters"],
        ["/history?q=zzzz", "No run matches these filters"],
        ["/audit?q=zzzz", "Nothing matches"],
        [`/projects/${await firstProject(page)}?q=zzzz`, "No endpoint matches the filter"],
      ] as const) {
        await page.goto(path);
        await expect(page.getByText(says)).toBeVisible();
        await calm(page);
      }
    });

    test("before any run, nothing reads as a pass", async ({ page }) => {
      await page.goto("/");
      await expect(page.getByText("No endpoint has been tested yet.")).toBeVisible();
      await expect(page.getByText("No open problems")).toHaveCount(0);
      await page.goto("/findings");
      await expect(page.getByText("No findings to show")).toBeVisible();
      await expect(page.getByText("says nothing about what was not tested or scanned")).toBeVisible();
      await calm(page);
    });

    test("errors, an outage, a signed-out window and the kill switch pass axe", async ({ page }) => {
      const project = await firstProject(page);
      for (const path of ["/runs/00000000-0000-0000-0000-000000000000/result", "/runs/00000000-0000-0000-0000-000000000000", "/projects/00000000-0000-0000-0000-000000000000", endpoint(project, "GET /gone")]) {
        await page.goto(path);
        await expect(page.locator("main")).not.toBeEmpty();
        await page.waitForLoadState("networkidle").catch(() => {});
        await calm(page);
      }

      await page.goto("/import");
      await page.getByLabel("Folder path").fill("C:\\no\\such\\folder");
      await page.getByRole("button", { name: "Import", exact: true }).click();
      await expect(page.getByRole("alert").first()).toBeVisible();
      await calm(page);

      await page.request.post("/api/kill", { data: { engaged: true } });
      await page.goto(endpoint(project, "GET /users/search"));
      await expect(page.getByText("Kill switch engaged.")).toBeVisible();
      await calm(page);

      await reset(page, { docker: false });
      await page.goto(endpoint(await firstProject(page), "GET /users/search"));
      await expect(page.getByText("Docker is not running.")).toBeVisible();
      await calm(page);

      await page.route(isApi, (route) => route.abort());
      await page.goto("/history");
      await expect(page.getByText("Server offline")).toBeVisible();
      await calm(page);
      await page.unroute(isApi);
      await page.route(isApi, (route) => route.fulfill({ status: 401, json: { error: "unauthorized" } }));
      await page.goto("/findings");
      await expect(page.getByRole("heading", { name: "Open Proofcell with the link it printed when it started." })).toBeVisible();
      await calm(page);
    });

    test("a run under way and one that failed pass axe", async ({ page }) => {
      // Enough requests that the run is still going when its screen is up.
      await reset(page, { flood: 12000 });
      const live = await startRun(page, "GET /users/search");
      await page.goto(`/runs/${live}`);
      await expect(page.getByRole("button", { name: /Cancel/ }).first()).toBeVisible();
      await calm(page);
      await page.goto(`/runs/${live}/result`);
      await calm(page);

      await reset(page, { crash: true });
      const crashed = await startRun(page, "GET /users/search");
      await expect.poll(async () => ((await (await page.request.get(`/api/sessions/${crashed}`)).json()) as { status: string }).status).toBe("failed");
      for (const path of [`/runs/${crashed}`, `/runs/${crashed}/result`]) {
        await page.goto(path);
        await expect(page.getByRole("heading", { level: 1 })).toBeVisible();
        await calm(page);
      }
    });
  });
}

test("on a phone the history says which project and when", async ({ page }) => {
  await page.setViewportSize({ width: 375, height: 780 });
  await finishedRun(page, "GET /users/search");
  await page.goto("/history");
  await expect(page.getByRole("cell", { name: /GET \/users\/search/ })).toContainText(/vuln-express.*(now|ago)/);
});
