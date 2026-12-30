use std::sync::Arc;

use winmcp_core::Outcome;

use crate::Broker;

/// Takes every grant back at once.
///
/// For now this only revokes capabilities. The whitepaper ("The Esc handoff")
/// puts the trigger on a dedicated thread with a global hotkey, so that a
/// blocked UIA call or hook cannot stop it. That thread comes with the shield,
/// together with flipping every g_sessionActive and closing the shields.
#[derive(Clone)]
pub struct KillSwitch {
    broker: Arc<Broker>,
}

impl KillSwitch {
    pub fn new(broker: Arc<Broker>) -> Self {
        Self { broker }
    }

    pub fn trigger(&self) -> usize {
        let n = self.broker.capabilities.revoke_all();
        self.broker
            .record(None, format!("kill switch, revoked {n}"), Outcome::Done);
        n
    }
}

#[cfg(test)]
mod tests {
    use jiff::SignedDuration;
    use winmcp_core::Target;

    use super::*;
    use crate::{GrantDuration, MemoryAudit};

    #[test]
    fn trigger_revokes_and_logs() {
        let audit = Arc::new(MemoryAudit::default());
        let broker = Arc::new(Broker::new(audit.clone()));
        let target = Target {
            hwnd: 0x70,
            pid: 7,
            image_path: "x.exe".into(),
            window_class: "X".into(),
        };
        broker.capabilities.mint(
            target.clone(),
            "",
            GrantDuration::For(SignedDuration::from_mins(1)),
        );
        broker
            .capabilities
            .mint(target, "", GrantDuration::default());

        assert_eq!(KillSwitch::new(broker.clone()).trigger(), 2);
        assert!(broker.capabilities.is_empty());
        assert_eq!(audit.entries().len(), 1);
    }
}
