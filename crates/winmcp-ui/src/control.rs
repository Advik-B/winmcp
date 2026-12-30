//! The control window and the tray, kept in step with the broker. They read
//! the broker in-process on a timer: no IPC, and nothing for an app to fake.

use std::cell::RefCell;
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::time::Duration;

use slint::{ComponentHandle, ModelRc, SharedString, Timer, TimerMode, VecModel};
use winmcp_broker::Broker;
use winmcp_core::{CapabilityId, Outcome, SettingKind};

use crate::{ControlWindow, GrantRow, Tray, icon};

const AUDIT_LINES: usize = 20;

/// What a row on screen is a grant for.
#[derive(Clone, Copy)]
enum Grant {
    Window(CapabilityId),
    Setting(SettingKind),
}

/// The grants behind the rows on screen, so Revoke on row i revokes what
/// the person saw.
type Shown = Rc<RefCell<Vec<Grant>>>;

thread_local! {
    static SHOWN: Shown = Shown::default();
}

pub fn wire(broker: &Arc<Broker>, control: &ControlWindow, tray: &Tray) {
    let b = broker.clone();
    control.on_revoke(move |row| {
        let id = SHOWN.with(|s| s.borrow().get(row as usize).copied());
        match id {
            Some(Grant::Window(id)) => {
                b.revoke(id);
            }
            Some(Grant::Setting(kind)) => {
                b.revoke_setting(kind);
            }
            None => {}
        }
    });
    let b = broker.clone();
    control.on_pause(move || {
        b.pause();
    });
    let b = broker.clone();
    control.on_resume(move || {
        b.resume();
    });
    let b = broker.clone();
    control.on_stop_all(move || {
        b.abort();
    });

    let weak = control.as_weak();
    tray.on_open(move || {
        if let Some(c) = weak.upgrade() {
            let _ = c.show();
        }
    });
    let b = broker.clone();
    tray.on_pause(move || {
        b.pause();
    });
    let b = broker.clone();
    tray.on_resume(move || {
        b.resume();
    });
    let b = broker.clone();
    tray.on_stop_all(move || {
        b.abort();
    });
}

pub fn refresh_every(broker: Arc<Broker>, control: &ControlWindow, tray: &Tray) -> Timer {
    let control = control.as_weak();
    let tray = tray.as_weak();
    let timer = Timer::default();
    let mut last_paused = None;
    let mut tick = move || {
        let (Some(control), Some(tray)) = (control.upgrade(), tray.upgrade()) else {
            return;
        };
        let paused = broker.is_paused();
        let mut grants = broker.capabilities.list();
        grants.sort_by(|a, b| a.title.cmp(&b.title));
        let settings = broker.settings.list();
        SHOWN.with(|s| {
            *s.borrow_mut() = grants
                .iter()
                .map(|g| Grant::Window(g.id))
                .chain(settings.iter().map(|(k, _)| Grant::Setting(*k)))
                .collect()
        });
        let rows: Vec<GrantRow> = grants
            .iter()
            .map(|g| GrantRow {
                title: g.title.as_str().into(),
                image: g.target.image_path.display().to_string().into(),
                window: format!("{:#x}", g.target.hwnd as usize).into(),
            })
            .chain(settings.iter().map(|(k, _)| GrantRow {
                title: k.label().into(),
                image: "System setting".into(),
                window: SharedString::new(),
            }))
            .collect();
        let audit: Vec<SharedString> = broker
            .recent_audit(AUDIT_LINES)
            .iter()
            .rev()
            .map(|e| {
                let time = e.at.strftime("%H:%M:%S");
                match &e.outcome {
                    Outcome::Done => format!("{time}  {}", e.action),
                    Outcome::Refused(why) => format!("{time}  {} (refused: {why})", e.action),
                    Outcome::Failed(why) => format!("{time}  {} (failed: {why})", e.action),
                }
                .into()
            })
            .collect();

        // the tray counts apps, so setting grants stay out of it
        tray.set_controlled(grants.len() as i32);
        tray.set_paused(paused);
        if last_paused != Some(paused) {
            tray.set_picture(icon::tray(paused));
            last_paused = Some(paused);
        }
        control.set_paused(paused);
        control.set_kill_switch_ready(broker.kill_switch_ready.load(Ordering::SeqCst));
        control.set_grants(ModelRc::new(VecModel::from(rows)));
        control.set_audit(ModelRc::new(VecModel::from(audit)));
    };
    tick();
    timer.start(TimerMode::Repeated, Duration::from_millis(500), tick);
    timer
}
