// Loaded before the app. Plants the file canary and makes the app listen where the
// gateway expects it, without changing the app's code.
"use strict";
const fs = require("node:fs");
const http = require("node:http");
const net = require("node:net");
const path = require("node:path");
const { pathToFileURL } = require("node:url");

const port = Number(process.env.PC_PORT);
const entry = path.resolve("/app", process.env.PC_ENTRY);
const canaryFile = process.env.PC_CANARY_FILE;
const canary = process.env.PC_CANARY_VALUE;
for (const name of ["PC_PORT", "PC_ENTRY", "PC_CANARY_FILE", "PC_CANARY_VALUE"]) {
  delete process.env[name];
}
try {
  fs.writeFileSync(canaryFile, canary + "\n", { flag: "wx", mode: 0o600 });
} catch (error) {
  console.error("proofcell: could not plant the file canary: " + error.message);
}

let listening = false;
const listen = net.Server.prototype.listen;
net.Server.prototype.listen = function (...args) {
  // Only the first web server is moved; anything else the app opens stays as written.
  if (listening || !(this instanceof http.Server)) return listen.apply(this, args);
  const first = args[0];
  const isPipe = typeof first === "string" && Number.isNaN(Number(first));
  const isPath = first && typeof first === "object" && first.path;
  if (isPipe || isPath) return listen.apply(this, args);
  listening = true;
  clearTimeout(fallback);
  const callback = typeof args.at(-1) === "function" ? args.at(-1) : undefined;
  return listen.call(this, port, "0.0.0.0", callback);
};

// Apps that only export themselves (`module.exports = app`) are started here.
const fallback = setTimeout(async () => {
  try {
    const loaded = await import(pathToFileURL(entry).href);
    const candidates = [
      loaded.default,
      loaded.app,
      loaded.default && loaded.default.app,
      loaded.default && loaded.default.default,
    ];
    const app = candidates.find(
      (c) => typeof c === "function" && typeof c.listen === "function" && typeof c.use === "function",
    );
    if (app && !listening) app.listen(port);
    else if (!listening) console.error("proofcell: the app never listened and exports no Express app");
  } catch (error) {
    console.error(error);
    process.exit(1);
  }
}, 4000);
