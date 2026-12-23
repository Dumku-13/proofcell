// Slow to start: builds an index and waits 45 seconds before it listens. Otherwise an ordinary app.
const express = require("express");

const app = express();
const index = new Map();

app.get("/v1/item/:id", (req, res) => {
  const item = index.get(req.params.id);
  if (!item) return res.status(404).json({ error: "not found" });
  res.json(item);
});

async function warmUp() {
  for (let i = 0; i < 50000; i++) index.set(String(i), { id: String(i), name: `item ${i}` });
  await new Promise((r) => setTimeout(r, 45000));
}

warmUp().then(() => {
  app.listen(process.env.PORT || 3000, () => console.log(`try-slow-start listening with ${index.size} items`));
});
