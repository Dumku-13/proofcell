CREATE TABLE projects (
    id             TEXT PRIMARY KEY,
    name           TEXT NOT NULL,
    source_path    TEXT NOT NULL,
    workspace_path TEXT NOT NULL,
    created_at     TEXT NOT NULL,
    endpoint_count INTEGER NOT NULL,
    -- JSON array of strings.
    notes          TEXT NOT NULL
) STRICT;

-- `data` columns hold the pc-core type as JSON; the other columns exist to filter and sort.
CREATE TABLE sessions (
    id          TEXT PRIMARY KEY,
    project_id  TEXT NOT NULL REFERENCES projects (id) ON DELETE CASCADE,
    endpoint_id TEXT NOT NULL,
    status      TEXT NOT NULL,
    created_at  TEXT NOT NULL,
    data        TEXT NOT NULL
) STRICT;
CREATE INDEX sessions_by_project ON sessions (project_id, created_at);

CREATE TABLE events (
    session_id TEXT NOT NULL REFERENCES sessions (id) ON DELETE CASCADE,
    seq        INTEGER NOT NULL,
    kind       TEXT NOT NULL,
    data       TEXT NOT NULL,
    PRIMARY KEY (session_id, seq)
) STRICT, WITHOUT ROWID;

CREATE TABLE findings (
    id         TEXT PRIMARY KEY,
    project_id TEXT NOT NULL REFERENCES projects (id) ON DELETE CASCADE,
    -- NULL for a project-wide static scan.
    session_id TEXT REFERENCES sessions (id) ON DELETE CASCADE,
    severity   INTEGER NOT NULL,
    data       TEXT NOT NULL
) STRICT;
CREATE INDEX findings_by_project ON findings (project_id, severity);
CREATE INDEX findings_by_session ON findings (session_id);

CREATE TABLE settings (
    key   TEXT PRIMARY KEY,
    value TEXT NOT NULL
) STRICT;
