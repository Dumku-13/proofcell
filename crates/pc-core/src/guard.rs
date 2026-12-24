//! Safety guard, ported from rangeforge: nothing is tested unless it is a sandbox
//! this process created, the kill switch stops everything, and every decision
//! is written to an append-only audit log. Tearing a sandbox down is never gated:
//! cleanup must work while the kill switch is engaged.

use chrono::Utc;
use std::collections::HashSet;
use std::fs::OpenOptions;
use std::io::Write;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

#[derive(Debug, Clone, thiserror::Error, PartialEq, Eq)]
pub enum GuardError {
    #[error("kill switch is engaged")]
    Killed,
    #[error("`{0}` is not a sandbox created by this platform")]
    OutOfScope(String),
    #[error("audit log could not be written: {0}")]
    Audit(String),
}

#[derive(Clone)]
pub struct Guard {
    inner: Arc<Inner>,
}

struct Inner {
    killed: AtomicBool,
    sandboxes: Mutex<HashSet<String>>,
    audit_path: PathBuf,
    audit_lock: Mutex<()>,
}

impl Guard {
    pub fn new(audit_path: impl Into<PathBuf>) -> Self {
        Self {
            inner: Arc::new(Inner {
                killed: AtomicBool::new(false),
                sandboxes: Mutex::new(HashSet::new()),
                audit_path: audit_path.into(),
                audit_lock: Mutex::new(()),
            }),
        }
    }

    /// Call before creating anything for a sandbox. Puts it in scope, or refuses
    /// while the kill switch is engaged.
    pub fn open(&self, sandbox_id: &str) -> Result<(), GuardError> {
        let verdict = if self.is_killed() {
            Err(GuardError::Killed)
        } else {
            Ok(())
        };
        self.audit(sandbox_id, "sandbox.create", &verdict)?;
        verdict?;
        self.set().insert(sandbox_id.to_owned());
        Ok(())
    }

    /// Takes a sandbox out of scope. Every later `check` on it is refused.
    pub fn close(&self, sandbox_id: &str) {
        if self.set().remove(sandbox_id) {
            // The sandbox is already out of scope, so a failed write cannot allow anything.
            let _ = self.audit(sandbox_id, "sandbox.close", &Ok(()));
        }
    }

    /// Takes effect even if it cannot be written to the audit log.
    pub fn engage_kill_switch(&self) {
        self.inner.killed.store(true, Ordering::SeqCst);
        let _ = self.audit("-", "kill_switch.engage", &Ok(()));
    }

    /// Stays engaged if the release cannot be written to the audit log.
    pub fn release_kill_switch(&self) -> Result<(), GuardError> {
        self.audit("-", "kill_switch.release", &Ok(()))?;
        self.inner.killed.store(false, Ordering::SeqCst);
        Ok(())
    }

    pub fn is_killed(&self) -> bool {
        self.inner.killed.load(Ordering::SeqCst)
    }

    /// Call before every action against a sandbox. Fails closed if the decision
    /// cannot be audited.
    pub fn check(&self, sandbox_id: &str, action: &str) -> Result<(), GuardError> {
        let verdict = if self.is_killed() {
            Err(GuardError::Killed)
        } else if !self.set().contains(sandbox_id) {
            Err(GuardError::OutOfScope(sandbox_id.to_owned()))
        } else {
            Ok(())
        };
        self.audit(sandbox_id, action, &verdict)?;
        verdict
    }

    /// Call before the server itself sends anything to the internet, with what is sent and
    /// where. Fails closed if it cannot be audited.
    pub fn check_network(&self, action: &str, what: &str) -> Result<(), GuardError> {
        if self.is_killed() {
            self.audit("-", action, &Err(GuardError::Killed))?;
            return Err(GuardError::Killed);
        }
        self.write("-", action, true, Some(what.to_owned()))
    }

    /// Notes a change the user made that decides what later runs send. Call before making it.
    pub fn record(&self, action: &str, what: &str) -> Result<(), GuardError> {
        self.write("-", action, true, Some(what.to_owned()))
    }

    fn set(&self) -> std::sync::MutexGuard<'_, HashSet<String>> {
        self.inner
            .sandboxes
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    fn audit(
        &self,
        sandbox_id: &str,
        action: &str,
        verdict: &Result<(), GuardError>,
    ) -> Result<(), GuardError> {
        let reason = verdict.as_ref().err().map(ToString::to_string);
        self.write(sandbox_id, action, verdict.is_ok(), reason)
    }

    fn write(
        &self,
        sandbox_id: &str,
        action: &str,
        allowed: bool,
        reason: Option<String>,
    ) -> Result<(), GuardError> {
        let line = serde_json::json!({
            "ts": Utc::now(),
            "sandbox": sandbox_id,
            "action": action,
            "allowed": allowed,
            "reason": reason,
        });
        let write = || -> std::io::Result<()> {
            let _one_writer = self
                .inner
                .audit_lock
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            if let Some(dir) = self.inner.audit_path.parent() {
                std::fs::create_dir_all(dir)?;
            }
            let mut file = OpenOptions::new()
                .create(true)
                .append(true)
                .open(&self.inner.audit_path)?;
            file.write_all(format!("{line}\n").as_bytes())
        };
        write().map_err(|e| GuardError::Audit(e.to_string()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn guard() -> Guard {
        Guard::new(std::env::temp_dir().join(format!("pc-audit-{}.jsonl", uuid::Uuid::new_v4())))
    }

    #[test]
    fn refuses_unregistered_sandbox() {
        assert_eq!(
            guard().check("example.com", "send"),
            Err(GuardError::OutOfScope("example.com".into()))
        );
    }

    #[test]
    fn allows_open_sandbox_then_refuses_after_close() {
        let g = guard();
        g.open("pc-1").unwrap();
        assert!(g.check("pc-1", "send").is_ok());
        g.close("pc-1");
        assert!(g.check("pc-1", "send").is_err());
    }

    #[test]
    fn kill_switch_refuses_everything() {
        let g = guard();
        g.open("pc-1").unwrap();
        g.engage_kill_switch();
        assert_eq!(g.check("pc-1", "send"), Err(GuardError::Killed));
    }

    #[test]
    fn audits_denials() {
        let g = guard();
        let _ = g.check("nope", "send");
        let log = std::fs::read_to_string(&g.inner.audit_path).unwrap();
        assert!(log.contains("\"allowed\":false"));
    }

    #[test]
    fn network_use_is_audited_and_stopped_by_the_kill_switch() {
        let g = guard();
        g.check_network("network.lookup", "3 names to api.osv.dev")
            .unwrap();
        g.engage_kill_switch();
        assert_eq!(
            g.check_network("network.lookup", "3 names"),
            Err(GuardError::Killed)
        );
        let log = std::fs::read_to_string(&g.inner.audit_path).unwrap();
        assert!(log.contains("3 names to api.osv.dev"));
        assert_eq!(log.matches("network.lookup").count(), 2);
        assert_eq!(log.matches("\"allowed\":false").count(), 1);
        let unwritable = Guard::new(std::env::temp_dir());
        assert!(matches!(
            unwritable.check_network("network.lookup", "x"),
            Err(GuardError::Audit(_))
        ));
    }

    #[test]
    fn kill_switch_blocks_new_sandboxes_until_released() {
        let g = guard();
        g.engage_kill_switch();
        assert_eq!(g.open("pc-1"), Err(GuardError::Killed));
        g.release_kill_switch().unwrap();
        assert!(
            g.check("pc-1", "send").is_err(),
            "a refused open must not leave it in scope"
        );
        g.open("pc-1").unwrap();
        assert!(g.check("pc-1", "send").is_ok());
    }

    #[test]
    fn fails_closed_when_audit_cannot_be_written() {
        // A directory cannot be opened as a log file.
        let g = Guard::new(std::env::temp_dir());
        assert!(matches!(g.open("pc-1"), Err(GuardError::Audit(_))));
        assert!(matches!(g.check("pc-1", "send"), Err(GuardError::Audit(_))));
    }

    #[test]
    fn concurrent_audit_lines_stay_whole() {
        let g = guard();
        g.open("pc-1").unwrap();
        std::thread::scope(|s| {
            for _ in 0..8 {
                s.spawn(|| (0..50).for_each(|_| g.check("pc-1", "send").unwrap()));
            }
        });
        let log = std::fs::read_to_string(&g.inner.audit_path).unwrap();
        assert_eq!(log.lines().count(), 401);
        assert!(
            log.lines()
                .all(|l| serde_json::from_str::<serde_json::Value>(l).is_ok())
        );
    }
}
