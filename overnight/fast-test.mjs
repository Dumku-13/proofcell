// The fast Rust tests, sooner: compiles once (through heavy.mjs), then runs the test programs side by side, then the doc tests.
//   node "C:/Projects/cybersec project/overnight/fast-test.mjs"                       the whole workspace of the current folder
//   node "C:/Projects/cybersec project/overnight/fast-test.mjs" -p pc-analyzer        one crate, or several
//   ... -- name_of_a_test                                                             what follows -- goes to the test programs
// Same tests as `cargo test`; ignored (Docker) ones are counted, not run. Exit code 1 if anything failed or did not compile.
import { spawn } from "node:child_process";
import { homedir } from "node:os";
import { dirname, join, resolve } from "node:path";

const at = process.argv.indexOf("--"), cargoArgs = process.argv.slice(2, at < 0 ? undefined : at), testArgs = at < 0 ? [] : process.argv.slice(at + 1);
const scope = cargoArgs.length ? cargoArgs : ["--workspace"];
const root = process.cwd(), heavy = join(import.meta.dirname, "heavy.mjs"), started = Date.now(), SIDE_BY_SIDE = 4;
const PATH = [join(homedir(), ".cargo", "bin"), process.env.PATH ?? process.env.Path].join(";");
const env = { ...process.env, PATH, TS_RS_EXPORT_DIR: resolve(root, "ui/src/api/generated"), TS_RS_LARGE_INT: "number" };
const run = (command, args, options = {}) => new Promise((done) => {
  const child = spawn(command, args, { env, cwd: root, ...options });
  let out = "", err = "";
  child.stdout.on("data", (d) => (out += d)); child.stderr.on("data", (d) => (err += d));
  child.on("error", (e) => done({ code: 127, out, err: err + e.message }));
  child.on("close", (code) => done({ code, out, err }));
});
const seconds = () => `${((Date.now() - started) / 1000).toFixed(0)} s`;

const build = await run(process.execPath, [heavy, "cargo", "test", "--no-run", "-j3", "--message-format=json-render-diagnostics", ...scope]);
if (build.code !== 0) { console.error(build.err.split("\n").filter((l) => !/^\s+(Compiling|Fresh|Checking)/.test(l)).join("\n")); process.exit(1); }
const programs = build.out.split("\n").filter((l) => l.startsWith("{")).map((l) => JSON.parse(l)).filter((m) => m.reason === "compiler-artifact" && m.profile?.test && m.executable);
console.log(`compiled ${programs.length} test programs, ${seconds()}`);
if (!programs.length) { console.error("no test programs: nothing was tested"); process.exit(1); }

let passed = 0, failed = 0, ignored = 0, broken = 0;
const queue = [...programs];
await Promise.all(Array.from({ length: SIDE_BY_SIDE }, async () => {
  for (let p; (p = queue.shift()); ) {
    const result = await run(p.executable, testArgs, { cwd: dirname(p.manifest_path) });
    const count = result.out.match(/test result: \w+\. (\d+) passed; (\d+) failed; (\d+) ignored/);
    if (count) { passed += +count[1]; failed += +count[2]; ignored += +count[3]; }
    if (result.code !== 0 || !count) { broken++; console.log(`FAILED ${p.target.name} (${p.target.kind})\n${result.out.slice(result.out.indexOf("failures:"))}${result.err}`); }
  }
}));
// Doc tests cannot be compiled ahead. A crate without a library has none.
const docs = testArgs.length ? null : await run(process.execPath, [heavy, "cargo", "test", "--doc", "-j3", ...scope]);
if (docs && docs.code !== 0 && !/no library targets found/.test(docs.err)) { broken++; console.log(`FAILED doc tests\n${docs.out}${docs.err}`); }
console.log(`${passed} passed, ${failed} failed, ${ignored} ignored, ${programs.length} programs${docs ? " and the doc tests" : ""}, ${seconds()}`);
process.exit(broken || failed ? 1 : 0);
