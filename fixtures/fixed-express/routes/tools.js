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

module.exports = router;
