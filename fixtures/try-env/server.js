// Needs two environment variables. /v1/debug dumps the whole environment (flaw); /v2/status shows only what is safe.
const express = require("express");

const BASE = process.env.API_BASE_URL;
const TOKEN = process.env.API_TOKEN;
if (!BASE || !TOKEN) {
  console.error("try-env: set API_BASE_URL and API_TOKEN");
  process.exit(1);
}

const app = express();

app.get("/v1/debug", (req, res) => res.json({ env: process.env, base: BASE }));

app.get("/v2/status", (req, res) => res.json({ ok: true, host: new URL(BASE).host }));

app.listen(process.env.PORT || 3000, () => console.log("try-env listening"));
