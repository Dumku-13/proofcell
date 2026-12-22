//! SQLite storage. Rows keep the `pc-core` type as JSON next to the few columns
//! needed to filter and sort.

use anyhow::{Context, Result};
use pc_core::{
    EventKind, Finding, FindingSource, Project, Session, SessionEvent, SessionStatus,
    SeverityCounts,
};
use serde::{Serialize, de::DeserializeOwned};
use sqlx::sqlite::{SqliteConnectOptions, SqliteJournalMode, SqlitePoolOptions, SqliteSynchronous};
use sqlx::{Row, SqlitePool, sqlite::SqliteRow};
use std::path::Path;
use uuid::Uuid;

#[derive(Clone)]
pub struct Store {
    pool: SqlitePool,
}

fn to_json<T: Serialize>(value: &T) -> Result<String> {
    Ok(serde_json::to_string(value)?)
}

fn from_json<T: DeserializeOwned>(row: &SqliteRow) -> Result<T> {
    let text: String = row.try_get("data")?;
    serde_json::from_str(&text).context("stored row no longer matches its type")
}

/// The snake_case name serde gives a unit enum variant.
fn name<T: Serialize>(value: &T) -> Result<String> {
    Ok(serde_json::to_value(value)?
        .as_str()
        .context("not a unit variant")?
        .to_owned())
}

fn project(row: &SqliteRow) -> Result<Project> {
    Ok(Project {
        id: row.try_get::<String, _>("id")?.parse()?,
        name: row.try_get("name")?,
        source_path: row.try_get("source_path")?,
        workspace_path: row.try_get("workspace_path")?,
        created_at: row.try_get::<String, _>("created_at")?.parse()?,
        endpoint_count: row.try_get("endpoint_count")?,
        notes: serde_json::from_str(&row.try_get::<String, _>("notes")?)?,
    })
}

impl Store {
    pub async fn open(path: &Path) -> Result<Self> {
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir)?;
        }
        let options = SqliteConnectOptions::new()
            .filename(path)
            .create_if_missing(true)
            .foreign_keys(true)
            .journal_mode(SqliteJournalMode::Wal)
            .synchronous(SqliteSynchronous::Normal);
        let pool = SqlitePoolOptions::new()
            .max_connections(4)
            .connect_with(options)
            .await
            .with_context(|| format!("open database {}", path.display()))?;
        sqlx::migrate!().run(&pool).await?;
        Ok(Self { pool })
    }

    // Projects

    /// Inserts, or updates the parts a re-import can change.
    pub async fn save_project(&self, p: &Project) -> Result<()> {
        sqlx::query(
            "INSERT INTO projects VALUES (?, ?, ?, ?, ?, ?, ?)
             ON CONFLICT (id) DO UPDATE SET workspace_path = excluded.workspace_path,
                 endpoint_count = excluded.endpoint_count, notes = excluded.notes",
        )
        .bind(p.id.to_string())
        .bind(&p.name)
        .bind(&p.source_path)
        .bind(&p.workspace_path)
        .bind(p.created_at.to_rfc3339())
        .bind(p.endpoint_count)
        .bind(to_json(&p.notes)?)
        .execute(&self.pool)
        .await?;
        Ok(())
    }

    pub async fn projects(&self) -> Result<Vec<Project>> {
        sqlx::query("SELECT * FROM projects ORDER BY created_at DESC")
            .fetch_all(&self.pool)
            .await?
            .iter()
            .map(project)
            .collect()
    }

    pub async fn project(&self, id: Uuid) -> Result<Option<Project>> {
        sqlx::query("SELECT * FROM projects WHERE id = ?")
            .bind(id.to_string())
            .fetch_optional(&self.pool)
            .await?
            .as_ref()
            .map(project)
            .transpose()
    }

    /// Also removes its sessions, events and findings.
    pub async fn delete_project(&self, id: Uuid) -> Result<bool> {
        let done = sqlx::query("DELETE FROM projects WHERE id = ?")
            .bind(id.to_string())
            .execute(&self.pool)
            .await?;
        Ok(done.rows_affected() > 0)
    }

    // Sessions

    /// Inserts or updates.
    pub async fn save_session(&self, s: &Session) -> Result<()> {
        sqlx::query(
            "INSERT INTO sessions VALUES (?, ?, ?, ?, ?, ?)
             ON CONFLICT (id) DO UPDATE SET status = excluded.status, data = excluded.data",
        )
        .bind(s.id.to_string())
        .bind(s.project_id.to_string())
        .bind(&s.endpoint_id)
        .bind(name(&s.status)?)
        .bind(s.created_at.to_rfc3339())
        .bind(to_json(s)?)
        .execute(&self.pool)
        .await?;
        Ok(())
    }

    pub async fn session(&self, id: Uuid) -> Result<Option<Session>> {
        sqlx::query("SELECT data FROM sessions WHERE id = ?")
            .bind(id.to_string())
            .fetch_optional(&self.pool)
            .await?
            .as_ref()
            .map(from_json)
            .transpose()
    }

    /// Newest first.
    pub async fn sessions(&self, project: Option<Uuid>, limit: u32) -> Result<Vec<Session>> {
        sqlx::query(
            "SELECT data FROM sessions WHERE ?1 IS NULL OR project_id = ?1
             ORDER BY created_at DESC LIMIT ?2",
        )
        .bind(project.map(|p| p.to_string()))
        .bind(limit)
        .fetch_all(&self.pool)
        .await?
        .iter()
        .map(from_json)
        .collect()
    }

    /// The latest completed run of the same endpoint that started before `session`.
    pub async fn previous_session(&self, session: &Session) -> Result<Option<Session>> {
        sqlx::query(
            "SELECT data FROM sessions
             WHERE project_id = ? AND endpoint_id = ? AND status = 'completed' AND created_at < ?
             ORDER BY created_at DESC LIMIT 1",
        )
        .bind(session.project_id.to_string())
        .bind(&session.endpoint_id)
        .bind(session.created_at.to_rfc3339())
        .fetch_optional(&self.pool)
        .await?
        .as_ref()
        .map(from_json)
        .transpose()
    }

    /// Sessions that were still running when the process died can never finish.
    pub async fn fail_interrupted(&self) -> Result<usize> {
        let mut count = 0;
        for mut s in self.sessions(None, u32::MAX).await? {
            if s.status.is_final() {
                continue;
            }
            s.status = SessionStatus::Failed;
            s.error = Some("Proofcell stopped while this run was in progress".into());
            s.finished_at = Some(chrono::Utc::now());
            self.save_session(&s).await?;
            let last: i64 =
                sqlx::query("SELECT COALESCE(MAX(seq), 0) FROM events WHERE session_id = ?")
                    .bind(s.id.to_string())
                    .fetch_one(&self.pool)
                    .await?
                    .try_get(0)?;
            // Without a final status event, event streams would never end.
            self.add_events(&[SessionEvent {
                seq: u64::try_from(last)? + 1,
                session_id: s.id,
                ts: chrono::Utc::now(),
                kind: EventKind::Status,
                data: serde_json::json!({ "status": s.status, "error": s.error }),
            }])
            .await?;
            count += 1;
        }
        Ok(count)
    }

    pub async fn session_count(&self) -> Result<u32> {
        Ok(sqlx::query("SELECT COUNT(*) FROM sessions")
            .fetch_one(&self.pool)
            .await?
            .try_get(0)?)
    }

    // Events

    pub async fn add_events(&self, events: &[SessionEvent]) -> Result<()> {
        let mut tx = self.pool.begin().await?;
        for e in events {
            sqlx::query("INSERT INTO events VALUES (?, ?, ?, ?)")
                .bind(e.session_id.to_string())
                .bind(i64::try_from(e.seq)?)
                .bind(name(&e.kind)?)
                .bind(to_json(e)?)
                .execute(&mut *tx)
                .await?;
        }
        tx.commit().await?;
        Ok(())
    }

    /// Events with `seq` greater than `after`, in order.
    pub async fn events(&self, session: Uuid, after: u64) -> Result<Vec<SessionEvent>> {
        sqlx::query("SELECT data FROM events WHERE session_id = ? AND seq > ? ORDER BY seq")
            .bind(session.to_string())
            .bind(i64::try_from(after).unwrap_or(i64::MAX))
            .fetch_all(&self.pool)
            .await?
            .iter()
            .map(from_json)
            .collect()
    }

    pub async fn events_of_kind(
        &self,
        session: Uuid,
        kind: EventKind,
    ) -> Result<Vec<SessionEvent>> {
        sqlx::query("SELECT data FROM events WHERE session_id = ? AND kind = ? ORDER BY seq")
            .bind(session.to_string())
            .bind(name(&kind)?)
            .fetch_all(&self.pool)
            .await?
            .iter()
            .map(from_json)
            .collect()
    }

    pub async fn event_count(&self, session: Uuid, kind: EventKind) -> Result<u32> {
        Ok(
            sqlx::query("SELECT COUNT(*) FROM events WHERE session_id = ? AND kind = ?")
                .bind(session.to_string())
                .bind(name(&kind)?)
                .fetch_one(&self.pool)
                .await?
                .try_get(0)?,
        )
    }

    // Findings

    pub async fn add_findings(&self, findings: &[Finding]) -> Result<()> {
        let mut tx = self.pool.begin().await?;
        for f in findings {
            insert_finding(&mut tx, f).await?;
        }
        tx.commit().await?;
        Ok(())
    }

    /// Swaps the results of the last project-wide static scan for new ones.
    pub async fn replace_scan(&self, project: Uuid, findings: &[Finding]) -> Result<()> {
        let mut tx = self.pool.begin().await?;
        sqlx::query("DELETE FROM findings WHERE project_id = ? AND session_id IS NULL")
            .bind(project.to_string())
            .execute(&mut *tx)
            .await?;
        for f in findings {
            insert_finding(&mut tx, f).await?;
        }
        tx.commit().await?;
        Ok(())
    }

    /// Most severe first.
    pub async fn findings(
        &self,
        project: Option<Uuid>,
        session: Option<Uuid>,
    ) -> Result<Vec<Finding>> {
        sqlx::query(
            "SELECT data FROM findings
             WHERE (?1 IS NULL OR project_id = ?1) AND (?2 IS NULL OR session_id = ?2)
             ORDER BY severity DESC, rowid",
        )
        .bind(project.map(|p| p.to_string()))
        .bind(session.map(|s| s.to_string()))
        .fetch_all(&self.pool)
        .await?
        .iter()
        .map(from_json)
        .collect()
    }

    pub async fn finding(&self, id: Uuid) -> Result<Option<Finding>> {
        sqlx::query("SELECT data FROM findings WHERE id = ?")
            .bind(id.to_string())
            .fetch_optional(&self.pool)
            .await?
            .as_ref()
            .map(from_json)
            .transpose()
    }

    /// What is wrong right now, most severe first. Each problem appears once, although
    /// every run stores its own copy: only the latest completed run of each endpoint
    /// counts, plus the latest scan.
    pub async fn open_findings(&self, project: Option<Uuid>) -> Result<Vec<Finding>> {
        let rows = sqlx::query(
            "SELECT f.data FROM findings f LEFT JOIN sessions s ON s.id = f.session_id
             WHERE (?1 IS NULL OR f.project_id = ?1) AND (f.session_id IS NULL OR s.id = (
                 SELECT id FROM sessions l
                 WHERE l.project_id = s.project_id AND l.endpoint_id = s.endpoint_id
                   AND l.status = 'completed'
                 ORDER BY l.created_at DESC LIMIT 1))
             ORDER BY f.severity DESC, f.session_id IS NULL, f.rowid",
        )
        .bind(project.map(|p| p.to_string()))
        .fetch_all(&self.pool)
        .await?;
        let mut seen = std::collections::HashSet::new();
        let mut open = Vec::new();
        for row in &rows {
            let f: Finding = from_json(row)?;
            let is_static = matches!(f.source, FindingSource::Static);
            if seen.insert((f.project_id, is_static, f.fingerprint.clone())) {
                open.push(f);
            }
        }
        Ok(open)
    }

    pub async fn open_counts(&self) -> Result<SeverityCounts> {
        let mut counts = SeverityCounts::default();
        for f in self.open_findings(None).await? {
            counts.add(f.severity);
        }
        Ok(counts)
    }

    // Settings

    pub async fn set(&self, key: &str, value: &str) -> Result<()> {
        sqlx::query(
            "INSERT INTO settings VALUES (?, ?) ON CONFLICT (key) DO UPDATE SET value = excluded.value",
        )
        .bind(key)
        .bind(value)
        .execute(&self.pool)
        .await?;
        Ok(())
    }

    pub async fn get(&self, key: &str) -> Result<Option<String>> {
        Ok(sqlx::query("SELECT value FROM settings WHERE key = ?")
            .bind(key)
            .fetch_optional(&self.pool)
            .await?
            .map(|r| r.try_get(0))
            .transpose()?)
    }
}

async fn insert_finding(tx: &mut sqlx::SqliteConnection, f: &Finding) -> Result<()> {
    sqlx::query("INSERT INTO findings VALUES (?, ?, ?, ?, ?)")
        .bind(f.id.to_string())
        .bind(f.project_id.to_string())
        .bind(f.session_id.map(|s| s.to_string()))
        .bind(f.severity as i64)
        .bind(to_json(f)?)
        .execute(tx)
        .await?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::{Duration, Utc};
    use pc_core::{Confidence, Evidence, Severity, Suite};

    async fn store() -> (tempfile::TempDir, Store) {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::open(&dir.path().join("t.db")).await.unwrap();
        (dir, store)
    }

    fn a_project() -> Project {
        Project {
            id: Uuid::new_v4(),
            name: "demo".into(),
            source_path: "C:/src".into(),
            workspace_path: "C:/ws".into(),
            created_at: Utc::now(),
            endpoint_count: 3,
            notes: vec![],
        }
    }

    fn a_session(p: &Project, status: SessionStatus, age_min: i64) -> Session {
        Session {
            id: Uuid::new_v4(),
            project_id: p.id,
            endpoint_id: "GET /x".into(),
            status,
            suites: vec![Suite::Injection],
            created_at: Utc::now() - Duration::minutes(age_min),
            finished_at: None,
            error: None,
            counts: SeverityCounts::default(),
        }
    }

    fn a_finding(p: &Project, s: Option<&Session>, print: &str, severity: Severity) -> Finding {
        Finding {
            id: Uuid::new_v4(),
            project_id: p.id,
            session_id: s.map(|s| s.id),
            source: FindingSource::Dynamic,
            rule_id: "r".into(),
            title: "t".into(),
            severity,
            confidence: Confidence::High,
            cwe: "CWE-89".into(),
            file: None,
            line: None,
            endpoint_id: None,
            param: None,
            fingerprint: print.into(),
            description: String::new(),
            evidence: Evidence::default(),
            recommendation: String::new(),
        }
    }

    #[tokio::test]
    async fn round_trips_and_cascades() {
        let (_dir, db) = store().await;
        let p = a_project();
        db.save_project(&p).await.unwrap();
        let mut s = a_session(&p, SessionStatus::Running, 0);
        db.save_session(&s).await.unwrap();
        s.status = SessionStatus::Completed;
        db.save_session(&s).await.unwrap();
        let events: Vec<_> = (1..=3)
            .map(|seq| SessionEvent {
                seq,
                session_id: s.id,
                ts: Utc::now(),
                kind: EventKind::Log,
                data: serde_json::json!({ "line": seq }),
            })
            .collect();
        db.add_events(&events).await.unwrap();
        db.add_findings(&[
            a_finding(&p, Some(&s), "low", Severity::Low),
            a_finding(&p, Some(&s), "crit", Severity::Critical),
        ])
        .await
        .unwrap();

        assert_eq!(db.project(p.id).await.unwrap().unwrap().name, "demo");
        assert_eq!(
            db.session(s.id).await.unwrap().unwrap().status,
            SessionStatus::Completed
        );
        assert_eq!(db.events(s.id, 1).await.unwrap().len(), 2);
        let found = db.findings(None, Some(s.id)).await.unwrap();
        assert_eq!(found[0].severity, Severity::Critical);

        assert!(db.delete_project(p.id).await.unwrap());
        assert!(db.session(s.id).await.unwrap().is_none());
        assert!(db.events(s.id, 0).await.unwrap().is_empty());
        assert!(db.findings(None, None).await.unwrap().is_empty());
    }

    #[tokio::test]
    async fn counts_only_the_latest_run_and_each_problem_once() {
        let (_dir, db) = store().await;
        let p = a_project();
        db.save_project(&p).await.unwrap();
        let old = a_session(&p, SessionStatus::Completed, 10);
        let new = a_session(&p, SessionStatus::Completed, 1);
        for s in [&old, &new] {
            db.save_session(s).await.unwrap();
        }
        db.add_findings(&[
            a_finding(&p, Some(&old), "fixed-since", Severity::Critical),
            a_finding(&p, Some(&new), "same", Severity::High),
            a_finding(&p, Some(&new), "same", Severity::High),
        ])
        .await
        .unwrap();
        let counts = db.open_counts().await.unwrap();
        assert_eq!((counts.critical, counts.high), (0, 1));
        assert_eq!(db.previous_session(&new).await.unwrap().unwrap().id, old.id);
        assert!(db.previous_session(&old).await.unwrap().is_none());
    }

    #[tokio::test]
    async fn rescan_replaces_only_scan_findings() {
        let (_dir, db) = store().await;
        let p = a_project();
        db.save_project(&p).await.unwrap();
        let s = a_session(&p, SessionStatus::Completed, 1);
        db.save_session(&s).await.unwrap();
        db.add_findings(&[a_finding(&p, Some(&s), "run", Severity::High)])
            .await
            .unwrap();
        for print in ["scan1", "scan2"] {
            db.replace_scan(p.id, &[a_finding(&p, None, print, Severity::Low)])
                .await
                .unwrap();
        }
        let prints: Vec<_> = db
            .findings(Some(p.id), None)
            .await
            .unwrap()
            .into_iter()
            .map(|f| f.fingerprint)
            .collect();
        assert_eq!(prints, ["run", "scan2"]);
    }

    #[tokio::test]
    async fn interrupted_sessions_fail_on_restart() {
        let (_dir, db) = store().await;
        let p = a_project();
        db.save_project(&p).await.unwrap();
        let running = a_session(&p, SessionStatus::Testing, 1);
        let done = a_session(&p, SessionStatus::Completed, 2);
        for s in [&running, &done] {
            db.save_session(s).await.unwrap();
        }
        assert_eq!(db.fail_interrupted().await.unwrap(), 1);
        assert_eq!(
            db.event_count(running.id, EventKind::Status).await.unwrap(),
            1
        );
        assert_eq!(
            db.session(running.id).await.unwrap().unwrap().status,
            SessionStatus::Failed
        );
        assert_eq!(
            db.session(done.id).await.unwrap().unwrap().status,
            SessionStatus::Completed
        );
    }
}
