// Outgoing requests. /v1 fetches any URL the caller gives; /v2 fetches only https URLs on an allow-listed host.
const express = require("express");

const ALLOWED_HOSTS = new Set(["api.example.com"]);
const app = express();

app.get("/v1/fetch", async (req, res) => {
  try {
    const r = await fetch(String(req.query.url ?? ""));
    res.status(200).type("text/plain").send(await r.text());
  } catch (err) {
    res.status(502).json({ error: "fetch failed", detail: String(err.message) });
  }
});

app.get("/v2/fetch", async (req, res) => {
  let url;
  try {
    url = new URL(String(req.query.url ?? ""));
  } catch {
    return res.status(400).json({ error: "bad url" });
  }
  if (url.protocol !== "https:" || !ALLOWED_HOSTS.has(url.hostname)) {
    return res.status(400).json({ error: "host not allowed" });
  }
  try {
    const r = await fetch(url, { redirect: "manual" });
    res.status(200).type("text/plain").send(await r.text());
  } catch {
    res.status(502).json({ error: "fetch failed" });
  }
});

app.listen(process.env.PORT || 3000, () => console.log("try-ssrf listening"));
