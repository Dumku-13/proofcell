const express = require("express");
const db = require("../db");

const router = express.Router();

// SQL injection: the query string is concatenated into the statement.
router.get("/search", (req, res) => {
  const q = req.query.q || "";
  try {
    const sql = "SELECT id, name FROM users WHERE name LIKE '%" + q + "%'";
    res.json(db.prepare(sql).all());
  } catch (err) {
    res.status(500).json({ error: err.message, stack: err.stack });
  }
});

// Reflected XSS.
router.get("/greet", (req, res) => {
  res.send(`<h1>Hello ${req.query.name || "there"}</h1>`);
});

// Header injection: a raw append, not res.cookie (which would encode the
// value), so the value becomes the whole cookie line and a semicolon in it
// adds attacker-chosen cookie attributes of its own.
router.get("/profile", (req, res) => {
  const name = req.query.name || "guest";
  res.append("Set-Cookie", `display_name=${name}`);
  res.type("text/plain").send(`hello ${name}`);
});

module.exports = router;
