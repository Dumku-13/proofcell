import { Router } from "express";
import { Catalog, Sort } from "../services/catalog.js";

const router = Router();
const catalog = new Catalog();

router.get("/", async (req, res) => {
  const sort = req.query.sort === "price" ? Sort.Price : Sort.Name;
  res.json(await catalog.list(sort));
});

router.get("/:id", async (req, res) => {
  const product = await catalog.find(Number(req.params.id));
  if (!product) return res.status(404).json({ error: "not found" });
  res.json(product);
});

export default router;
