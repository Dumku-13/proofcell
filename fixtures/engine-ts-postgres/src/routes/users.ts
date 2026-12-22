import { Router } from "express";
import { pool } from "../db.js";
import { requireUser } from "../middleware/auth.js";

const router = Router();

router.get("/:id", requireUser, async (req, res) => {
  const found = await pool.query("SELECT id, name FROM users WHERE id = $1", [Number(req.params.id)]);
  res.json(found.rows[0] ?? null);
});

router.post("/search", requireUser, async (req, res) => {
  const { name = "" } = req.body ?? {};
  const found = await pool.query("SELECT id, name FROM users WHERE name ILIKE $1", [`%${name}%`]);
  res.json(found.rows);
});

export default router;
