//! The broker: grants, the audit log and the kill switch.
//!
//! See "Permission and trust model" in the whitepaper. The Control UI and the
//! IPC to the injected DLLs will also live in the broker process.

mod audit;
mod capabilities;
mod kill;

pub use audit::{AuditSink, MemoryAudit};
pub use capabilities::{CapabilityStore, Denied, GrantDuration};
pub use kill::KillSwitch;

use std::sync::Arc;

use winmcp_core::{AuditEntry, CapabilityId, Outcome};

/// What the other components get a handle to.
pub struct Broker {
    pub capabilities: CapabilityStore,
    audit: Arc<dyn AuditSink>,
}

impl Broker {
    pub fn new(audit: Arc<dyn AuditSink>) -> Self {
        Self {
            capabilities: CapabilityStore::default(),
            audit,
        }
    }

    pub fn record(
        &self,
        capability: Option<CapabilityId>,
        action: impl Into<String>,
        outcome: Outcome,
    ) {
        self.audit.record(AuditEntry {
            at: jiff::Timestamp::now(),
            capability,
            action: action.into(),
            outcome,
        });
    }
}
