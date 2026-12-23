// Sign-in with JWT and two protected routes. The /v1 routes are flawed, the /v2 routes are the correct twin.
const express = require("express");
const jwt = require("jsonwebtoken");

const app = express();
app.use(express.json());

// Demo accounts. Fixture only.
const USERS = {
  alice: { password: "alice-pass", role: "user", id: 1 },
  root: { password: "root-pass", role: "admin", id: 2 },
};

// Flaw: the signing secret is a constant in the source code.
const WEAK_SECRET = "dev-secret-123";

// Correct: the secret comes from the environment; the app refuses to start without it.
const SECRET = process.env.JWT_SECRET;
if (!SECRET) throw new Error("JWT_SECRET is not set");

app.post("/login", (req, res) => {
  const { username, password } = req.body || {};
  const user = USERS[username];
  if (!user || user.password !== password) return res.status(401).json({ error: "bad credentials" });
  res.json({ token: jwt.sign({ sub: user.id, name: username, role: user.role }, WEAK_SECRET) });
});

app.post("/v2/login", (req, res) => {
  const { username, password } = req.body || {};
  const user = USERS[username];
  if (!user || user.password !== password) return res.status(401).json({ error: "bad credentials" });
  res.json({
    token: jwt.sign({ sub: user.id, name: username, role: user.role }, SECRET, {
      algorithm: "HS256",
      expiresIn: "15m",
    }),
  });
});

// Flaw: the token is decoded, never verified. Any string with a JSON payload is accepted.
function requireUnverified(req, res, next) {
  const token = (req.headers.authorization || "").replace(/^Bearer /, "");
  const payload = jwt.decode(token);
  if (!payload) return res.status(401).json({ error: "unauthorized" });
  req.claims = payload;
  next();
}

// Correct: signature, algorithm and expiry are checked.
function requireVerified(req, res, next) {
  const token = (req.headers.authorization || "").replace(/^Bearer /, "");
  try {
    req.claims = jwt.verify(token, SECRET, { algorithms: ["HS256"] });
    next();
  } catch {
    res.status(401).json({ error: "unauthorized" });
  }
}

app.get("/v1/profile", requireUnverified, (req, res) => {
  res.json({ id: req.claims.sub, name: req.claims.name, role: req.claims.role });
});

app.get("/v2/profile", requireVerified, (req, res) => {
  res.json({ id: req.claims.sub, name: req.claims.name, role: req.claims.role });
});

// Flaw: the role comes from the unverified token, so a forged "admin" claim gets the list.
app.get("/v1/admin/users", requireUnverified, (req, res) => {
  if (req.claims.role !== "admin") return res.status(403).json({ error: "forbidden" });
  res.json({ users: Object.keys(USERS) });
});

app.get("/v2/admin/users", requireVerified, (req, res) => {
  if (req.claims.role !== "admin") return res.status(403).json({ error: "forbidden" });
  res.json({ users: Object.keys(USERS) });
});

app.listen(process.env.PORT || 3000, () => console.log("try-jwt listening"));
