//! The overlay and input shield over each controlled window.
//!
//! See "The overlay and input shield" in the whitepaper. Raw Win32 and
//! DirectComposition, not Slint, because the shields move on every WinEvent.

pub mod overlay;
pub mod tracking;
