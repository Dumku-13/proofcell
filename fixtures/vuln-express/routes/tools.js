const express = require("express");
const fs = require("node:fs");
const path = require("node:path");
const { exec } = require("node:child_process");

const router = express.Router();
const PUBLIC = path.join(__dirname, "..", "public");

// Path traversal.
router.get("/files", (req, res) => {
  fs.readFile(path.join(PUBLIC, String(req.query.name || "hello.txt")), "utf8", (err, data) => {
    if (err) return res.status(404).send(err.message);
    res.type("text/plain").send(data);
  });
});

// Command injection.
router.post("/ping", (req, res) => {
  const host = (req.body && req.body.host) || "127.0.0.1";
  exec("echo pinging " + host, (err, stdout) => {
    res.type("text/plain").send(err ? err.message : stdout);
  });
});

module.exports = router;
