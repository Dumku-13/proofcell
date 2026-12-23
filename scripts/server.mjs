// Shared by the acceptance scripts: a real server on a free port with a throwaway data folder.
import { execFileSync, spawn } from "node:child_process";
import { copyFileSync, mkdtempSync, rmSync } from "node:fs";
import { createServer } from "node:net";
import { tmpdir } from "node:os";
import { extname, join, resolve } from "node:path";

export const root = resolve(import.meta.dirname, "..");
// PC_SERVER tests a binary built elsewhere.
const exe = process.env.PC_SERVER ?? join(root, "target", process.env.PROFILE ?? "debug", process.platform === "win32" ? "pc-server.exe" : "pc-server");
export const docker = (...args) => execFileSync("docker", args, { encoding: "utf8" }).trim();
// Only this run's sandbox: other Proofcell instances may be running on this machine.
export const leftovers = (id) => ["ps -aq", "network ls -q"].map((c) => docker(...c.split(" "), "--filter", `label=proofcell.sandbox=${id}`)).join("").trim();
export const finished = (session) => ["completed", "failed", "cancelled"].includes(session.status);

const freePort = () => new Promise((done) => {
  const probe = createServer().listen(0, "127.0.0.1", () => {
    const { port } = probe.address();
    probe.close(() => done(port));
  });
});

export async function startServer() {
  const port = await freePort();
  const data = mkdtempSync(join(tmpdir(), "proofcell-e2e-"));
  // A private copy, so that a run neither blocks the next build nor is stopped with other servers.
  const copy = join(data, `proofcell-test${extname(exe)}`);
  copyFileSync(exe, copy);
  const server = spawn(copy, ["--port", String(port), "--data", data], { cwd: root });
  let output = "";
  for (const stream of [server.stdout, server.stderr]) stream.on("data", (d) => (output += d));
  const token = await new Promise((done, fail) => {
    const timer = setInterval(() => {
      const found = output.match(/token=(\w+)/);
      if (found) { clearInterval(timer); done(found[1]); }
    }, 100);
    server.on("exit", () => { clearInterval(timer); fail(new Error(`server stopped:\n${output}`)); });
  });
  let ended = "";
  server.removeAllListeners("exit");
  server.on("exit", (code, signal) => { ended = `the server ended by itself or was stopped by someone else (exit code ${code}, signal ${signal})\n${output.replace(/token=\w+/, "token=…").slice(-1500)}`; });
  const api = async (method, path, body) => {
    const response = await fetch(`http://127.0.0.1:${port}/api${path}`, {
      method,
      headers: { authorization: `Bearer ${token}`, ...(body && { "content-type": "application/json" }) },
      body: body && JSON.stringify(body),
    }).catch((e) => { throw new Error(`${method} ${path}: ${ended || e.cause?.message || e.message}`); });
    const text = await response.text();
    if (!response.ok) throw new Error(`${method} ${path}: ${response.status} ${text}`);
    return text ? JSON.parse(text) : null;
  };
  return {
    token,
    port,
    api,
    async stop() {
      // The product's own way to remove a project also removes its images.
      for (const project of await api("GET", "/projects").catch(() => [])) await api("DELETE", `/projects/${project.id}`).catch(() => {});
      server.removeAllListeners("exit");
      server.kill();
      await new Promise((r) => setTimeout(r, 500));
      rmSync(data, { recursive: true, force: true, maxRetries: 10, retryDelay: 200 });
    },
  };
}
