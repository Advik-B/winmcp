//! The DLL that WinMCP maps into a target process with a WH_CBT hook.
//!
//! It will hold the foreground hooks, the focus veto and the background
//! SetFocus. See "Background focus and foreground control" in the whitepaper.
//! For now it loads and does nothing.

use std::ffi::c_void;
use std::sync::atomic::AtomicBool;

use windows::Win32::Foundation::{HINSTANCE, TRUE};
use windows::core::BOOL;

/// The whitepaper's g_sessionActive. The broker flips it over IPC for the
/// length of one approved action. While it is false the app sees the truth.
pub static SESSION_ACTIVE: AtomicBool = AtomicBool::new(false);

// runs under the loader lock, keep it empty
#[unsafe(no_mangle)]
#[allow(non_snake_case)]
extern "system" fn DllMain(_dll: HINSTANCE, _reason: u32, _reserved: *mut c_void) -> BOOL {
    TRUE
}
