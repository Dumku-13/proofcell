import type { NextFunction, Request, Response } from "express";
import { pool } from "../db.js";

export async function requireUser(req: Request, res: Response, next: NextFunction) {
  const token = req.header("x-api-token") ?? "";
  const found = await pool.query("SELECT id, name FROM users WHERE token = $1", [token]);
  if (found.rowCount === 0) return res.status(401).json({ error: "unauthorized" });
  res.locals.user = found.rows[0];
  next();
}
