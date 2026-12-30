//! The COM object model of apps that expose one. For now that is the shell:
//! the desktop icons and Explorer windows. Office has no adapter yet, because
//! it cannot be tested here.

pub mod desktop;
pub mod dispatch;
mod shell;

pub(crate) use shell::parsing_name;

use windows::Win32::Foundation::HWND;
use windows::Win32::System::Com::{COINIT_MULTITHREADED, CoInitializeEx};
use winmcp_core::{Element, WindowInfo};

#[derive(Debug, thiserror::Error)]
pub enum ComError {
    #[error("the shell did not answer: {0}")]
    Shell(String),
    #[error("the shell does not know this window")]
    NotFound,
    #[error("{0} is no longer on the desktop. Call `desktop` again")]
    Gone(String),
}

/// Joins the calling thread to the COM MTA. S_FALSE (already in) is fine.
pub(crate) fn join_mta() {
    let _ = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) };
}

/// The COM elements of `window`, numbered `c1…`, or None when no adapter
/// knows its class.
pub fn com_map(hwnd: HWND, window: &WindowInfo) -> Option<Result<Vec<Element>, ComError>> {
    let kind = shell::kind(&window.class)?;
    join_mta();
    Some(shell::items(hwnd, kind).map(|mut items| {
        for (i, el) in items.iter_mut().enumerate() {
            el.id = format!("c{}", i + 1);
        }
        items
    }))
}

/// Whether an adapter knows windows of this class.
pub fn has_adapter(class: &str) -> bool {
    shell::kind(class).is_some()
}
