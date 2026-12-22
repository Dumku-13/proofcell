import { defineConfig } from "@playwright/test";

/** End-to-end tests run against the mock server, never against a real one. */
// Ports of their own, away from the server (7878) and `pnpm dev:mock` (7879, 5173).
const UI = Number(process.env.E2E_UI_PORT ?? 45173);
const MOCK = Number(process.env.E2E_MOCK_PORT ?? 47879);

export default defineConfig({
  testDir: "e2e",
  // One mock server holds the state, so the tests take turns.
  workers: 1,
  fullyParallel: false,
  reporter: "list",
  timeout: 60_000,
  expect: { timeout: 15_000 },
  use: {
    baseURL: `http://127.0.0.1:${UI}`,
    // The Edge that ships with Windows, so no browser download. Set E2E_CHANNEL to use another.
    channel: process.env.E2E_CHANNEL ?? "msedge",
    trace: "retain-on-failure",
  },
  webServer: {
    command: "node dev/dev-mock.mjs",
    url: `http://127.0.0.1:${UI}/api/health`,
    env: { MOCK_PORT: String(MOCK), PROOFCELL_UI_PORT: String(UI), MOCK_SPEED: "0.15" },
    reuseExistingServer: false,
    timeout: 60_000,
  },
});
