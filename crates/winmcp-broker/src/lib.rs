//! The broker: grants, the audit log and the kill switch.
//!
//! See "Permission and trust model" in the whitepaper. The Control UI and the
//! IPC to the injected DLLs will also live in the broker process.

mod audit;
mod capabilities;
mod gate;
pub mod handoff;
mod kill;
mod ports;
mod session;
mod settings;

pub use audit::{AuditSink, MemoryAudit};
pub use capabilities::{CapabilityStore, Denied, GrantDuration};
pub use gate::{PROMPT_TIMEOUT, Refusal};
pub use kill::KillSwitch;
pub use ports::{ApprovalRequest, Approver, Decision, DenyAll, NoShields, Shields, Subject};
pub use settings::{SettingConsent, SettingGrants};

use std::sync::atomic::AtomicBool;
use std::sync::{Arc, Mutex, OnceLock};

use winmcp_core::{AuditEntry, CapabilityId, Outcome};

/// What the other components get a handle to.
pub struct Broker {
    pub capabilities: CapabilityStore,
    /// The kinds of system setting the person granted.
    pub settings: SettingGrants,
    setting_consent: Mutex<SettingConsent>,
    audit: Arc<dyn AuditSink>,
    // set once at startup. The shields need the broker to pause it, so they
    // cannot be passed to new.
    approver: OnceLock<Arc<dyn Approver>>,
    shields: OnceLock<Arc<dyn Shields>>,
    session: session::Session,
    prompt_lock: tokio::sync::Mutex<()>,
    /// False until the handoff thread holds Win+Shift+Esc.
    pub kill_switch_ready: AtomicBool,
}

impl Broker {
    pub fn new(audit: Arc<dyn AuditSink>) -> Self {
        Self {
            capabilities: CapabilityStore::default(),
            settings: SettingGrants::default(),
            setting_consent: Mutex::new(SettingConsent::default()),
            audit,
            approver: OnceLock::new(),
            shields: OnceLock::new(),
            session: Default::default(),
            prompt_lock: Default::default(),
            kill_switch_ready: AtomicBool::new(false),
        }
    }

    /// Ignored if an approver is set already.
    pub fn set_approver(&self, approver: Arc<dyn Approver>) {
        let _ = self.approver.set(approver);
    }

    /// Ignored if shields are set already.
    pub fn set_shields(&self, shields: Arc<dyn Shields>) {
        let _ = self.shields.set(shields);
    }

    pub fn set_setting_consent(&self, consent: SettingConsent) {
        *self.setting_consent.lock().unwrap() = consent;
    }

    pub fn setting_consent(&self) -> SettingConsent {
        *self.setting_consent.lock().unwrap()
    }

    pub fn approver(&self) -> Arc<dyn Approver> {
        self.approver
            .get()
            .cloned()
            .unwrap_or_else(|| Arc::new(DenyAll))
    }

    pub fn shields(&self) -> Arc<dyn Shields> {
        self.shields
            .get()
            .cloned()
            .unwrap_or_else(|| Arc::new(NoShields))
    }

    pub fn recent_audit(&self, n: usize) -> Vec<AuditEntry> {
        self.audit.recent(n)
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
