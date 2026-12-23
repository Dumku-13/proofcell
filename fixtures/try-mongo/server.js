// MongoDB queries with the official driver. The /v1 route passes the request body to find(); the /v2 route checks types.
const express = require("express");
const { MongoClient } = require("mongodb");

const app = express();
app.use(express.json());

async function connect() {
  // The database may still be starting: retry for about 60 seconds.
  for (let attempt = 1; ; attempt++) {
    try {
      const client = new MongoClient(process.env.MONGO_URL, { serverSelectionTimeoutMS: 2000 });
      await client.connect();
      return client;
    } catch (err) {
      if (attempt >= 30) throw err;
      await new Promise((r) => setTimeout(r, 2000));
    }
  }
}

async function main() {
  const client = await connect();
  const items = client.db("shop").collection("items");
  if ((await items.countDocuments()) === 0) {
    await items.insertMany([
      { name: "lamp", owner: "alice", price: 30 },
      { name: "desk", owner: "alice", price: 120 },
      { name: "chair", owner: "bob", price: 80 },
    ]);
  }

  // Flaw: the request body becomes the query filter. {"owner": {"$ne": null}} matches every item.
  app.post("/v1/search", async (req, res) => {
    const found = await items.find(req.body || {}).toArray();
    res.json(found);
  });

  // Correct: the owner must be a string; only the fields a client needs are returned.
  app.post("/v2/search", async (req, res) => {
    const owner = req.body?.owner;
    if (typeof owner !== "string") return res.status(400).json({ error: "owner must be a string" });
    const found = await items.find({ owner }, { projection: { _id: 0, name: 1, price: 1 } }).toArray();
    res.json(found);
  });

  app.listen(process.env.PORT || 3000, () => console.log("try-mongo listening"));
}

main().catch((err) => {
  console.error("try-mongo cannot reach MongoDB:", err.message);
  process.exit(1);
});
