import AxeBuilder from "@axe-core/playwright";
import { expect, test as base, type Page } from "@playwright/test";
import { fileURLToPath } from "node:url";

export const FIXTURE = fileURLToPath(new URL("../../fixtures/vuln-express", import.meta.url));
export const ALL_SUITES = ["injection", "validation", "authentication", "authorization", "canary", "static"];

/** Every test starts from a fresh mock and fails on a page error or a request that leaves this machine. */
export const test = base.extend<{ guard: undefined }>({
  guard: [
    async ({ page }, use) => {
      await reset(page);
      const problems: string[] = [];
      page.on("pageerror", (error) => problems.push(error.message));
      page.on("request", (request) => {
        const url = new URL(request.url());
        if (url.protocol.startsWith("http") && url.hostname !== "127.0.0.1") problems.push(`external request: ${url.href}`);
      });
      await use(undefined);
      expect(problems).toEqual([]);
    },
    { auto: true },
  ],
});

export async function reset(page: Page, options: { empty?: boolean; docker?: boolean; flood?: number; deps?: string; map?: string; crash?: boolean; standins?: boolean; refused?: boolean; strict?: boolean; leftBehind?: boolean; endpoints?: number; fastapi?: boolean; semgrep?: string } = {}) {
  const response = await page.request.post("/api/__mock/reset", { data: options });
  expect(response.ok()).toBe(true);
}

export async function firstProject(page: Page): Promise<string> {
  const projects = (await (await page.request.get("/api/projects")).json()) as { id: string }[];
  const [project] = projects;
  if (!project) throw new Error("the mock has no project");
  return project.id;
}

export async function startRun(page: Page, endpoint: string): Promise<string> {
  const response = await page.request.post("/api/sessions", {
    data: { project_id: await firstProject(page), endpoint_id: endpoint, suites: ALL_SUITES },
  });
  expect(response.ok()).toBe(true);
  return ((await response.json()) as { id: string }).id;
}

export async function finishedRun(page: Page, endpoint: string): Promise<string> {
  const id = await startRun(page, endpoint);
  await expect
    .poll(async () => ((await (await page.request.get(`/api/sessions/${id}`)).json()) as { status: string }).status)
    .toBe("completed");
  return id;
}

export async function expectNoViolations(page: Page) {
  const { violations } = await new AxeBuilder({ page }).analyze();
  expect(violations.map((v) => `${v.id}: ${v.nodes.map((n) => n.target.join(" ")).join(", ")}`)).toEqual([]);
}

/**
 * WCAG 2.5.8: links and buttons are at least 24 px to hit. A link inside a
 * sentence is exempt, and so are third-party widgets (the editor, the map credit).
 */
export async function smallTargets(page: Page): Promise<string[]> {
  return page.evaluate(() =>
    [...document.querySelectorAll<HTMLElement>("a[href], button")]
      .filter((el) => {
        const box = el.getBoundingClientRect();
        if (!box.width || !box.height || box.bottom < 0 || box.right < 0) return false;
        if (el.closest(".monaco-editor, .react-flow__attribution")) return false;
        const sentence = [...(el.parentElement?.childNodes ?? [])].some(
          (node) => node.nodeType === Node.TEXT_NODE && !!node.textContent?.trim().replace(/^[.,]+$/, ""),
        );
        if (sentence && getComputedStyle(el).display === "inline") return false;
        return box.height < 23.5 || box.width < 23.5;
      })
      .map((el) => `${el.tagName.toLowerCase()} "${el.textContent.trim().slice(0, 30)}" ${Math.round(el.getBoundingClientRect().height)}px`),
  );
}

export { expect };
