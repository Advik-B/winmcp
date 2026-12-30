//! Grants for system settings, such as the wallpaper. A setting is not a
//! window, so it has no capability token: the grant is for one kind of
//! setting, and it lasts the session.

use std::collections::HashMap;
use std::sync::Mutex;

use jiff::Timestamp;
use winmcp_core::SettingKind;

/// When a setting change asks the person.
// TODO: the person picks this in the settings window, once there is one
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum SettingConsent {
    /// The first change of each kind asks, and the grant lasts until the
    /// server exits, a revoke, or the kill switch.
    #[default]
    Session,
    /// Every change asks.
    EachChange,
}

/// The kinds of setting the person granted, with when.
#[derive(Default)]
pub struct SettingGrants {
    grants: Mutex<HashMap<SettingKind, Timestamp>>,
}

impl SettingGrants {
    pub fn grant(&self, kind: SettingKind) {
        self.grants.lock().unwrap().insert(kind, Timestamp::now());
    }

    pub fn has(&self, kind: SettingKind) -> bool {
        self.grants.lock().unwrap().contains_key(&kind)
    }

    pub fn revoke(&self, kind: SettingKind) -> bool {
        self.grants.lock().unwrap().remove(&kind).is_some()
    }

    pub fn revoke_all(&self) -> usize {
        let mut grants = self.grants.lock().unwrap();
        let n = grants.len();
        grants.clear();
        n
    }

    /// The live grants, oldest first.
    pub fn list(&self) -> Vec<(SettingKind, Timestamp)> {
        let mut out: Vec<_> = self
            .grants
            .lock()
            .unwrap()
            .iter()
            .map(|(k, t)| (*k, *t))
            .collect();
        out.sort_by_key(|(_, t)| *t);
        out
    }
}
