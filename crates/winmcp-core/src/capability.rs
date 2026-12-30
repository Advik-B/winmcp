use std::path::PathBuf;

use jiff::Timestamp;
use serde::{Deserialize, Serialize};
use uuid::Uuid;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(transparent)]
pub struct CapabilityId(pub Uuid);

impl CapabilityId {
    pub fn new() -> Self {
        Self(Uuid::new_v4())
    }
}

impl Default for CapabilityId {
    fn default() -> Self {
        Self::new()
    }
}

impl std::fmt::Display for CapabilityId {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        self.0.fmt(f)
    }
}

/// What a grant is bound to.
///
/// This is deliberately not an HWND. Windows recycles HWNDs, so a grant on a
/// handle could end up pointing at a different window.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct Target {
    pub pid: u32,
    pub image_path: PathBuf,
    pub window_class: String,
}

/// A grant from the person to act on one target until `expires_at`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Capability {
    pub id: CapabilityId,
    pub target: Target,
    pub expires_at: Timestamp,
}

impl Capability {
    pub fn is_expired(&self, now: Timestamp) -> bool {
        now >= self.expires_at
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_trip() {
        let cap = Capability {
            id: CapabilityId::new(),
            target: Target {
                pid: 4242,
                image_path: r"C:\Windows\System32\notepad.exe".into(),
                window_class: "Notepad".into(),
            },
            expires_at: "2026-12-30T12:00:00Z".parse().unwrap(),
        };
        let s = serde_json::to_string(&cap).unwrap();
        let back: Capability = serde_json::from_str(&s).unwrap();
        assert_eq!(back, cap);
    }
}
