//! The world model: a live, structured model of the desktop.
//!
//! See "A world model, not a screen scraper" in the whitepaper. Each module is
//! one sense. `frame` is not a sense of its own: it is how Claude sees pixels,
//! and the input to the vision map. `map` joins the senses into one element
//! map.

pub mod com;
pub mod frame;
pub mod history;
pub mod inventory;
pub mod map;
pub mod scene;
pub mod uia;
pub mod vision;
