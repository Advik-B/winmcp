//! Types that the WinMCP components share.
//!
//! The design behind them is in `whitepaper.md`.

mod audit;
mod capability;
mod capture;
mod window;

pub use audit::{AuditEntry, Outcome};
pub use capability::{Capability, CapabilityId, Target};
pub use capture::{CaptureMode, Element, ElementMap, FrameInfo, Rect, Source};
pub use window::WindowInfo;
