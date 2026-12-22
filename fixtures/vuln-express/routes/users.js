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

module.exports = router;
