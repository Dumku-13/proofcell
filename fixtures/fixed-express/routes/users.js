const express = require("express");
const db = require("../db");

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

module.exports = router;
