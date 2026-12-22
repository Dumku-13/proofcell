const express = require("express");
const fs = require("node:fs");
const path = require("node:path");
const { execFile } = require("node:child_process");

const router = express.Router();
const PUBLIC = path.join(__dirname, "..", "public");

// Basename only.
router.get("/files", (req, res) => {
  fs.readFile(path.join(PUBLIC, path.basename(String(req.query.name || "hello.txt"))), "utf8", (err, data) => {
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
