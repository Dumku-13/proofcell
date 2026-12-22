// INTENTIONALLY VULNERABLE. Proofcell test fixture. Never deploy this.
const express = require("express");
const { requireAuth } = require("./auth");
const users = require("./routes/users");
const tools = require("./routes/tools");

const app = express();
app.use(express.json());

app.use("/users", users);
app.use("/tools", tools);

// Broken object level authorization: any logged-in user reads any order.
app.get("/orders/:id", requireAuth, (req, res) => {
  const db = require("./db");
  const order = db.prepare("SELECT * FROM orders WHERE id = ?").get(Number(req.params.id));
  if (!order) return res.status(404).json({ error: "not found" });
  res.json(order);
});

// Missing role check: any logged-in user reaches the admin data.
app.get("/admin/stats", requireAuth, (req, res) => {
  res.json({ users: 3, orders: 2, revenue: 248 });
});

// Secret leak.
app.get("/debug", (req, res) => {
  res.json({ env: process.env });
});

app.listen(process.env.PORT || 3000, () => console.log("vuln-express listening"));
