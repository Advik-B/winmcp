//! What the broker calls out to: the approval prompt and the shields. They
//! are traits so that the broker needs neither Slint nor the shield's Win32
//! code, and so tests can stand in for them.

use tokio::sync::oneshot;
use winmcp_core::{CapabilityId, SettingKind, WindowInfo};

/// What a prompt asks about.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Subject {
    /// The window as the server resolved it just now, not as Claude named it.
    Window(WindowInfo),
    /// A system setting, such as the wallpaper.
    Setting(SettingKind),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ApprovalRequest {
    pub subject: Subject,
    /// What Claude wants to do, in words for the person.
    pub action: String,
    /// True when Allow also covers later actions on the same subject, false
    /// when it covers this one only.
    pub lasting: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Decision {
    Allow,
    Deny,
}

pub trait Approver: Send + Sync {
    /// Shows the prompt. Dropping the sender counts as Deny.
    fn ask(&self, req: ApprovalRequest) -> oneshot::Receiver<Decision>;
}

/// The overlay over each controlled window. Every call must return at once:
/// the Esc handoff calls these from its hook thread.
pub trait Shields: Send + Sync {
    fn cover(&self, hwnd: isize, cap: CapabilityId);
    fn uncover_cap(&self, cap: CapabilityId);
    fn hide_all(&self);
    fn show_all(&self);
    fn clear(&self);
}

/// For a server with no UI: nobody can approve, so nothing is allowed.
pub struct DenyAll;

impl Approver for DenyAll {
    fn ask(&self, _req: ApprovalRequest) -> oneshot::Receiver<Decision> {
        let (tx, rx) = oneshot::channel();
        let _ = tx.send(Decision::Deny);
        rx
    }
}

pub struct NoShields;

impl Shields for NoShields {
    fn cover(&self, _hwnd: isize, _cap: CapabilityId) {}
    fn uncover_cap(&self, _cap: CapabilityId) {}
    fn hide_all(&self) {}
    fn show_all(&self) {}
    fn clear(&self) {}
}
