//! The world model: a live, structured model of the desktop.
//!
//! See "A world model, not a screen scraper" in the whitepaper. Each module is
//! one sense. They are empty until the tier-1 UIA work starts.

pub mod com;
pub mod frame;
pub mod inventory;
pub mod scene;
pub mod uia;
pub mod vision;
