use jiff::Timestamp;
use serde::{Deserialize, Serialize};

use crate::CapabilityId;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", content = "reason", rename_all = "lowercase")]
pub enum Outcome {
    Done,
    Refused(String),
    Failed(String),
}

/// One line of the audit log. A wallpaper change is one entry, and so is an
/// injection.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AuditEntry {
    pub at: Timestamp,
    /// None for actions that need no grant, such as a capture of the window list.
    pub capability: Option<CapabilityId>,
    pub action: String,
    pub outcome: Outcome,
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn round_trip() {
        let entry = AuditEntry {
            at: Timestamp::now(),
            capability: Some(CapabilityId::new()),
            action: "capture elements".into(),
            outcome: Outcome::Failed("not implemented yet".into()),
        };
        let back: AuditEntry = serde_json::from_value(json!(entry)).unwrap();
        assert_eq!(back, entry);
    }

    #[test]
    fn outcome_shape() {
        assert_eq!(json!(Outcome::Done), json!({ "kind": "done" }));
        assert_eq!(
            json!(Outcome::Refused("no grant".into())),
            json!({ "kind": "refused", "reason": "no grant" })
        );
    }
}
