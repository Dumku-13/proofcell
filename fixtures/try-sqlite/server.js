// SQLite queries with sql.js (pure JavaScript and WebAssembly, no install scripts).
// The /v1 routes build SQL from input; the /v2 routes use bound parameters.
const express = require("express");
const initSqlJs = require("sql.js");

const app = express();
app.use(express.json());

async function main() {
  const SQL = await initSqlJs();
  const db = new SQL.Database();
  db.run("CREATE TABLE products (id INTEGER PRIMARY KEY, name TEXT, price REAL);");
  db.run("CREATE TABLE users (id INTEGER PRIMARY KEY, name TEXT, password TEXT);");
  db.run("INSERT INTO products (name, price) VALUES ('apple', 0.5), ('bread', 2.25), ('milk', 1.1);");
  db.run("INSERT INTO users (name, password) VALUES ('alice', 'alice-pass'), ('root', 'root-pass');");

  function rows(sql, params = []) {
    const stmt = db.prepare(sql);
    try {
      stmt.bind(params);
      const out = [];
      while (stmt.step()) out.push(stmt.getAsObject());
      return out;
    } finally {
      stmt.free();
    }
  }

  // Flaw: the search term is pasted into the SQL. Errors go back to the caller.
  app.get("/v1/products/search", (req, res) => {
    try {
      const q = String(req.query.q ?? "");
      const found = rows(`SELECT id, name, price FROM products WHERE name LIKE '%${q}%'`);
      res.json(found);
    } catch (err) {
      res.status(500).json({ error: err.message });
    }
  });

  // Flaw: the sign-in is built from the request; a quote in the name changes the query.
  app.post("/v1/login", (req, res) => {
    try {
      const { name = "", password = "" } = req.body || {};
      const found = rows(`SELECT id, name FROM users WHERE name = '${name}' AND password = '${password}'`);
      if (!found.length) return res.status(401).json({ error: "bad credentials" });
      res.json(found[0]);
    } catch (err) {
      res.status(500).json({ error: err.message });
    }
  });

  // Correct: the search term is a bound parameter; the error is not sent back.
  app.get("/v2/products/search", (req, res) => {
    try {
      const q = String(req.query.q ?? "");
      res.json(rows("SELECT id, name, price FROM products WHERE name LIKE ?", [`%${q}%`]));
    } catch {
      res.status(500).json({ error: "search failed" });
    }
  });

  app.post("/v2/login", (req, res) => {
    try {
      const { name = "", password = "" } = req.body || {};
      const found = rows("SELECT id, name FROM users WHERE name = ? AND password = ?", [String(name), String(password)]);
      if (!found.length) return res.status(401).json({ error: "bad credentials" });
      res.json(found[0]);
    } catch {
      res.status(500).json({ error: "login failed" });
    }
  });

  app.listen(process.env.PORT || 3000, () => console.log("try-sqlite listening"));
}

main();
