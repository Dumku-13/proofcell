/** `pnpm dev:mock`: the mock server plus Vite pointed at it. Development only. */
import { spawn } from "node:child_process";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";

const root = join(dirname(fileURLToPath(import.meta.url)), "..");
const mockPort = process.env.MOCK_PORT ?? "7879";
const env = { ...process.env, MOCK_PORT: mockPort, PROOFCELL_API: `http://127.0.0.1:${mockPort}` };

// Argument arrays, no shell: nothing here is interpolated into a command line.
const children = [
  spawn(process.execPath, [join(root, "dev", "mock-server.mjs")], { cwd: root, env, stdio: "inherit" }),
  spawn(process.execPath, [join(root, "node_modules", "vite", "bin", "vite.js")], { cwd: root, env, stdio: "inherit" }),
];

const stop = () => children.forEach((child) => child.kill());
for (const child of children) child.on("exit", (code) => (stop(), (process.exitCode = code ?? 0)));
process.on("SIGINT", stop);
process.on("SIGTERM", stop);
