//! The Control UI: the tray icon, the control window and the approval
//! prompts. It runs inside the broker process, so every prompt comes from
//! the code that holds the grants.
//!
//! Everything here lives on the Slint event loop, which must run on the main
//! thread. Other threads reach it through [`SlintApprover`].

mod approver;
mod control;
mod icon;

use std::sync::Arc;

use winmcp_broker::Broker;

pub use approver::SlintApprover;

slint::include_modules!();

/// The tray and the control window. Keep it alive while the event loop
/// runs: dropping it removes the tray icon.
pub struct Ui {
    _tray: Tray,
    _control: ControlWindow,
    _refresh: slint::Timer,
}

/// Creates the tray icon and a hidden control window that follow `broker`.
/// Call it on the main thread, before the event loop runs.
pub fn start(broker: Arc<Broker>) -> Result<Ui, slint::PlatformError> {
    let control = ControlWindow::new()?;
    let tray = Tray::new()?;
    tray.set_picture(icon::tray(false));
    control::wire(&broker, &control, &tray);
    let refresh = control::refresh_every(broker, &control, &tray);
    Ok(Ui {
        _tray: tray,
        _control: control,
        _refresh: refresh,
    })
}

/// Opens the control window over `broker` and blocks until it is closed.
pub fn run_control_window(broker: Arc<Broker>) -> Result<(), slint::PlatformError> {
    let control = ControlWindow::new()?;
    let tray = Tray::new()?;
    tray.set_picture(icon::tray(false));
    control::wire(&broker, &control, &tray);
    let _refresh = control::refresh_every(broker, &control, &tray);
    control.run()
}

/// Runs the Slint event loop on this thread until [`quit`]. It keeps running
/// with no window open, because the tray is the UI.
pub fn run_until_quit() -> Result<(), slint::PlatformError> {
    slint::run_event_loop_until_quit()
}

/// Ends [`run_until_quit`]. Callable from any thread.
pub fn quit() {
    let _ = slint::quit_event_loop();
}
