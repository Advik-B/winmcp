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

/// What a grant is bound to: one window of one process.
///
/// The HWND alone is not enough, because Windows recycles HWNDs. The PID,
/// image and class alone are not enough either: every Chrome window shares
/// them, so granting one would grant the bank tab in another. Together, a
/// recycled handle fails the match.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct Target {
    pub hwnd: isize,
    pub pid: u32,
    pub image_path: PathBuf,
    pub window_class: String,
}

/// A grant from the person to act on one target.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Capability {
    pub id: CapabilityId,
    pub target: Target,
    /// The window title when the person granted it, to name the grant in the UI.
    #[serde(default)]
    pub title: String,
    /// None lasts until the session ends: the server exits, the person
    /// revokes it, or the kill switch fires.
    pub expires_at: Option<Timestamp>,
}

impl Capability {
    pub fn is_expired(&self, now: Timestamp) -> bool {
        self.expires_at.is_some_and(|at| now >= at)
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
                hwnd: 0x1a2b,
                pid: 4242,
                image_path: r"C:\Windows\System32\notepad.exe".into(),
                window_class: "Notepad".into(),
            },
            title: "Untitled - Notepad".into(),
            expires_at: Some("2026-12-30T12:00:00Z".parse().unwrap()),
        };
        let s = serde_json::to_string(&cap).unwrap();
        let back: Capability = serde_json::from_str(&s).unwrap();
        assert_eq!(back, cap);
    }

    #[test]
    fn session_grant_never_expires() {
        let cap = Capability {
            id: CapabilityId::new(),
            target: Target {
                hwnd: 0x10,
                pid: 1,
                image_path: "x.exe".into(),
                window_class: "X".into(),
            },
            title: String::new(),
            expires_at: None,
        };
        assert!(!cap.is_expired("2999-01-01T00:00:00Z".parse().unwrap()));
    }
}
