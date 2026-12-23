import { readFile } from "node:fs/promises";
import type { Page } from "@playwright/test";
import { expect, expectNoViolations, firstProject, reset, smallTargets, test } from "./support";

const CHECK = "Check for known vulnerabilities";

/** Opens the tab on a mock set to one scenario, and records every check that is sent. */
async function open(page: Page, deps = "advisories") {
  await reset(page, { deps });
  const sent: unknown[] = [];
  page.on("request", (request) => {
    if (request.url().endsWith("/dependencies/check")) sent.push(request.postDataJSON());
  });
  const project = await firstProject(page);
  await page.goto(`/projects/${project}?tab=dependencies`);
  return { sent, project, panel: page.getByRole("tabpanel") };
}

async function check(page: Page) {
  await page.getByRole("button", { name: CHECK }).click();
  await page.getByRole("button", { name: "Send and check" }).click();
}

const row = (page: Page, name: string) => page.getByRole("row").filter({ has: page.getByRole("cell", { name, exact: true }) });

test("never checked: nothing is sent until it is confirmed, every time", async ({ page }) => {
  const { sent, panel } = await open(page);
  await expect(panel.getByRole("heading", { name: "Not checked for known vulnerabilities" })).toBeVisible();
  await expect(row(page, "express")).toContainText("Not checked");
  await expect(row(page, "express")).toContainText("Direct");
  await expect(panel).not.toContainText("None found");
  await expect(panel.getByRole("combobox", { name: "Result" })).toHaveCount(0);

  // Keyboard: the dialog opens on the safe choice and Escape leaves without sending.
  await panel.getByRole("button", { name: CHECK }).press("Enter");
  const dialog = page.getByRole("dialog");
  await expect(dialog).toContainText(/names and versions of \d+ packages from package-lock\.json/);
  await expect(dialog).toContainText("api.osv.dev");
  await expect(dialog).toContainText("Private packages hosted there cannot be told apart from public ones, so their names are sent too.");
  await expect(dialog).toContainText("Packages from other registries, Git and folders are never sent.");
  await expect(dialog.getByRole("button", { name: "Cancel" })).toBeFocused();
  await expectNoViolations(page);
  await page.keyboard.press("Escape");
  await expect(dialog).toBeHidden();
  expect(sent).toEqual([]);

  await check(page);
  await expect(panel.getByRole("heading", { name: /3 known vulnerabilities in 2 packages/ })).toBeVisible();
  expect(sent).toEqual([{ allow_network: true }]);
  await panel.getByRole("button", { name: CHECK }).click();
  await expect(dialog).toBeVisible();
  await dialog.getByRole("button", { name: "Cancel" }).click();
  expect(sent).toHaveLength(1);
});

test("with advisories: rated and unrated, safe links, summaries as text", async ({ page }) => {
  const { panel } = await open(page);
  await check(page);
  const express = row(page, "express");
  await expect(express).toContainText("Critical");
  await expect(express).toContainText("CVE-0000-0001");
  await expect(express.getByRole("link", { name: /CVE-/ })).toHaveCount(0);
  await expect(express).toContainText("Fixed in 99.0.0");
  await expect(express).toContainText("No fixed version listed");
  await expect(express).toContainText("<img src=x onerror=alert(1)> and [a link](https://example.invalid/)");
  await expect(express.locator("img")).toHaveCount(0);
  await expect(express.getByRole("link")).toHaveCount(2);
  const link = express.getByRole("link", { name: /GHSA-mock-0001/ });
  await expect(link).toHaveAttribute("href", "https://example.invalid/advisories/GHSA-mock-0001");
  await expect(link).toHaveAttribute("target", "_blank");
  await expect(link).toHaveAttribute("rel", "noopener noreferrer");

  const qs = row(page, "qs");
  await expect(qs).toContainText("Not rated");
  await expect(qs).not.toContainText("Low");
  await expect(qs).toContainText("GHSA-mock-0003");
  await expect(qs.getByRole("link")).toHaveCount(0);

  await panel.getByRole("combobox", { name: "Result" }).selectOption("found");
  await expect(panel.getByRole("row")).toHaveCount(3);
  await panel.getByRole("searchbox", { name: "Filter packages" }).fill("ghsa-mock-0003");
  await expect(panel.getByRole("row")).toHaveCount(2);
  await panel.getByRole("searchbox", { name: "Filter packages" }).fill("no such thing");
  await expect(panel).toContainText("No package matches the filters");
});

test("checked with nothing found", async ({ page }) => {
  const { panel } = await open(page, "clean");
  await check(page);
  await expect(panel.getByRole("heading", { name: /^No known vulnerabilities in \d+ packages$/ })).toBeVisible();
  await expect(panel).toContainText("Checked ");
  await expect(row(page, "express")).toContainText("None found");
  await expect(panel.getByRole("list", { name: "Packages not checked" })).toHaveCount(0);
});

test("some packages not checked: says which and why, never calls them clear", async ({ page }) => {
  const { panel } = await open(page, "partial");
  await expect(panel.getByRole("heading", { name: "Not checked for known vulnerabilities" })).toBeVisible();
  await panel.getByRole("button", { name: CHECK }).click();
  const total = Number(/(\d+) packages in package-lock/.exec(await panel.innerText())?.[1]);
  await expect(page.getByRole("dialog")).toContainText(`names and versions of ${total - 2} packages`);
  await page.getByRole("button", { name: "Send and check" }).click();
  await expect(panel.getByRole("heading", { name: /in the \d+ packages checked, 2 not checked$/ })).toBeVisible();
  const reasons = panel.getByRole("list", { name: "Packages not checked" });
  await expect(reasons).toContainText("mock-test-runner@1.0.0 it does not come from the npm registry");
  await expect(reasons).toContainText("does not say where it comes from");
  await expect(row(page, "express")).toContainText("None found");
  // Only the rows in view are rendered, so ask for one by name.
  const filter = panel.getByRole("searchbox", { name: "Filter packages" });
  for (const name of ["qs", "mock-test-runner"]) {
    await filter.fill(name);
    await expect(row(page, name)).toContainText("Not checked:");
    await expect(row(page, name)).not.toContainText("None found");
  }
  await filter.fill("");
  await panel.getByRole("combobox", { name: "Result" }).selectOption("unchecked");
  await expect(panel.getByRole("row")).toHaveCount(3);
});

test("no lockfile: says so and offers no check", async ({ page }) => {
  const { sent, panel } = await open(page, "nolock");
  await expect(panel).toContainText("No lockfile, so nothing can be checked");
  await expect(panel).toContainText("yarn.lock or pnpm-lock.yaml");
  await expect(panel.getByRole("button", { name: CHECK })).toHaveCount(0);
  await expect(panel.getByRole("link", { name: /SBOM/ })).toHaveCount(0);
  await expect(panel.getByRole("table")).toHaveCount(0);
  expect(sent).toEqual([]);
});

test("an unreadable lockfile: says why, not that there is none", async ({ page }) => {
  const { panel } = await open(page, "badlock");
  await expect(panel).toContainText("The lockfile could not be read");
  await expect(panel).toContainText("yarn.lock: this yarn.lock format is not supported");
  await expect(panel).not.toContainText("has none of them");
  await expect(panel.getByRole("button", { name: CHECK })).toHaveCount(0);
});

test("nothing can be sent: says so and offers no check", async ({ page }) => {
  const { sent, panel } = await open(page, "private");
  await expect(panel.getByRole("heading", { name: "None of these packages can be checked" })).toBeVisible();
  await expect(panel.getByRole("button", { name: CHECK })).toHaveCount(0);
  await expect(panel.getByRole("list", { name: "Packages not checked" })).toContainText("@acme/ui@1.0.0");
  await expect(row(page, "@acme/ui")).toContainText("Not checked:");
  expect(sent).toEqual([]);
});

test("service not reachable: says nothing was checked and keeps the earlier result", async ({ page }) => {
  const { panel } = await open(page, "unreachable");
  await check(page);
  const alert = panel.getByRole("alert");
  await expect(alert).toContainText("could not be reached. Nothing was checked.");
  await expect(panel.getByRole("heading", { name: "Not checked for known vulnerabilities" })).toBeVisible();
  await expect(panel).not.toContainText("None found");

  // A later failure must not wipe what an earlier check found.
  await reset(page, { deps: "advisories" });
  await page.goto(`/projects/${await firstProject(page)}?tab=dependencies`);
  await check(page);
  await expect(panel.getByRole("heading", { name: /3 known vulnerabilities/ })).toBeVisible();
  await page.route(
    (url) => url.pathname.endsWith("/dependencies/check"),
    (route) => route.fulfill({ status: 502, json: { error: "api.osv.dev timed out." } }),
  );
  await check(page);
  await expect(alert).toContainText("The results shown are from the check of");
  await expect(panel.getByRole("heading", { name: /3 known vulnerabilities/ })).toBeVisible();
});

test("copying the project again forgets the check", async ({ page }) => {
  const { panel } = await open(page);
  await check(page);
  await expect(panel.getByRole("heading", { name: /3 known vulnerabilities/ })).toBeVisible();
  await page.getByRole("button", { name: "Copy again" }).click();
  await expect(panel.getByRole("heading", { name: "Not checked for known vulnerabilities" })).toBeVisible();
});

test("the SBOM downloads and thousands of packages stay virtualized", async ({ page }) => {
  const { panel } = await open(page, "many");
  const table = panel.getByRole("table", { name: "Dependencies" });
  await expect(table).toBeVisible();
  const total = Number(await table.getAttribute("aria-rowcount"));
  expect(total).toBeGreaterThan(3000);
  expect(await panel.getByRole("row").count()).toBeLessThan(80);
  const scroller = table.locator('[role="rowgroup"][tabindex="0"]');
  await scroller.focus();
  await page.keyboard.press("End");
  await expect(table.locator(`[role="row"][aria-rowindex="${String(total)}"]`)).toBeVisible();
  await panel.getByRole("searchbox", { name: "Filter packages" }).fill("mock-package-1234");
  await expect(row(page, "mock-package-1234")).toBeVisible();

  const [download] = await Promise.all([page.waitForEvent("download"), panel.getByRole("link", { name: /SBOM/ }).click()]);
  expect(download.suggestedFilename()).toMatch(/^proofcell-.+\.cdx\.json$/);
  const sbom = JSON.parse(await readFile(await download.path(), "utf8")) as { bomFormat: string; components: unknown[] };
  expect(sbom.bomFormat).toBe("CycloneDX");
  expect(sbom.components.length).toBeGreaterThan(3000);
});

for (const [name, viewport] of [
  ["desktop", { width: 1440, height: 900 }],
  ["phone", { width: 375, height: 780 }],
] as const) {
  test.describe(name, () => {
    test.use({ viewport });

    test("every dependency state passes axe and fits the width", async ({ page }) => {
      test.setTimeout(150_000);
      for (const deps of ["advisories", "clean", "partial", "nolock", "unreachable"]) {
        await test.step(deps, async () => {
          const { panel } = await open(page, deps);
          const assess = async () => {
            await expect(page.locator('[aria-busy="true"]')).toHaveCount(0);
            expect(await page.evaluate(() => document.documentElement.scrollWidth - window.innerWidth)).toBeLessThanOrEqual(0);
            await expectNoViolations(page);
            if (name === "phone") expect.soft(await smallTargets(page), deps).toEqual([]);
          };
          await expect(panel.locator("h2, p").first()).toBeVisible();
          await assess();
          if (deps === "nolock") return;
          await check(page);
          if (deps === "unreachable") await expect(panel.getByRole("alert")).toBeVisible();
          else await expect(panel).toContainText("Checked ");
          await assess();
        });
      }
    });
  });
}
