// TypeScript on tsx. Notes belong to one user each. /v1 returns any note; /v2 checks the owner.
import express, { type NextFunction, type Request, type Response } from "express";

interface Note {
  id: number;
  owner: string;
  text: string;
}

const NOTES: Note[] = [
  { id: 1, owner: "alice", text: "alice's grocery list" },
  { id: 2, owner: "bob", text: "bob's bank PIN reminder" },
];

// Fixture identity: the caller names themselves in x-user. Real apps must not do this.
function whoAmI(req: Request, res: Response, next: NextFunction): void {
  const user = req.header("x-user");
  if (!user) {
    res.status(401).json({ error: "unauthorized" });
    return;
  }
  res.locals.user = user;
  next();
}

const app = express();

// Flaw: the note is returned whatever its owner.
app.get("/v1/notes/:id", whoAmI, (req: Request, res: Response) => {
  const note = NOTES.find((n) => n.id === Number(req.params.id));
  if (!note) {
    res.status(404).json({ error: "not found" });
    return;
  }
  res.json(note);
});

// Correct: a note that belongs to someone else looks the same as a missing one.
app.get("/v2/notes/:id", whoAmI, (req: Request, res: Response) => {
  const note = NOTES.find((n) => n.id === Number(req.params.id) && n.owner === res.locals.user);
  if (!note) {
    res.status(404).json({ error: "not found" });
    return;
  }
  res.json(note);
});

app.listen(Number(process.env.PORT) || 3000, () => console.log("try-ts listening"));
