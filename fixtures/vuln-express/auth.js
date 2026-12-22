const db = require("./db");

function currentUser(req) {
  const token = (req.headers.authorization || "").replace(/^Bearer /, "");
  return db.prepare("SELECT id, name, role FROM users WHERE token = ?").get(token);
}

function requireAuth(req, res, next) {
  req.user = currentUser(req);
  if (!req.user) return res.status(401).json({ error: "unauthorized" });
  next();
}

module.exports = { requireAuth, currentUser };
