import type { Page } from "@playwright/test";
import { expect, expectNoViolations, finishedRun, reset, smallTargets, test } from "./support";

async function fastapiProject(page: Page): Promise<string> {
  const projects = (await (await page.request.get("/api/projects")).json()) as { id: string; stack: string }[];
  const project = projects.find((p) => p.stack === "fastapi");
  if (!project) throw new Error("the mock has no FastAPI project");
  return project.id;
}

async function runOf(page: Page, project: string, endpoint: string): Promise<string> {
  const response = await page.request.post("/api/sessions", {
    data: { project_id: project, endpoint_id: endpoint, suites: ["injection", "static"] },
  });
  const { id } = (await response.json()) as { id: string };
  await expect
    .poll(async () => ((await (await page.request.get(`/api/sessions/${id}`)).json()) as { status: string }).status)
    .toBe("completed");
  return id;
}

const semgrep = (page: Page) => page.getByRole("region", { name: "Semgrep" });

test("a FastAPI project says its source is not tested until Semgrep is installed", async ({ page }) => {
  await reset(page, { fastapi: true, semgrep: "missing" });
  const project = await fastapiProject(page);
  await page.goto(`/projects/${project}?tab=scan`);

  await expect(page.getByText("FastAPI project.")).toBeVisible();
  await expect(semgrep(page)).toContainText("the source of this project is not tested");
  await expect(semgrep(page)).toContainText("410 MB from Docker Hub");
  await expect(semgrep(page)).toContainText("Nothing of your project is sent");
  await expect(page.getByRole("button", { name: "Scan whole project" })).toBeDisabled();
  await expect(page.getByText("Source not tested", { exact: true })).toBeVisible();
  await expectNoViolations(page);

  await semgrep(page).getByRole("button", { name: "Install Semgrep" }).click();
  await expect(page.getByRole("progressbar", { name: "Downloading Semgrep" })).toBeVisible();
  await expect(page.getByText("Semgrep is installed.")).toBeVisible();

  await page.getByRole("button", { name: "Scan whole project" }).click();
  await expect(page.getByText("in source, by Semgrep").first()).toBeVisible();
  await expectNoViolations(page);
});

test("a failed installation says why and can be tried again", async ({ page }) => {
  await reset(page, { fastapi: true, semgrep: "fail" });
  await page.goto(`/projects/${await fastapiProject(page)}?tab=scan`);
  await semgrep(page).getByRole("button", { name: "Install Semgrep" }).click();
  await expect(semgrep(page).getByRole("alert")).toContainText("Docker Hub could not be reached");
  await expect(semgrep(page).getByRole("button", { name: "Try the installation again" })).toBeEnabled();
  await expectNoViolations(page);
});

test("the endpoint screen says beforehand that the source part will not be tested", async ({ page }) => {
  await reset(page, { fastapi: true, semgrep: "missing" });
  await page.goto(`/projects/${await fastapiProject(page)}/endpoint?id=${encodeURIComponent("GET /orders/:id")}`);
  await expect(page.getByText("Will not be tested.")).toBeVisible();
  await expect(semgrep(page).getByRole("button", { name: "Install Semgrep" })).toBeVisible();
  await expect(page.getByText("depends on current_user")).toBeVisible();
  await expect(page.getByText("PyPI package").first()).toBeVisible();
  await expectNoViolations(page);
});

test("a run without Semgrep never shows the source as tested", async ({ page }) => {
  await reset(page, { fastapi: true, semgrep: "missing" });
  const run = await runOf(page, await fastapiProject(page), "GET /users/search");
  await page.goto(`/runs/${run}/result`);
  await expect(page.getByText("Source not tested.")).toBeVisible();
  // The reason is Semgrep's own note, not the count of files, and it is said once.
  const summary = page.getByRole("region", { name: "Summary" });
  await expect(summary).toContainText("Semgrep did not check these files: it is not installed");
  await expect(summary).not.toContainText("0 files read");
  await expect(summary.getByText(/not installed/)).toHaveCount(1);
  await expect(semgrep(page).getByRole("button", { name: "Install Semgrep" })).toBeVisible();
  await expectNoViolations(page);
});

test("a run in which Semgrep failed says that it did", async ({ page }) => {
  await reset(page, { fastapi: true, semgrep: "broken" });
  const run = await runOf(page, await fastapiProject(page), "GET /users/search");
  await page.goto(`/runs/${run}/result`);
  await expect(page.getByText("Source not tested.")).toBeVisible();
  await expect(page.getByRole("region", { name: "Summary" })).toContainText("Semgrep did not check these files: it failed");
});

test("an Express project offers Semgrep without calling its source untested", async ({ page }) => {
  await reset(page, { semgrep: "missing" });
  const run = await finishedRun(page, "GET /users/search");
  await page.goto(`/runs/${run}/result`);
  await expect(page.getByRole("heading", { level: 1 })).toBeVisible();
  await expect(page.getByText("Source not tested.")).toHaveCount(0);

  await page.getByRole("link", { name: "vuln-express" }).click();
  await page.getByRole("link", { name: "vuln-express" }).click();
  await page.getByRole("tab", { name: "Source scan" }).click();
  await expect(semgrep(page)).toContainText("Semgrep adds a second reading");
  await page.getByRole("button", { name: "Scan whole project" }).click();
  await expect(page.getByText("Scan finished:")).toBeVisible();
  // The scanner that did not run is not listed as a problem in the code.
  await expect(page.getByRole("list", { name: "Findings" })).not.toContainText("Semgrep did not run");
});

test("Docker not answering leaves nothing to install", async ({ page }) => {
  await reset(page, { fastapi: true, semgrep: "missing", docker: false });
  await page.goto(`/projects/${await fastapiProject(page)}?tab=scan`);
  await expect(semgrep(page)).toContainText("while Docker does not answer");
  await expect(semgrep(page).getByRole("button")).toHaveCount(0);
});

test.describe("phone", () => {
  test.use({ viewport: { width: 375, height: 780 } });

  test("the FastAPI screens fit, pass axe and have targets big enough", async ({ page }) => {
    await reset(page, { fastapi: true, semgrep: "missing" });
    const project = await fastapiProject(page);
    const run = await runOf(page, project, "GET /users/search");
    for (const path of [
      `/projects/${project}`,
      `/projects/${project}?tab=scan`,
      `/projects/${project}?tab=dependencies`,
      `/projects/${project}/endpoint?id=${encodeURIComponent("POST /tools/ping")}`,
      `/runs/${run}/result`,
    ]) {
      await test.step(path, async () => {
        await page.goto(path);
        await expect(page.getByRole("heading", { level: 1 })).toBeVisible();
        await expect(page.locator('[aria-busy="true"]')).toHaveCount(0);
        expect(await page.evaluate(() => document.documentElement.scrollWidth - window.innerWidth)).toBeLessThanOrEqual(0);
        await expectNoViolations(page);
        expect.soft(await smallTargets(page), path).toEqual([]);
      });
    }
  });
});

test("a requirements file is not made to say which packages are direct, or what their licences are", async ({ page }) => {
  await reset(page, { fastapi: true });
  const project = await fastapiProject(page);
  await page.goto(`/projects/${project}?tab=dependencies`);
  await expect(page.getByRole("cell", { name: "Not read" }).first()).toBeVisible();
  await expect(page.getByText("No license stated")).toHaveCount(0);
  await expect(page.getByRole("cell", { name: "Listed" }).first()).toBeVisible();
  await expect(page.getByRole("cell", { name: "Direct" })).toHaveCount(0);
  await expect(page.getByLabel("Dependency", { exact: true })).toHaveCount(0);
});
