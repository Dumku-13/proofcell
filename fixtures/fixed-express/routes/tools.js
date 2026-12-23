const express = require("express");
const fs = require("node:fs");
const path = require("node:path");
const { execFile } = require("node:child_process");

const router = express.Router();
const PUBLIC = path.join(__dirname, "..", "public");

// Basename only, and a safe-filename check before it ever reaches fs: a
// null byte (or other control character) makes fs.readFile throw
// synchronously, before path.basename's own reduction would help, and an
// uncaught throw there would answer with Express's default stack trace.
router.get("/files", (req, res) => {
  const name = String(req.query.name || "hello.txt");
  // eslint-disable-next-line no-control-regex
  if (!/^[^\x00-\x1f]+$/.test(name)) {
    return res.status(400).type("text/plain").send("invalid name");
  }
  fs.readFile(path.join(PUBLIC, path.basename(name)), "utf8", (err, data) => {
    if (err) return res.status(404).type("text/plain").send("not found");
    res.type("text/plain").send(data);
  });
});

// Validated input, no shell.
router.post("/ping", (req, res) => {
  const host = (req.body && req.body.host) || "127.0.0.1";
  if (typeof host !== "string" || !/^[a-zA-Z0-9.-]{1,100}$/.test(host)) {
    return res.status(400).json({ error: "invalid host" });
  }
  execFile("echo", ["pinging", host], (err, stdout) => {
    res.type("text/plain").send(err ? "failed" : stdout);
  });
});

// Only ever talks to the app itself: an allow-list of hosts, checked
// against the parsed URL's own hostname field, not a substring search.
const http = require("node:http");
const ALLOWED_FETCH_HOSTS = new Set(["127.0.0.1", "localhost"]);
router.get("/fetch", (req, res) => {
  let target;
  try {
    target = new URL(req.query.url || "http://127.0.0.1:3000/debug");
  } catch {
    return res.status(400).type("text/plain").send("invalid url");
  }
  if (target.protocol !== "http:" || !ALLOWED_FETCH_HOSTS.has(target.hostname)) {
    return res.status(400).type("text/plain").send("host not allowed");
  }
  http
    .get(target, (upstream) => {
      let body = "";
      upstream.on("data", (c) => (body += c));
      upstream.on("end", () => res.type("text/plain").send(`status ${upstream.statusCode}`));
    })
    .on("error", (err) => res.status(502).type("text/plain").send(err.code || "fetch failed"));
});

// Only ever redirects to a local, single-slash path.
router.get("/go", (req, res) => {
  const to = String(req.query.to || "/");
  // Browsers read "/\\host" as "//host", which is another site.
  if (!to.startsWith("/") || to.startsWith("//") || to.includes("\\")) {
    return res.status(400).type("text/plain").send("invalid redirect target");
  }
  res.redirect(to);
});

// The template is a fixed literal; name is only ever the renderer's *data*,
// never part of the template text, so a caller's own {{ }} is never
// re-parsed -- it just renders as the literal characters it is.
const { render } = require("../templates");
router.get("/render", (req, res) => {
  const name = String(req.query.name || "there").slice(0, 50);
  res.type("text/plain").send(render("Hello {{name}}!", { name }));
});

module.exports = router;
