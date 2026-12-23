// ES module app. /v1 builds a shell command from the query; /v2 passes arguments without a shell after a check.
import express from "express";
import { exec, execFile } from "node:child_process";

const app = express();

// Flaw: the host goes into a shell command line. "x; cat /etc/hostname" runs a second command.
app.get("/v1/lookup", (req, res) => {
  exec(`echo lookup ${req.query.host}`, (err, stdout, stderr) => {
    res.type("text/plain").send(stdout || stderr || String(err));
  });
});

// Correct: the host must look like a host name, and it is passed as an argument, never through a shell.
const HOST = /^[a-z0-9][a-z0-9.-]{0,252}$/i;
app.get("/v2/lookup", (req, res) => {
  const host = String(req.query.host ?? "");
  if (!HOST.test(host)) return res.status(400).type("text/plain").send("bad host");
  execFile("echo", ["lookup", host], (err, stdout) => {
    if (err) return res.status(500).type("text/plain").send("lookup failed");
    res.type("text/plain").send(stdout);
  });
});

app.listen(process.env.PORT || 3000, () => console.log(`try-esm listening (${import.meta.url.split("/").pop()})`));
