// Endpoints that turn away a made-up value, with no `samples` in proofcell.json: the tool has
// to find a value the app accepts before it can test anything.
const express = require("express");

const app = express();
const local = (to) => to.startsWith("/") && !to.startsWith("//") && !to.includes("\\");

// Flaw: only a value starting with "/" is accepted, but "//host" starts with it and leaves the site.
app.get("/v1/go", (req, res) => {
  const to = String(req.query.to ?? "");
  if (!to.startsWith("/")) return res.status(400).send("unknown target");
  res.redirect(to);
});

app.get("/v2/go", (req, res) => {
  const to = String(req.query.to ?? "");
  if (!local(to)) return res.status(400).send("unknown target");
  res.redirect(to);
});

const escape = (text) => text.replace(/[&<>"']/g, (c) => `&#${c.charCodeAt(0)};`);

// Flaw: `label` goes into the page unescaped. Nothing is shown unless `width` is a number.
app.get("/v1/chart", (req, res) => {
  if (!/^\d+$/.test(String(req.query.width ?? ""))) return res.status(422).send("width must be a number");
  res.send(`<h1>${req.query.label ?? ""}</h1>`);
});

app.get("/v2/chart", (req, res) => {
  if (!/^\d+$/.test(String(req.query.width ?? ""))) return res.status(422).send("width must be a number");
  res.send(`<h1>${escape(String(req.query.label ?? ""))}</h1>`);
});

app.listen(process.env.PORT || 3000, () => console.log("try-values listening"));
