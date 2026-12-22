// Fixed twin of vuln-express: detectors must stay quiet here.
const express = require("express");
const { requireAuth } = require("./auth");
const users = require("./routes/users");
const tools = require("./routes/tools");

const app = express();
app.use(express.json());

app.use("/users", users);
app.use("/tools", tools);

// Owner or admin only.
app.get("/orders/:id", requireAuth, (req, res) => {
  const db = require("./db");
  const order = db.prepare("SELECT * FROM orders WHERE id = ?").get(Number(req.params.id));
  if (!order || (order.user_id !== req.user.id && req.user.role !== "admin")) {
    return res.status(404).json({ error: "not found" });
  }
  res.json(order);
});

app.get("/admin/stats", requireAuth, (req, res) => {
  if (req.user.role !== "admin") return res.status(403).json({ error: "forbidden" });
  res.json({ users: 3, orders: 2, revenue: 248 });
});

app.get("/debug", (req, res) => {
  res.json({ status: "ok" });
});

app.listen(process.env.PORT || 3000, () => console.log("fixed-express listening"));
