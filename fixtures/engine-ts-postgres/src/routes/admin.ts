import { Router } from "express";
import { requireUser } from "../middleware/auth.js";

const router = Router();

router.get("/report", requireUser, (_req, res) => {
  res.json({ generatedBy: res.locals.user.name });
});

export default router;
