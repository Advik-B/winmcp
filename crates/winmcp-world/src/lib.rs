//! The world model: a live, structured model of the desktop.
//!
//! See "A world model, not a screen scraper" in the whitepaper. Each module is
//! one sense. `frame` is not a sense of its own: it is how Claude sees pixels,
//! and later the input to the vision map.

pub mod com;
pub mod frame;
pub mod inventory;
pub mod scene;
pub mod uia;
pub mod vision;
