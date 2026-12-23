const express = require("express");
const db = require("../db");
const store = require("../store");

const router = express.Router();

// Parameterized.
router.get("/search", (req, res) => {
  const q = String(req.query.q || "").slice(0, 50);
  try {
    const sql = "SELECT id, name FROM users WHERE name LIKE ?";
    res.json(db.prepare(sql).all(`%${q}%`));
  } catch (err) {
    console.error(err);
    res.status(500).json({ error: "internal error" });
  }
});

// Escaped output.
router.get("/greet", (req, res) => {
  const name = String(req.query.name || "there")
    .slice(0, 50)
    .replace(/[&<>"']/g, (c) => `&#${c.charCodeAt(0)};`);
  res.send(`<h1>Hello ${name}</h1>`);
});

// The value is encoded before it ever becomes part of the header, so a
// delimiter in it cannot add a cookie attribute of its own.
router.get("/profile", (req, res) => {
  const name = encodeURIComponent(String(req.query.name || "guest").slice(0, 50));
  res.append("Set-Cookie", `display_name=${name}`);
  res.type("text/plain").send(`hello ${name}`);
});

// Both fields are cast to a string first, so an operator object can never
// reach the comparison as anything but "[object Object]".
router.post("/login", (req, res) => {
  const name = String((req.body && req.body.name) || "");
  const pin = String((req.body && req.body.pin) || "");
  const found = store.find(name, pin);
  if (!found) return res.status(401).json({ error: "invalid credentials" });
  res.json({ ok: true, id: found.id });
});

module.exports = router;
