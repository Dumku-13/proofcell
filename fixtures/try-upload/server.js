// File upload and download. The /v1 routes are flawed, the /v2 routes are the correct twin.
// /v2/upload answers every upload error with a 400 and a short code; it never sends a stack trace.
// /v1 keeps the app-wide error handler below (413 for multer limits, Express's default page otherwise).
const express = require("express");
const multer = require("multer");
const path = require("path");
const fs = require("fs");
const crypto = require("crypto");

const UPLOADS = path.join(__dirname, "uploads");
fs.mkdirSync(UPLOADS, { recursive: true });
// A file the sample download asks for.
if (!fs.existsSync(path.join(UPLOADS, "hello.txt"))) fs.writeFileSync(path.join(UPLOADS, "hello.txt"), "hello\n");

const app = express();

// Flaw: the stored name is the client's own file name, with no size limit.
const v1Upload = multer({
  storage: multer.diskStorage({
    destination: UPLOADS,
    filename: (req, file, cb) => cb(null, file.originalname),
  }),
});

// Correct: a random name, a size limit, and an extension allow-list.
const ALLOWED = new Set([".png", ".jpg", ".txt"]);
const v2Upload = multer({
  storage: multer.diskStorage({
    destination: UPLOADS,
    filename: (req, file, cb) => cb(null, crypto.randomUUID() + path.extname(file.originalname).toLowerCase()),
  }),
  limits: { fileSize: 1024 * 1024 },
  fileFilter: (req, file, cb) => cb(null, ALLOWED.has(path.extname(file.originalname).toLowerCase())),
});

app.post("/v1/upload", v1Upload.single("file"), (req, res) => {
  if (!req.file) return res.status(400).json({ error: "no file" });
  res.status(201).json({ name: req.file.filename, size: req.file.size });
});

// Correct: any upload error (malformed body, too large, wrong type) is answered here with a short 400, never with a stack trace.
function v2Parse(req, res, next) {
  v2Upload.single("file")(req, res, (err) => {
    if (err) {
      const code = err instanceof multer.MulterError ? err.code : "BAD_UPLOAD";
      return res.status(400).json({ error: "upload refused", code });
    }
    next();
  });
}

app.post("/v2/upload", v2Parse, (req, res) => {
  if (!req.file) return res.status(400).json({ error: "upload refused", code: "NO_FILE" });
  res.status(201).json({ id: req.file.filename, size: req.file.size });
});

// Flaw: the name is joined to the folder and sent; "../" in the name leaves the folder.
app.get("/v1/files/:name", (req, res) => {
  res.sendFile(path.join(UPLOADS, req.params.name));
});

// Correct: only a stored id is accepted; the file is sent from a fixed root as an attachment.
const ID = /^[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}\.(png|jpg|txt)$/;
app.get("/v2/files/:id", (req, res) => {
  if (!ID.test(req.params.id)) return res.status(404).json({ error: "not found" });
  res.download(req.params.id, { root: UPLOADS }, (err) => {
    if (err && !res.headersSent) res.status(404).json({ error: "not found" });
  });
});

app.use((err, req, res, next) => {
  if (err instanceof multer.MulterError) return res.status(413).json({ error: err.code });
  next(err);
});

app.listen(process.env.PORT || 3000, () => console.log("try-upload listening"));
