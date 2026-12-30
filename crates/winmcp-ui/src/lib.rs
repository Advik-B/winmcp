//! The Control UI: approval prompts, grants, session controls and the audit
//! log viewer. It runs inside the broker process, so every prompt comes from
//! the code that holds the grants.

slint::include_modules!();

/// Opens the control window and blocks until it is closed.
pub fn run_control_window() -> Result<(), slint::PlatformError> {
    ControlWindow::new()?.run()
}
