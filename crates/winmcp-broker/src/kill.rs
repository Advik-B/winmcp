use std::sync::Arc;

use crate::Broker;

/// Takes every grant back at once and closes every shield. The handoff
/// thread fires it on Win+Shift+Esc.
// TODO: flip every g_sessionActive too, once the hook DLL takes IPC
#[derive(Clone)]
pub struct KillSwitch {
    broker: Arc<Broker>,
}

impl KillSwitch {
    pub fn new(broker: Arc<Broker>) -> Self {
        Self { broker }
    }

    pub fn trigger(&self) -> usize {
        self.broker.abort()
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
