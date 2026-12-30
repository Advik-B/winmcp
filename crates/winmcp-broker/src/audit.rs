use std::sync::Mutex;

use winmcp_core::AuditEntry;

/// Where audit entries go. Append only: there is no way to edit or drop one.
pub trait AuditSink: Send + Sync {
    fn record(&self, entry: AuditEntry);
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
}
