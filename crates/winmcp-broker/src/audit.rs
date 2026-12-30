use std::sync::Mutex;

use winmcp_core::AuditEntry;

/// Where audit entries go. Append only: there is no way to edit or drop one.
pub trait AuditSink: Send + Sync {
    fn record(&self, entry: AuditEntry);

    /// The last `n` entries, newest last, for the control window.
    fn recent(&self, _n: usize) -> Vec<AuditEntry> {
        Vec::new()
    }
}

/// Keeps the log in memory. A file sink comes with session replay.
#[derive(Default)]
pub struct MemoryAudit {
    entries: Mutex<Vec<AuditEntry>>,
}

impl MemoryAudit {
    pub fn entries(&self) -> Vec<AuditEntry> {
        self.entries.lock().unwrap().clone()
    }
}

impl AuditSink for MemoryAudit {
    fn record(&self, entry: AuditEntry) {
        tracing::info!(action = %entry.action, outcome = ?entry.outcome, "audit");
        self.entries.lock().unwrap().push(entry);
    }

    fn recent(&self, n: usize) -> Vec<AuditEntry> {
        let entries = self.entries.lock().unwrap();
        entries[entries.len().saturating_sub(n)..].to_vec()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use winmcp_core::Outcome;

    #[test]
    fn recent_is_the_tail() {
        let audit = MemoryAudit::default();
        for i in 0..5 {
            audit.record(AuditEntry {
                at: jiff::Timestamp::now(),
                capability: None,
                action: format!("a{i}"),
                outcome: Outcome::Done,
            });
        }
        let tail: Vec<_> = audit.recent(2).into_iter().map(|e| e.action).collect();
        assert_eq!(tail, ["a3", "a4"]);
        assert_eq!(audit.recent(99).len(), 5);
    }
}
