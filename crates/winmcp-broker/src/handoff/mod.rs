//! The Esc handoff and the kill switch, on their own thread. See "The Esc
//! handoff" in the whitepaper: a blocked UIA call or a stuck hook elsewhere
//! must never stop the person from taking the machine back.
//!
//! Esc is taken from the keyboard only while a controlled window is in
//! front, so the person can still leave fullscreen in their video. The
//! always-on kill switch is Win+Shift+Esc, registered as a hotkey.

mod esc;

use std::cell::RefCell;
use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::sync::mpsc;
use std::time::Instant;

use windows::Win32::Foundation::{LPARAM, LRESULT, WPARAM};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::Input::KeyboardAndMouse::{
    GetAsyncKeyState, MOD_NOREPEAT, MOD_SHIFT, MOD_WIN, RegisterHotKey, VK_CONTROL, VK_ESCAPE,
    VK_LWIN, VK_MENU, VK_RWIN,
};
use windows::Win32::UI::WindowsAndMessaging::{
    CallNextHookEx, DispatchMessageW, GA_ROOT, GA_ROOTOWNER, GetAncestor, GetForegroundWindow,
    GetMessageW, HC_ACTION, KBDLLHOOKSTRUCT, MSG, SetWindowsHookExW, WH_KEYBOARD_LL, WM_HOTKEY,
    WM_KEYDOWN, WM_KEYUP, WM_SYSKEYDOWN, WM_SYSKEYUP,
};

pub use esc::{DOUBLE_TAP, EscTracker, HOLD, Verdict};

use crate::Broker;

const KILL_SWITCH_ID: i32 = 1;

thread_local! {
    // the hook callback runs on the thread that installed it, and only there
    static STATE: RefCell<Option<(Arc<Broker>, EscTracker)>> = const { RefCell::new(None) };
}

/// Starts the handoff thread. It runs until the process exits.
///
/// Returns once the hook and the hotkey are in place. If another app holds
/// Win+Shift+Esc, Esc still works and `Broker::kill_switch_ready` is false.
pub fn start(broker: Arc<Broker>) -> std::io::Result<()> {
    let (tx, rx) = mpsc::channel();
    std::thread::Builder::new()
        .name("winmcp-handoff".into())
        .spawn(move || run(broker, tx))?;
    rx.recv()
        .map_err(|_| std::io::Error::other("the handoff thread died"))?
}

fn run(broker: Arc<Broker>, ready: mpsc::Sender<std::io::Result<()>>) {
    let hotkey = unsafe {
        RegisterHotKey(
            None,
            KILL_SWITCH_ID,
            MOD_WIN | MOD_SHIFT | MOD_NOREPEAT,
            VK_ESCAPE.0 as u32,
        )
    };
    match &hotkey {
        Ok(()) => broker.kill_switch_ready.store(true, Ordering::SeqCst),
        Err(e) => tracing::warn!("Win+Shift+Esc is taken, the kill switch is off: {e}"),
    }

    STATE.with(|s| *s.borrow_mut() = Some((broker.clone(), EscTracker::default())));
    let hook = unsafe {
        let module = GetModuleHandleW(None).ok().map(Into::into);
        SetWindowsHookExW(WH_KEYBOARD_LL, Some(keyboard), module, 0)
    };
    if let Err(e) = hook {
        let _ = ready.send(Err(std::io::Error::other(format!(
            "could not hook the keyboard for Esc: {e}"
        ))));
        return;
    }
    let _ = ready.send(Ok(()));

    let mut msg = MSG::default();
    while unsafe { GetMessageW(&mut msg, None, 0, 0) }.as_bool() {
        if msg.message == WM_HOTKEY && msg.wParam.0 == KILL_SWITCH_ID as usize {
            broker.abort();
        }
        unsafe { DispatchMessageW(&msg) };
    }
}

unsafe extern "system" fn keyboard(code: i32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    if code == HC_ACTION as i32 {
        // SAFETY: for WH_KEYBOARD_LL with HC_ACTION, lparam points at a KBDLLHOOKSTRUCT
        let key = unsafe { &*(lparam.0 as *const KBDLLHOOKSTRUCT) };
        if key.vkCode == VK_ESCAPE.0 as u32 && on_esc(wparam.0 as u32) != Verdict::Pass {
            return LRESULT(1);
        }
    }
    unsafe { CallNextHookEx(None, code, wparam, lparam) }
}

/// Windows drops a low-level hook that is slow, so this must stay quick:
/// pause and abort only flip state and post to the shield thread.
fn on_esc(message: u32) -> Verdict {
    STATE.with(|s| {
        let mut s = s.borrow_mut();
        let Some((broker, tracker)) = s.as_mut() else {
            return Verdict::Pass;
        };
        let verdict = match message {
            WM_KEYDOWN | WM_SYSKEYDOWN => tracker.key_down(
                Instant::now(),
                front_is_controlled(broker),
                modifiers_down(),
            ),
            WM_KEYUP | WM_SYSKEYUP => tracker.key_up(),
            _ => Verdict::Pass,
        };
        match verdict {
            Verdict::Pause => {
                broker.pause();
            }
            Verdict::Abort => {
                broker.abort();
            }
            Verdict::Pass | Verdict::Swallow => {}
        }
        verdict
    })
}

fn front_is_controlled(broker: &Broker) -> bool {
    unsafe {
        let front = GetForegroundWindow();
        if front.0.is_null() {
            return false;
        }
        // a dialog in front counts when the window that owns it is controlled
        [
            GetAncestor(front, GA_ROOT),
            GetAncestor(front, GA_ROOTOWNER),
        ]
        .iter()
        .any(|h| broker.is_controlled(h.0 as isize))
    }
}

fn modifiers_down() -> bool {
    [VK_CONTROL, VK_MENU, VK_LWIN, VK_RWIN]
        .iter()
        .any(|vk| unsafe { GetAsyncKeyState(vk.0 as i32) } < 0)
}
