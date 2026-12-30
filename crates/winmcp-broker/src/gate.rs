//! The permission gate: the first action on a window asks the person, and
//! later ones reuse the grant. See "Permission and trust model" in the
//! whitepaper.

use std::time::Duration;

use winmcp_core::{Capability, Outcome, SettingKind, Target, WindowInfo};

use crate::{ApprovalRequest, Broker, Decision, GrantDuration, SettingConsent, Subject};

/// An unanswered prompt counts as Deny after this.
pub const PROMPT_TIMEOUT: Duration = Duration::from_secs(60);

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum Refusal {
    #[error("the person paused WinMCP. Wait until they resume it")]
    Paused,
    #[error("the person did not allow this")]
    Denied,
    #[error("the person did not answer the prompt within {0:?}")]
    TimedOut(Duration),
    #[error("{0} has no valid window id")]
    BadWindow(String),
    #[error("the grant no longer matches the window: {0}")]
    Invalid(#[from] crate::Denied),
}

impl Broker {
    /// A live grant to act on `window`, asking the person if there is none.
    ///
    /// `owners` is the owner chain of `window`, nearest first. A grant on an
    /// owner in the same process covers the window too, so a Save dialog of
    /// a granted app needs no new prompt.
    pub async fn authorize(
        &self,
        window: &WindowInfo,
        owners: &[WindowInfo],
        action: &str,
    ) -> Result<Capability, Refusal> {
        self.authorize_within(window, owners, action, PROMPT_TIMEOUT)
            .await
    }

    pub(crate) async fn authorize_within(
        &self,
        window: &WindowInfo,
        owners: &[WindowInfo],
        action: &str,
        timeout: Duration,
    ) -> Result<Capability, Refusal> {
        if self.is_paused() {
            return Err(Refusal::Paused);
        }
        let target = window
            .target()
            .ok_or_else(|| Refusal::BadWindow(window.id.clone()))?;
        if let Some(cap) = self.existing(&target, window, owners)? {
            return Ok(cap);
        }

        // one prompt at a time. Whoever waited may find the grant made.
        let _prompt = self.prompt_lock.lock().await;
        if let Some(cap) = self.existing(&target, window, owners)? {
            return Ok(cap);
        }

        let asked = self.approver().ask(ApprovalRequest {
            subject: Subject::Window(window.clone()),
            action: action.into(),
            lasting: true,
        });
        let refusal = match tokio::time::timeout(timeout, asked).await {
            Ok(Ok(Decision::Allow)) => {
                // Esc while the prompt was open wins over the click
                if self.is_paused() {
                    return Err(Refusal::Paused);
                }
                let cap =
                    self.capabilities
                        .mint(target, window.title.clone(), GrantDuration::default());
                self.record(
                    Some(cap.id),
                    format!("grant {} ({})", window.id, window.title),
                    Outcome::Done,
                );
                return Ok(cap);
            }
            Ok(Ok(Decision::Deny)) | Ok(Err(_)) => Refusal::Denied,
            Err(_) => Refusal::TimedOut(timeout),
        };
        self.record(
            None,
            format!("grant {} ({})", window.id, window.title),
            Outcome::Refused(refusal.to_string()),
        );
        Err(refusal)
    }

    /// Leave to change a system setting, asking the person unless they
    /// granted this kind already this session. `what` says what this change
    /// does, in words for the person.
    pub async fn authorize_setting(&self, kind: SettingKind, what: &str) -> Result<(), Refusal> {
        self.authorize_setting_within(kind, what, PROMPT_TIMEOUT)
            .await
    }

    pub(crate) async fn authorize_setting_within(
        &self,
        kind: SettingKind,
        what: &str,
        timeout: Duration,
    ) -> Result<(), Refusal> {
        if self.is_paused() {
            return Err(Refusal::Paused);
        }
        let lasting = self.setting_consent() == SettingConsent::Session;
        if lasting && self.settings.has(kind) {
            return Ok(());
        }
        let _prompt = self.prompt_lock.lock().await;
        if lasting && self.settings.has(kind) {
            return Ok(());
        }

        let asked = self.approver().ask(ApprovalRequest {
            subject: Subject::Setting(kind),
            action: what.into(),
            lasting,
        });
        let action = if lasting {
            format!("grant setting {}", kind.label())
        } else {
            format!("allow setting {}: {what}", kind.label())
        };
        let refusal = match tokio::time::timeout(timeout, asked).await {
            Ok(Ok(Decision::Allow)) => {
                if self.is_paused() {
                    return Err(Refusal::Paused);
                }
                if lasting {
                    self.settings.grant(kind);
                }
                self.record(None, action, Outcome::Done);
                return Ok(());
            }
            Ok(Ok(Decision::Deny)) | Ok(Err(_)) => Refusal::Denied,
            Err(_) => Refusal::TimedOut(timeout),
        };
        self.record(None, action, Outcome::Refused(refusal.to_string()));
        Err(refusal)
    }

    fn existing(
        &self,
        target: &Target,
        window: &WindowInfo,
        owners: &[WindowInfo],
    ) -> Result<Option<Capability>, Refusal> {
        if let Some(cap) = self.capabilities.find(target) {
            return Ok(Some(self.capabilities.validate(cap.id, target)?));
        }
        for owner in owners.iter().filter(|o| o.pid == window.pid) {
            let Some(owner_target) = owner.target() else {
                continue;
            };
            if let Some(cap) = self.capabilities.find(&owner_target) {
                return Ok(Some(self.capabilities.validate(cap.id, &owner_target)?));
            }
        }
        Ok(None)
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;
    use std::sync::atomic::{AtomicUsize, Ordering};

    use tokio::sync::oneshot;
    use winmcp_core::Rect;

    use super::*;
    use crate::{Approver, MemoryAudit};

    /// Answers every prompt the same way, or never, and counts them.
    struct Fake {
        answer: Option<Decision>,
        asked: AtomicUsize,
        // keeps unanswered senders alive so the prompt hangs
        pending: std::sync::Mutex<Vec<oneshot::Sender<Decision>>>,
    }

    impl Fake {
        fn new(answer: Option<Decision>) -> Arc<Self> {
            Arc::new(Self {
                answer,
                asked: AtomicUsize::new(0),
                pending: Default::default(),
            })
        }
    }

    impl Approver for Fake {
        fn ask(&self, _req: ApprovalRequest) -> oneshot::Receiver<Decision> {
            self.asked.fetch_add(1, Ordering::SeqCst);
            let (tx, rx) = oneshot::channel();
            match self.answer {
                Some(d) => {
                    let _ = tx.send(d);
                }
                None => self.pending.lock().unwrap().push(tx),
            }
            rx
        }
    }

    fn window(id: &str, pid: u32, class: &str) -> WindowInfo {
        WindowInfo {
            id: id.into(),
            pid,
            image_path: "app.exe".into(),
            class: class.into(),
            title: format!("{class} window"),
            rect: Rect {
                x: 0,
                y: 0,
                width: 10,
                height: 10,
            },
            z: 0,
            dpi: 96,
            minimized: false,
        }
    }

    fn broker(fake: &Arc<Fake>) -> (Arc<Broker>, Arc<MemoryAudit>) {
        let audit = Arc::new(MemoryAudit::default());
        let broker = Arc::new(Broker::new(audit.clone()));
        broker.set_approver(fake.clone());
        (broker, audit)
    }

    #[tokio::test]
    async fn allow_once_then_reuse() {
        let fake = Fake::new(Some(Decision::Allow));
        let (broker, audit) = broker(&fake);
        let w = window("0x10", 1, "Notepad");

        let a = broker.authorize(&w, &[], "type").await.unwrap();
        let b = broker.authorize(&w, &[], "type").await.unwrap();
        assert_eq!(a.id, b.id);
        assert_eq!(a.expires_at, None);
        assert_eq!(fake.asked.load(Ordering::SeqCst), 1);
        assert_eq!(audit.entries()[0].capability, Some(a.id));
    }

    #[tokio::test]
    async fn another_window_of_the_same_app_asks_again() {
        let fake = Fake::new(Some(Decision::Allow));
        let (broker, _) = broker(&fake);
        let a = broker
            .authorize(&window("0x10", 1, "Chrome_WidgetWin_1"), &[], "x")
            .await
            .unwrap();
        let b = broker
            .authorize(&window("0x20", 1, "Chrome_WidgetWin_1"), &[], "x")
            .await
            .unwrap();
        assert_ne!(a.id, b.id);
        assert_eq!(fake.asked.load(Ordering::SeqCst), 2);
    }

    #[tokio::test]
    async fn deny_is_refused_and_audited() {
        let fake = Fake::new(Some(Decision::Deny));
        let (broker, audit) = broker(&fake);
        let err = broker
            .authorize(&window("0x10", 1, "X"), &[], "x")
            .await
            .unwrap_err();
        assert_eq!(err, Refusal::Denied);
        assert!(broker.capabilities.is_empty());
        assert!(matches!(audit.entries()[0].outcome, Outcome::Refused(_)));
    }

    #[tokio::test]
    async fn no_answer_times_out() {
        let fake = Fake::new(None);
        let (broker, _) = broker(&fake);
        let err = broker
            .authorize_within(&window("0x10", 1, "X"), &[], "x", Duration::from_millis(20))
            .await
            .unwrap_err();
        assert_eq!(err, Refusal::TimedOut(Duration::from_millis(20)));
    }

    #[tokio::test]
    async fn owner_grant_covers_its_dialog() {
        let fake = Fake::new(Some(Decision::Allow));
        let (broker, _) = broker(&fake);
        let main = window("0x10", 1, "Notepad");
        let dialog = window("0x30", 1, "#32770");
        let foreign_dialog = window("0x40", 2, "#32770");

        let cap = broker.authorize(&main, &[], "x").await.unwrap();
        let same = broker
            .authorize(&dialog, std::slice::from_ref(&main), "x")
            .await
            .unwrap();
        assert_eq!(same.id, cap.id);
        // another process owning nothing of ours gets its own prompt
        broker
            .authorize(&foreign_dialog, std::slice::from_ref(&main), "x")
            .await
            .unwrap();
        assert_eq!(fake.asked.load(Ordering::SeqCst), 2);
    }

    #[tokio::test]
    async fn paused_refuses_without_asking() {
        let fake = Fake::new(Some(Decision::Allow));
        let (broker, _) = broker(&fake);
        broker.pause();
        let err = broker
            .authorize(&window("0x10", 1, "X"), &[], "x")
            .await
            .unwrap_err();
        assert_eq!(err, Refusal::Paused);
        assert_eq!(fake.asked.load(Ordering::SeqCst), 0);
    }

    #[tokio::test]
    async fn a_setting_asks_once_per_kind() {
        let fake = Fake::new(Some(Decision::Allow));
        let (broker, audit) = broker(&fake);
        let icons = SettingKind::DesktopIcons;
        broker.authorize_setting(icons, "move 1").await.unwrap();
        broker.authorize_setting(icons, "move 2").await.unwrap();
        assert_eq!(fake.asked.load(Ordering::SeqCst), 1);
        broker
            .authorize_setting(SettingKind::Wallpaper, "set")
            .await
            .unwrap();
        assert_eq!(fake.asked.load(Ordering::SeqCst), 2);
        assert!(broker.capabilities.is_empty());
        assert_eq!(audit.entries()[0].action, "grant setting Desktop icons");
    }

    #[tokio::test]
    async fn each_change_asks_every_time() {
        let fake = Fake::new(Some(Decision::Allow));
        let (broker, _) = broker(&fake);
        broker.set_setting_consent(SettingConsent::EachChange);
        for _ in 0..3 {
            broker
                .authorize_setting(SettingKind::Wallpaper, "set")
                .await
                .unwrap();
        }
        assert_eq!(fake.asked.load(Ordering::SeqCst), 3);
        assert!(broker.settings.list().is_empty());
    }

    #[tokio::test]
    async fn a_denied_setting_is_refused_and_audited() {
        let fake = Fake::new(Some(Decision::Deny));
        let (broker, audit) = broker(&fake);
        let err = broker
            .authorize_setting(SettingKind::Wallpaper, "set")
            .await
            .unwrap_err();
        assert_eq!(err, Refusal::Denied);
        assert!(!broker.settings.has(SettingKind::Wallpaper));
        assert!(matches!(audit.entries()[0].outcome, Outcome::Refused(_)));
    }

    #[tokio::test]
    async fn a_paused_setting_refuses_without_asking() {
        let fake = Fake::new(Some(Decision::Allow));
        let (broker, _) = broker(&fake);
        broker.pause();
        let err = broker
            .authorize_setting(SettingKind::Wallpaper, "set")
            .await
            .unwrap_err();
        assert_eq!(err, Refusal::Paused);
        assert_eq!(fake.asked.load(Ordering::SeqCst), 0);
    }

    #[tokio::test]
    async fn an_unanswered_setting_times_out() {
        let fake = Fake::new(None);
        let (broker, _) = broker(&fake);
        let err = broker
            .authorize_setting_within(SettingKind::Wallpaper, "set", Duration::from_millis(20))
            .await
            .unwrap_err();
        assert_eq!(err, Refusal::TimedOut(Duration::from_millis(20)));
    }

    #[tokio::test]
    async fn concurrent_calls_share_one_prompt() {
        let fake = Fake::new(Some(Decision::Allow));
        let (broker, _) = broker(&fake);
        let w = window("0x10", 1, "X");
        let (a, b) = tokio::join!(
            broker.authorize(&w, &[], "x"),
            broker.authorize(&w, &[], "x")
        );
        assert_eq!(a.unwrap().id, b.unwrap().id);
        assert_eq!(fake.asked.load(Ordering::SeqCst), 1);
    }
}
