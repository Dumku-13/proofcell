// Nested routers with middleware. /api/v1 has a guard placed after one route (flawed); /api/v2 guards the whole router first.
const express = require("express");

const KEYS = { "key-alice": { name: "alice", role: "user" }, "key-root": { name: "root", role: "admin" } };
const REPORTS = [{ id: 1, title: "Q1 totals" }, { id: 2, title: "Payroll" }];
const USERS = [{ id: 1, name: "alice" }, { id: 2, name: "root" }];

function requireKey(req, res, next) {
  const who = KEYS[req.headers["x-api-key"]];
  if (!who) return res.status(401).json({ error: "unauthorized" });
  req.who = who;
  next();
}

function requireAdmin(req, res, next) {
  if (req.who?.role !== "admin") return res.status(403).json({ error: "forbidden" });
  next();
}

const app = express();

// Flawed: the reports route is registered before the guard, so the guard never sees it.
const v1Admin = express.Router();
v1Admin.get("/reports", (req, res) => res.json(REPORTS));
v1Admin.use(requireKey, requireAdmin);
v1Admin.get("/users", (req, res) => res.json(USERS));

const v1 = express.Router();
v1.use("/admin", v1Admin);
app.use("/api/v1", v1);

// Correct: the guard runs for every route of the router.
const v2Admin = express.Router();
v2Admin.use(requireKey, requireAdmin);
v2Admin.get("/reports", (req, res) => res.json(REPORTS));
v2Admin.get("/users", (req, res) => res.json(USERS));

const v2 = express.Router();
v2.use("/admin", v2Admin);
app.use("/api/v2", v2);

app.listen(process.env.PORT || 3000, () => console.log("try-routers listening"));
