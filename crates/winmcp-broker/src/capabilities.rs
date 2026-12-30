use std::collections::HashMap;
use std::sync::Mutex;

use jiff::{SignedDuration, Timestamp};
use winmcp_core::{Capability, CapabilityId, Target};

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum Denied {
    #[error("no such capability, or it was revoked")]
    Unknown,
    #[error("the capability expired")]
    Expired,
    #[error("the window no longer matches the granted process and class")]
    WrongTarget,
}

/// How long a new grant lasts.
// TODO: the person picks this in the settings window, once there is one
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum GrantDuration {
    /// Until the server exits, a revoke, or the kill switch.
    #[default]
    Session,
    For(SignedDuration),
}

/// The live grants. Every action re-validates its capability here.
#[derive(Default)]
pub struct CapabilityStore {
    caps: Mutex<HashMap<CapabilityId, Capability>>,
}

impl CapabilityStore {
    pub fn mint(
        &self,
        target: Target,
        title: impl Into<String>,
        duration: GrantDuration,
    ) -> Capability {
        let cap = Capability {
            id: CapabilityId::new(),
            target,
            title: title.into(),
            expires_at: match duration {
                GrantDuration::Session => None,
                GrantDuration::For(ttl) => Some(Timestamp::now() + ttl),
            },
        };
        self.caps.lock().unwrap().insert(cap.id, cap.clone());
        cap
    }

    pub fn get(&self, id: CapabilityId) -> Option<Capability> {
        self.caps.lock().unwrap().get(&id).cloned()
    }

    /// A live grant for exactly this target.
    pub fn find(&self, target: &Target) -> Option<Capability> {
        let now = Timestamp::now();
        let mut caps = self.caps.lock().unwrap();
        caps.retain(|_, c| !c.is_expired(now));
        caps.values().find(|c| c.target == *target).cloned()
    }

    /// The live grants, oldest first is not promised.
    pub fn list(&self) -> Vec<Capability> {
        let now = Timestamp::now();
        let mut caps = self.caps.lock().unwrap();
        caps.retain(|_, c| !c.is_expired(now));
        caps.values().cloned().collect()
    }

    /// Checks that `id` is live and still bound to what the window resolves
    /// to right now.
    pub fn validate(&self, id: CapabilityId, actual: &Target) -> Result<Capability, Denied> {
        self.validate_at(id, actual, Timestamp::now())
    }

    pub fn validate_at(
        &self,
        id: CapabilityId,
        actual: &Target,
        now: Timestamp,
    ) -> Result<Capability, Denied> {
        let mut caps = self.caps.lock().unwrap();
        let cap = caps.get(&id).ok_or(Denied::Unknown)?;
        if cap.is_expired(now) {
            // nothing can bring it back, so don't keep it around
            caps.remove(&id);
            return Err(Denied::Expired);
        }
        if cap.target != *actual {
            return Err(Denied::WrongTarget);
        }
        Ok(cap.clone())
    }

    pub fn revoke(&self, id: CapabilityId) -> bool {
        self.caps.lock().unwrap().remove(&id).is_some()
    }

    pub fn revoke_all(&self) -> usize {
        let mut caps = self.caps.lock().unwrap();
        let n = caps.len();
        caps.clear();
        n
    }

    pub fn len(&self) -> usize {
        self.caps.lock().unwrap().len()
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn five_mins() -> GrantDuration {
        GrantDuration::For(SignedDuration::from_mins(5))
    }

    fn notepad(pid: u32) -> Target {
        Target {
            hwnd: 0x100 + pid as isize,
            pid,
            image_path: r"C:\Windows\System32\notepad.exe".into(),
            window_class: "Notepad".into(),
        }
    }

    #[test]
    fn mint_then_validate() {
        let store = CapabilityStore::default();
        let cap = store.mint(notepad(1), "", five_mins());
        assert_eq!(store.validate(cap.id, &notepad(1)), Ok(cap));
    }

    #[test]
    fn recycled_hwnd_is_refused() {
        let store = CapabilityStore::default();
        let cap = store.mint(notepad(1), "", five_mins());
        assert_eq!(
            store.validate(cap.id, &notepad(2)),
            Err(Denied::WrongTarget)
        );

        let mut other_class = notepad(1);
        other_class.window_class = "Chrome_WidgetWin_1".into();
        assert_eq!(
            store.validate(cap.id, &other_class),
            Err(Denied::WrongTarget)
        );
    }

    #[test]
    fn expired_is_refused_and_dropped() {
        let store = CapabilityStore::default();
        let cap = store.mint(notepad(1), "", five_mins());
        let later = cap.expires_at.unwrap() + SignedDuration::from_secs(1);
        assert_eq!(
            store.validate_at(cap.id, &notepad(1), later),
            Err(Denied::Expired)
        );
        assert!(store.get(cap.id).is_none());
    }

    #[test]
    fn revoke() {
        let store = CapabilityStore::default();
        let a = store.mint(notepad(1), "", five_mins());
        let b = store.mint(notepad(2), "", five_mins());
        assert!(store.revoke(a.id));
        assert!(!store.revoke(a.id));
        assert_eq!(store.validate(a.id, &notepad(1)), Err(Denied::Unknown));
        assert!(store.get(b.id).is_some());
        assert_eq!(store.revoke_all(), 1);
        assert!(store.is_empty());
    }

    #[test]
    fn find_and_list_skip_expired() {
        let store = CapabilityStore::default();
        let session = store.mint(notepad(1), "Notepad", GrantDuration::default());
        assert_eq!(session.expires_at, None);
        store.mint(
            notepad(2),
            "",
            GrantDuration::For(SignedDuration::from_secs(-1)),
        );
        assert_eq!(store.find(&notepad(1)), Some(session.clone()));
        assert_eq!(store.find(&notepad(2)), None);
        assert_eq!(store.list(), vec![session]);
    }
}
