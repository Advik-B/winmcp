//! Pause, resume and abort. See "The Esc handoff" in the whitepaper: the
//! first Esc pauses and keeps the grants, a hold or a double tap aborts and
//! drops them.

use std::collections::HashMap;
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering};

use winmcp_core::{CapabilityId, Outcome, SettingKind};

use crate::Broker;

#[derive(Default)]
pub(crate) struct Session {
    paused: AtomicBool,
    /// The windows with a shield, and the grant each one is under.
    covered: Mutex<HashMap<isize, CapabilityId>>,
}

impl Broker {
    pub fn is_paused(&self) -> bool {
        self.session.paused.load(Ordering::SeqCst)
    }

    /// True if Claude works on `hwnd` right now. Never blocks, because the
    /// keyboard hook calls it: a busy lock answers false and Esc passes.
    pub fn is_controlled(&self, hwnd: isize) -> bool {
        !self.is_paused()
            && self
                .session
                .covered
                .try_lock()
                .is_ok_and(|c| c.contains_key(&hwnd))
    }

    /// The covered windows and their grants.
    pub fn covered(&self) -> Vec<(isize, CapabilityId)> {
        let covered = self.session.covered.lock().unwrap();
        covered.iter().map(|(h, c)| (*h, *c)).collect()
    }

    /// Puts a shield on `hwnd` for as long as `cap` lives.
    pub fn cover(&self, hwnd: isize, cap: CapabilityId) {
        let new = self.session.covered.lock().unwrap().insert(hwnd, cap) != Some(cap);
        if new {
            self.shields().cover(hwnd, cap);
        }
    }

    /// The window went away, so its shield went with it.
    pub fn forget_window(&self, hwnd: isize) {
        self.session.covered.lock().unwrap().remove(&hwnd);
    }

    /// Freezes Claude and hands the apps back, but keeps the grants for a
    /// resume. False if it was paused already.
    pub fn pause(&self) -> bool {
        if self.session.paused.swap(true, Ordering::SeqCst) {
            return false;
        }
        self.shields().hide_all();
        self.record(None, "pause", Outcome::Done);
        true
    }

    pub fn resume(&self) -> bool {
        if !self.session.paused.swap(false, Ordering::SeqCst) {
            return false;
        }
        self.shields().show_all();
        self.record(None, "resume", Outcome::Done);
        true
    }

    /// Drops one grant and its shields.
    pub fn revoke(&self, cap: CapabilityId) -> bool {
        if !self.capabilities.revoke(cap) {
            return false;
        }
        self.session
            .covered
            .lock()
            .unwrap()
            .retain(|_, c| *c != cap);
        self.shields().uncover_cap(cap);
        self.record(Some(cap), "revoke", Outcome::Done);
        true
    }

    /// Drops the grant for one kind of setting.
    pub fn revoke_setting(&self, kind: SettingKind) -> bool {
        if !self.settings.revoke(kind) {
            return false;
        }
        self.record(
            None,
            format!("revoke setting {}", kind.label()),
            Outcome::Done,
        );
        true
    }

    /// Drops every grant and every shield, and ends any pause. Returns how
    /// many grants it revoked, setting grants included.
    pub fn abort(&self) -> usize {
        let n = self.capabilities.revoke_all() + self.settings.revoke_all();
        self.session.covered.lock().unwrap().clear();
        self.shields().clear();
        self.session.paused.store(false, Ordering::SeqCst);
        self.record(None, format!("abort, revoked {n}"), Outcome::Done);
        n
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use winmcp_core::Target;

    use super::*;
    use crate::{GrantDuration, MemoryAudit, Shields};

    #[derive(Default)]
    struct Recorder(Mutex<Vec<String>>);

    impl Recorder {
        fn take(&self) -> Vec<String> {
            std::mem::take(&mut *self.0.lock().unwrap())
        }
    }

    impl Shields for Recorder {
        fn cover(&self, hwnd: isize, _cap: CapabilityId) {
            self.0.lock().unwrap().push(format!("cover {hwnd}"));
        }
        fn uncover_cap(&self, _cap: CapabilityId) {
            self.0.lock().unwrap().push("uncover".into());
        }
        fn hide_all(&self) {
            self.0.lock().unwrap().push("hide".into());
        }
        fn show_all(&self) {
            self.0.lock().unwrap().push("show".into());
        }
        fn clear(&self) {
            self.0.lock().unwrap().push("clear".into());
        }
    }

    fn setup() -> (Broker, Arc<Recorder>, CapabilityId) {
        let broker = Broker::new(Arc::new(MemoryAudit::default()));
        let shields = Arc::new(Recorder::default());
        broker.set_shields(shields.clone());
        let target = Target {
            hwnd: 7,
            pid: 1,
            image_path: "x.exe".into(),
            window_class: "X".into(),
        };
        let cap = broker
            .capabilities
            .mint(target, "X", GrantDuration::default())
            .id;
        (broker, shields, cap)
    }

    #[test]
    fn cover_once() {
        let (broker, shields, cap) = setup();
        broker.cover(7, cap);
        broker.cover(7, cap);
        assert_eq!(shields.take(), ["cover 7"]);
        assert!(broker.is_controlled(7));
        assert!(!broker.is_controlled(8));
    }

    #[test]
    fn pause_keeps_grants() {
        let (broker, shields, cap) = setup();
        broker.cover(7, cap);
        shields.take();

        assert!(broker.pause());
        assert!(!broker.pause());
        assert!(!broker.is_controlled(7));
        assert_eq!(broker.capabilities.len(), 1);
        assert!(broker.resume());
        assert!(!broker.resume());
        assert!(broker.is_controlled(7));
        assert_eq!(shields.take(), ["hide", "show"]);
    }

    #[test]
    fn abort_drops_everything() {
        let (broker, shields, cap) = setup();
        broker.cover(7, cap);
        broker.pause();
        shields.take();

        assert_eq!(broker.abort(), 1);
        assert!(!broker.is_paused());
        assert!(broker.capabilities.is_empty());
        assert!(broker.covered().is_empty());
        assert_eq!(shields.take(), ["clear"]);
    }

    #[test]
    fn setting_grants_end_with_abort_or_revoke() {
        let (broker, _, _) = setup();
        broker.settings.grant(SettingKind::Wallpaper);
        broker.settings.grant(SettingKind::DesktopIcons);
        assert!(broker.revoke_setting(SettingKind::Wallpaper));
        assert!(!broker.revoke_setting(SettingKind::Wallpaper));
        assert_eq!(broker.abort(), 2);
        assert!(broker.settings.list().is_empty());
    }

    #[test]
    fn revoke_one() {
        let (broker, shields, cap) = setup();
        broker.cover(7, cap);
        shields.take();
        assert!(broker.revoke(cap));
        assert!(!broker.revoke(cap));
        assert!(!broker.is_controlled(7));
        assert_eq!(shields.take(), ["uncover"]);
    }
}
