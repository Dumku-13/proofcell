// EJS templates. /v1 renders the name unescaped (<%-); /v2 escapes it (<%=).
const express = require("express");
const path = require("path");

const app = express();
app.set("view engine", "ejs");
app.set("views", path.join(__dirname, "views"));

app.get("/v1/greet", (req, res) => res.render("v1", { name: String(req.query.name ?? "guest") }));
app.get("/v2/greet", (req, res) => res.render("v2", { name: String(req.query.name ?? "guest") }));

app.listen(process.env.PORT || 3000, () => console.log("try-ejs listening"));
