// Redirects. /v1 sends the browser wherever "to" says; /v2 allows only a path on this site.
const express = require("express");

const app = express();

app.get("/v1/go", (req, res) => res.redirect(String(req.query.to ?? "/")));

app.get("/v2/go", (req, res) => {
  const to = String(req.query.to ?? "/");
  const local = to.startsWith("/") && !to.startsWith("//") && !to.includes("\\");
  res.redirect(local ? to : "/");
});

// Flaw: refuses anything not starting with "/" or starting with "//", but forgets backslashes.
// Browsers treat "/\host" as "//host", so this still leaves the site.
app.get("/v1/local", (req, res) => {
  const to = String(req.query.to ?? "/");
  if (!to.startsWith("/") || to.startsWith("//")) return res.redirect("/");
  res.redirect(to);
});

app.get("/", (req, res) => res.send("home"));

app.listen(process.env.PORT || 3000, () => console.log("try-redirect listening"));
