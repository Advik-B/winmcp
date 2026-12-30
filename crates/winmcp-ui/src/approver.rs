//! The approval prompt. The MCP thread asks, the prompt opens on the Slint
//! event loop, and the person's answer goes back over a oneshot.

use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::time::Duration;

use slint::{CloseRequestResponse, ComponentHandle, Timer, TimerMode};
use tokio::sync::oneshot;
use winmcp_broker::{ApprovalRequest, Approver, Decision, PROMPT_TIMEOUT, Subject};

use crate::ApprovalPrompt;

/// Shows prompts through the Slint event loop. Usable from any thread.
pub struct SlintApprover;

thread_local! {
    // open prompts, kept alive until answered; dropping one closes it
    static OPEN: RefCell<Vec<(u64, ApprovalPrompt, Timer)>> = const { RefCell::new(Vec::new()) };
    static NEXT: Cell<u64> = const { Cell::new(0) };
}

impl Approver for SlintApprover {
    fn ask(&self, req: ApprovalRequest) -> oneshot::Receiver<Decision> {
        let (tx, rx) = oneshot::channel();
        let shown = slint::invoke_from_event_loop(move || {
            if let Err(e) = open(req, tx) {
                tracing::error!("could not open the approval prompt: {e}");
            }
        });
        if let Err(e) = shown {
            // the sender went with the closure, so the receiver reads Deny
            tracing::error!("no event loop for the approval prompt: {e}");
        }
        rx
    }
}

/// What Allow covers, in words for the person.
fn scope(req: &ApprovalRequest) -> String {
    const UNTIL: &str = "until WinMCP stops, you revoke it, or you press Win+Shift+Esc";
    match (&req.subject, req.lasting) {
        (Subject::Window(_), _) => format!(
            "Claude can act on everything inside this window, including its other tabs. \
             Other windows of the same app ask again. The grant lasts {UNTIL}."
        ),
        (Subject::Setting(kind), true) => format!(
            "Later changes to {} do not ask again {UNTIL}. You can undo each change.",
            kind.label().to_lowercase()
        ),
        (Subject::Setting(_), false) => {
            "This allows this change only. The next one asks again. You can undo it.".into()
        }
    }
}

fn open(req: ApprovalRequest, tx: oneshot::Sender<Decision>) -> Result<(), slint::PlatformError> {
    let prompt = ApprovalPrompt::new()?;
    match &req.subject {
        Subject::Window(w) => {
            prompt.set_window_title(w.title.as_str().into());
            prompt.set_image(w.image_path.display().to_string().into());
            prompt.set_pid(w.pid.to_string().into());
            prompt.set_class(w.class.as_str().into());
        }
        Subject::Setting(kind) => {
            prompt.set_setting(true);
            prompt.set_window_title(kind.label().into());
        }
    }
    prompt.set_scope(scope(&req).into());
    prompt.set_action(req.action.as_str().into());
    prompt.set_seconds_left(PROMPT_TIMEOUT.as_secs() as i32);

    let id = NEXT.with(|n| n.replace(n.get() + 1));
    let answer = Rc::new(RefCell::new(Some(tx)));
    let decide = {
        let weak = prompt.as_weak();
        let answer = answer.clone();
        move |d: Decision| {
            if let Some(tx) = answer.borrow_mut().take() {
                let _ = tx.send(d);
            }
            if let Some(p) = weak.upgrade() {
                let _ = p.hide();
            }
            // drop it later: this may run inside one of its own callbacks
            slint::Timer::single_shot(Duration::ZERO, move || {
                OPEN.with(|o| o.borrow_mut().retain(|(i, _, _)| *i != id));
            });
        }
    };
    let d = decide.clone();
    prompt.on_allow(move || d(Decision::Allow));
    let d = decide.clone();
    prompt.on_deny(move || d(Decision::Deny));
    let d = decide.clone();
    prompt.window().on_close_requested(move || {
        d(Decision::Deny);
        CloseRequestResponse::HideWindow
    });

    let countdown = Timer::default();
    let weak = prompt.as_weak();
    countdown.start(TimerMode::Repeated, Duration::from_secs(1), move || {
        let Some(p) = weak.upgrade() else { return };
        let left = p.get_seconds_left() - 1;
        p.set_seconds_left(left.max(0));
        if left <= 0 {
            decide(Decision::Deny);
        }
    });

    prompt.show()?;
    OPEN.with(|o| o.borrow_mut().push((id, prompt, countdown)));
    Ok(())
}
