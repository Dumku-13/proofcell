import express, { Router, type Express } from "express";
import users from "./routes/users.js";
import products from "./routes/products.js";
import admin from "./routes/admin.js";

export function createApp(): Express {
  const app = express();
  const api = Router();
  app.use(express.json());
  api.use("/users", users);
  api.use("/products", products);
  api.use("/admin", admin);
  app.use("/api", api);
  return app;
}
