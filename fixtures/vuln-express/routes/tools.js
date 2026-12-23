const express = require("express");
const fs = require("node:fs");
const path = require("node:path");
const http = require("node:http");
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

// Server-side request forgery: fetches any URL the caller names.
router.get("/fetch", (req, res) => {
  const url = req.query.url || "http://127.0.0.1:3000/debug";
  http
    .get(url, (upstream) => {
      let body = "";
      upstream.on("data", (c) => (body += c));
      upstream.on("end", () => res.type("text/plain").send(`status ${upstream.statusCode}`));
    })
    .on("error", (err) => res.status(502).type("text/plain").send(err.code || err.message));
});

// Open redirect: sends the browser anywhere the caller names.
router.get("/go", (req, res) => {
  res.redirect(req.query.to || "/");
});

// Server-side template injection: the name becomes part of the template
// text itself, so a caller's own {{ }} block is evaluated too.
const { render } = require("../templates");
router.get("/render", (req, res) => {
  const name = req.query.name || "there";
  res.type("text/plain").send(render(`Hello ${name}!`, {}));
});

module.exports = router;
