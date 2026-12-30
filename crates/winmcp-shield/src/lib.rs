//! The overlay and input shield over each controlled window.
//!
//! See "The overlay and input shield" in the whitepaper. Raw Win32, not
//! Slint, because the shields move on every WinEvent. One thread owns every
//! shield window and the WinEvent hooks, and the broker talks to it through
//! [`ShieldService`], which never blocks.

mod overlay;
mod tracking;

pub use overlay::BANNER;

use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;
use std::sync::{Arc, Mutex, mpsc};

use windows::Win32::Foundation::{HINSTANCE, HWND, LPARAM, WPARAM};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Threading::GetCurrentThreadId;
use windows::Win32::UI::HiDpi::GetDpiForWindow;
use windows::Win32::UI::WindowsAndMessaging::{
    CHILDID_SELF, DestroyWindow, DispatchMessageW, EVENT_OBJECT_DESTROY, EVENT_OBJECT_REORDER,
    EVENT_SYSTEM_FOREGROUND, GetMessageW, IsIconic, IsWindow, IsWindowVisible, MSG, OBJID_WINDOW,
    PM_NOREMOVE, PeekMessageW, PostThreadMessageW, SW_HIDE, SWP_NOACTIVATE, SWP_NOSIZE,
    SWP_SHOWWINDOW, SetWindowPos, ShowWindow, WM_APP, WM_USER,
};
use winmcp_broker::Shields;
use winmcp_core::CapabilityId;

/// Commands are waiting in the queue.
const WM_COMMANDS: u32 = WM_APP;
/// An event came in while the state was busy, so look at every shield again.
const WM_RESYNC: u32 = WM_APP + 1;

enum Command {
    Cover(isize, CapabilityId),
    UncoverCap(CapabilityId),
    HideAll,
    ShowAll,
    Clear,
}

/// The broker's handle to the shield thread.
pub struct ShieldService {
    thread: u32,
    queue: Arc<Mutex<Vec<Command>>>,
    /// target to shield, kept by the thread, for tests and diagnostics
    windows: Arc<Mutex<HashMap<isize, isize>>>,
}

impl ShieldService {
    /// Starts the shield thread. `on_click` gets the target when the person
    /// clicks a shield, and `on_gone` gets it when the target window is
    /// destroyed. Both run on the shield thread and must not block.
    pub fn start(
        on_click: impl Fn(isize) + Send + 'static,
        on_gone: impl Fn(isize) + Send + 'static,
    ) -> std::io::Result<Arc<Self>> {
        let queue = Arc::new(Mutex::new(Vec::new()));
        let windows = Arc::new(Mutex::new(HashMap::new()));
        let (tx, rx) = mpsc::channel();
        let (q, w) = (queue.clone(), windows.clone());
        std::thread::Builder::new()
            .name("winmcp-shield".into())
            .spawn(move || run(q, w, Box::new(on_click), Box::new(on_gone), tx))?;
        let thread = rx
            .recv()
            .map_err(|_| std::io::Error::other("the shield thread died"))?;
        Ok(Arc::new(Self {
            thread,
            queue,
            windows,
        }))
    }

    /// The shield window over `target`, if there is one.
    pub fn shield_of(&self, target: isize) -> Option<isize> {
        self.windows.lock().unwrap().get(&target).copied()
    }

    fn send(&self, cmd: Command) {
        self.queue.lock().unwrap().push(cmd);
        let _ = unsafe { PostThreadMessageW(self.thread, WM_COMMANDS, WPARAM(0), LPARAM(0)) };
    }
}

impl Shields for ShieldService {
    fn cover(&self, hwnd: isize, cap: CapabilityId) {
        self.send(Command::Cover(hwnd, cap));
    }
    fn uncover_cap(&self, cap: CapabilityId) {
        self.send(Command::UncoverCap(cap));
    }
    fn hide_all(&self) {
        self.send(Command::HideAll);
    }
    fn show_all(&self) {
        self.send(Command::ShowAll);
    }
    fn clear(&self) {
        self.send(Command::Clear);
    }
}

struct Shield {
    window: HWND,
    cap: CapabilityId,
    /// What the last render was for, so a move does not redraw.
    drawn: (i32, i32, u32),
}

struct State {
    instance: HINSTANCE,
    shields: HashMap<isize, Shield>,
    paused: bool,
    on_click: Rc<dyn Fn(isize)>,
    on_gone: Rc<dyn Fn(isize)>,
    queue: Arc<Mutex<Vec<Command>>>,
    windows: Arc<Mutex<HashMap<isize, isize>>>,
}

thread_local! {
    static STATE: RefCell<Option<State>> = const { RefCell::new(None) };
}

fn run(
    queue: Arc<Mutex<Vec<Command>>>,
    windows: Arc<Mutex<HashMap<isize, isize>>>,
    on_click: Box<dyn Fn(isize) + Send>,
    on_gone: Box<dyn Fn(isize) + Send>,
    ready: mpsc::Sender<u32>,
) {
    let instance: HINSTANCE = unsafe { GetModuleHandleW(None) }
        .map(Into::into)
        .unwrap_or_default();
    overlay::register(instance);
    // PostThreadMessage needs a queue, and the first peek makes one
    let mut msg = MSG::default();
    let _ = unsafe { PeekMessageW(&mut msg, None, WM_USER, WM_USER, PM_NOREMOVE) };
    let _hooks = tracking::hook();
    STATE.with(|s| {
        *s.borrow_mut() = Some(State {
            instance,
            shields: HashMap::new(),
            paused: false,
            on_click: Rc::from(on_click as Box<dyn Fn(isize)>),
            on_gone: Rc::from(on_gone as Box<dyn Fn(isize)>),
            queue,
            windows,
        })
    });
    let _ = ready.send(unsafe { GetCurrentThreadId() });

    while unsafe { GetMessageW(&mut msg, None, 0, 0) }.as_bool() {
        match msg.message {
            WM_COMMANDS => with_state(State::drain),
            WM_RESYNC => with_state(State::sync_all),
            _ => unsafe {
                DispatchMessageW(&msg);
            },
        }
    }
}

/// Runs `f` on the state, then tells the broker about targets that went
/// away, after the borrow ends so the callback may call back in.
fn with_state(f: impl FnOnce(&mut State) -> Vec<isize>) {
    let (gone, on_gone) = STATE.with(|s| {
        let mut s = s.borrow_mut();
        let Some(state) = s.as_mut() else {
            return (Vec::new(), None);
        };
        (f(state), Some(state.on_gone.clone()))
    });
    if let Some(on_gone) = on_gone {
        for target in gone {
            on_gone(target);
        }
    }
}

/// From the shield window's procedure.
pub(crate) fn clicked(shield: isize) {
    let hit = STATE.with(|s| {
        let s = s.try_borrow().ok()?;
        let state = s.as_ref()?;
        let target = state
            .shields
            .iter()
            .find(|(_, sh)| sh.window.0 as isize == shield)
            .map(|(t, _)| *t)?;
        Some((target, state.on_click.clone()))
    });
    if let Some((target, on_click)) = hit {
        on_click(target);
    }
}

/// From the WinEvent hook.
pub(crate) fn event(event: u32, hwnd: isize, object: i32, child: i32) {
    let busy = STATE.with(|s| s.try_borrow_mut().is_err());
    if busy {
        // moving a shield can deliver an event right here; look again later
        let _ =
            unsafe { PostThreadMessageW(GetCurrentThreadId(), WM_RESYNC, WPARAM(0), LPARAM(0)) };
        return;
    }
    with_state(|state| {
        if event == EVENT_SYSTEM_FOREGROUND || event == EVENT_OBJECT_REORDER {
            return state.sync_all();
        }
        let is_window = object == OBJID_WINDOW.0 && child == CHILDID_SELF as i32;
        if !is_window || !state.shields.contains_key(&hwnd) {
            return Vec::new();
        }
        if event == EVENT_OBJECT_DESTROY {
            state.remove(hwnd);
            return vec![hwnd];
        }
        state.sync(hwnd)
    });
}

impl State {
    fn drain(&mut self) -> Vec<isize> {
        let cmds = std::mem::take(&mut *self.queue.lock().unwrap());
        let mut gone = Vec::new();
        for cmd in cmds {
            match cmd {
                Command::Cover(target, cap) => gone.extend(self.cover(target, cap)),
                Command::UncoverCap(cap) => {
                    let targets: Vec<_> = self
                        .shields
                        .iter()
                        .filter(|(_, s)| s.cap == cap)
                        .map(|(t, _)| *t)
                        .collect();
                    for t in targets {
                        self.remove(t);
                    }
                }
                Command::HideAll => {
                    self.paused = true;
                    for s in self.shields.values() {
                        unsafe {
                            let _ = ShowWindow(s.window, SW_HIDE);
                        }
                    }
                }
                Command::ShowAll => {
                    self.paused = false;
                    gone.extend(self.sync_all());
                }
                Command::Clear => {
                    let targets: Vec<_> = self.shields.keys().copied().collect();
                    for t in targets {
                        self.remove(t);
                    }
                }
            }
        }
        gone
    }

    fn cover(&mut self, target: isize, cap: CapabilityId) -> Vec<isize> {
        if let Some(s) = self.shields.get_mut(&target) {
            s.cap = cap;
        } else {
            let window = match overlay::create(self.instance) {
                Ok(w) => w,
                Err(e) => {
                    tracing::error!("could not create a shield: {e}");
                    return Vec::new();
                }
            };
            self.shields.insert(
                target,
                Shield {
                    window,
                    cap,
                    drawn: (0, 0, 0),
                },
            );
            self.windows
                .lock()
                .unwrap()
                .insert(target, window.0 as isize);
        }
        self.sync(target)
    }

    fn remove(&mut self, target: isize) {
        if let Some(s) = self.shields.remove(&target) {
            let _ = unsafe { DestroyWindow(s.window) };
        }
        self.windows.lock().unwrap().remove(&target);
    }

    fn sync_all(&mut self) -> Vec<isize> {
        let targets: Vec<_> = self.shields.keys().copied().collect();
        targets.into_iter().flat_map(|t| self.sync(t)).collect()
    }

    /// Puts the shield of `target` where it belongs: hidden, or on the
    /// target's frame and directly above it. Returns the target if it died.
    fn sync(&mut self, target: isize) -> Vec<isize> {
        let paused = self.paused;
        let Some(shield) = self.shields.get_mut(&target) else {
            return Vec::new();
        };
        let t = HWND(target as *mut _);
        if !unsafe { IsWindow(Some(t)) }.as_bool() {
            self.remove(target);
            return vec![target];
        }
        let shown = unsafe { IsWindowVisible(t).as_bool() && !IsIconic(t).as_bool() };
        let rect = winmcp_world::inventory::frame_bounds(t);
        let (Some(rect), true, false) = (rect, shown, paused) else {
            unsafe {
                let _ = ShowWindow(shield.window, SW_HIDE);
            }
            return Vec::new();
        };

        let dpi = unsafe { GetDpiForWindow(t) };
        let wanted = (rect.width, rect.height, dpi);
        if shield.drawn != wanted {
            match overlay::render(shield.window, rect, dpi) {
                Ok(()) => shield.drawn = wanted,
                Err(e) => tracing::warn!("could not draw the shield: {e}"),
            }
        }
        let after = tracking::insert_after(t, shield.window);
        let placed = unsafe {
            SetWindowPos(
                shield.window,
                Some(after),
                rect.x,
                rect.y,
                0,
                0,
                SWP_NOSIZE | SWP_NOACTIVATE | SWP_SHOWWINDOW,
            )
        };
        if let Err(e) = placed {
            tracing::warn!("could not place the shield: {e}");
        }
        Vec::new()
    }
}
