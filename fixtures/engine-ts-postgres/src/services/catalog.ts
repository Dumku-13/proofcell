import { pool } from "../db.js";

// A TypeScript feature that needs a real transpiler, not only type stripping.
export enum Sort {
  Name = "name",
  Price = "price",
}

export class Catalog {
  constructor(private readonly table: string = "products") {}

  async find(id: number) {
    const result = await pool.query(`SELECT id, name, price FROM ${this.table} WHERE id = $1`, [id]);
    return result.rows[0];
  }

  async list(sort: Sort) {
    const column = sort === Sort.Price ? "price" : "name";
    const result = await pool.query(`SELECT id, name, price FROM ${this.table} ORDER BY ${column}`);
    return result.rows;
  }
}
