-- What the project is written with. Everything imported before this is Express.
ALTER TABLE projects ADD COLUMN stack TEXT NOT NULL DEFAULT 'express';
