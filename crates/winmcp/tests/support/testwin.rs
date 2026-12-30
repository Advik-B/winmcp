//! Plain Win32 windows that the foreground tests own, so they never touch
//! the person's own windows.

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::mpsc;
use std::thread::JoinHandle;

use windows::Win32::Foundation::{COLORREF, HWND, LPARAM, LRESULT, WPARAM};
use windows::Win32::Graphics::Gdi::{CreateSolidBrush, UpdateWindow};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::Input::KeyboardAndMouse::{
    INPUT, INPUT_0, INPUT_KEYBOARD, KEYBD_EVENT_FLAGS, KEYBDINPUT, KEYEVENTF_KEYUP, SendInput,
    VIRTUAL_KEY, VK_MENU,
};
use windows::Win32::UI::WindowsAndMessaging::{
    BM_GETCHECK, BN_CLICKED, BS_AUTOCHECKBOX, BS_PUSHBUTTON, CreateWindowExW, DefWindowProcW,
    DispatchMessageW, GetMessageW, GetWindowTextW, HMENU, HWND_TOP, MSG, PostMessageW,
    PostQuitMessage, RegisterClassW, SW_MINIMIZE, SW_RESTORE, SW_SHOWNOACTIVATE, SWP_NOACTIVATE,
    SWP_NOMOVE, SWP_NOSIZE, SWP_NOZORDER, SendMessageW, SetForegroundWindow, SetWindowPos,
    ShowWindow, TranslateMessage, WINDOW_STYLE, WM_CLOSE, WM_COMMAND, WM_DESTROY, WNDCLASSW,
    WS_BORDER, WS_CHILD, WS_OVERLAPPEDWINDOW, WS_VISIBLE,
};
use windows::core::{HSTRING, PCWSTR, w};

pub const MAGENTA: [u8; 3] = [255, 0, 255];
pub const GREEN: [u8; 3] = [0, 160, 0];

const BUTTON_ID: usize = 101;

/// Presses of any test window's button in this process.
pub static CLICKS: AtomicUsize = AtomicUsize::new(0);

/// Which controls a test window gets.
#[derive(Default, Clone, Copy)]
pub struct Controls {
    /// A push button labelled "Press me".
    pub button: bool,
    /// A check box labelled "Tick me".
    pub checkbox: bool,
    /// An empty edit field.
    pub edit: bool,
}

impl Controls {
    pub const NONE: Self = Self {
        button: false,
        checkbox: false,
        edit: false,
    };
    pub const ALL: Self = Self {
        button: true,
        checkbox: true,
        edit: true,
    };
}

/// A top-level window filled with one colour, with its own message pump. It
/// closes on drop.
pub struct TestWindow {
    pub hwnd: isize,
    pub checkbox: isize,
    pub edit: isize,
    pump: Option<JoinHandle<()>>,
}

impl TestWindow {
    /// Opens the window without activating it, so the person's foreground
    /// window keeps focus.
    pub fn open(title: &str, rgb: [u8; 3], controls: Controls) -> Self {
        let title = HSTRING::from(title);
        let (tx, rx) = mpsc::channel();
        let pump = std::thread::spawn(move || unsafe {
            let made = create(&title, rgb, controls);
            tx.send(made).unwrap();
            let mut msg = MSG::default();
            while GetMessageW(&mut msg, None, 0, 0).as_bool() {
                let _ = TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
        });
        let (hwnd, checkbox, edit) = rx.recv().expect("the test window thread died");
        Self {
            hwnd,
            checkbox,
            edit,
            pump: Some(pump),
        }
    }

    pub fn id(&self) -> String {
        format!("{:#x}", self.hwnd as usize)
    }

    pub fn handle(&self) -> HWND {
        HWND(self.hwnd as *mut _)
    }

    /// Puts the window in front of the other normal windows, without
    /// activating it.
    pub fn raise(&self) {
        unsafe {
            SetWindowPos(
                self.handle(),
                Some(HWND_TOP),
                0,
                0,
                0,
                0,
                SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
            )
        }
        .expect("SetWindowPos failed");
    }

    pub fn move_to(&self, x: i32, y: i32) {
        unsafe {
            SetWindowPos(
                self.handle(),
                None,
                x,
                y,
                0,
                0,
                SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE,
            )
        }
        .expect("SetWindowPos failed");
    }

    pub fn minimize(&self) {
        let _ = unsafe { ShowWindow(self.handle(), SW_MINIMIZE) };
    }

    pub fn restore(&self) {
        let _ = unsafe { ShowWindow(self.handle(), SW_RESTORE) };
    }

    /// Makes the window the real foreground window. This takes focus from
    /// the person, so only the handoff tests use it.
    pub fn bring_to_front(&self) {
        // Windows only lets the process with the last input take the
        // foreground, so give it some: a tap of Alt does nothing else
        send_keys(&[(VK_MENU, true), (VK_MENU, false)]);
        let _ = unsafe { SetForegroundWindow(self.handle()) };
    }

    pub fn edit_text(&self) -> String {
        let mut buf = [0u16; 256];
        let n = unsafe { GetWindowTextW(HWND(self.edit as *mut _), &mut buf) } as usize;
        String::from_utf16_lossy(&buf[..n])
    }

    pub fn checked(&self) -> bool {
        let r = unsafe { SendMessageW(HWND(self.checkbox as *mut _), BM_GETCHECK, None, None) };
        r.0 == 1
    }
}

impl Drop for TestWindow {
    fn drop(&mut self) {
        let _ = unsafe { PostMessageW(Some(self.handle()), WM_CLOSE, WPARAM(0), LPARAM(0)) };
        if let Some(pump) = self.pump.take() {
            let _ = pump.join();
        }
    }
}

/// Real keyboard input, as if the person typed it. `true` is key down.
pub fn send_keys(keys: &[(VIRTUAL_KEY, bool)]) {
    let inputs: Vec<INPUT> = keys
        .iter()
        .map(|(vk, down)| INPUT {
            r#type: INPUT_KEYBOARD,
            Anonymous: INPUT_0 {
                ki: KEYBDINPUT {
                    wVk: *vk,
                    dwFlags: if *down {
                        KEYBD_EVENT_FLAGS(0)
                    } else {
                        KEYEVENTF_KEYUP
                    },
                    ..Default::default()
                },
            },
        })
        .collect();
    unsafe { SendInput(&inputs, size_of::<INPUT>() as i32) };
}

unsafe fn create(title: &HSTRING, rgb: [u8; 3], controls: Controls) -> (isize, isize, isize) {
    unsafe {
        let instance = GetModuleHandleW(None).unwrap().into();
        // one class per colour, because the class holds the background brush
        let class = HSTRING::from(format!(
            "WinMcpTest{:02x}{:02x}{:02x}",
            rgb[0], rgb[1], rgb[2]
        ));
        let wc = WNDCLASSW {
            lpfnWndProc: Some(wndproc),
            hInstance: instance,
            lpszClassName: PCWSTR(class.as_ptr()),
            // COLORREF is 0x00BBGGRR
            hbrBackground: CreateSolidBrush(COLORREF(
                rgb[0] as u32 | (rgb[1] as u32) << 8 | (rgb[2] as u32) << 16,
            )),
            ..Default::default()
        };
        // 0 when another window in this process registered it already, which is fine
        RegisterClassW(&wc);

        let hwnd = CreateWindowExW(
            Default::default(),
            &class,
            title,
            WS_OVERLAPPEDWINDOW,
            200,
            200,
            640,
            480,
            None,
            None,
            Some(instance),
            None,
        )
        .expect("CreateWindowExW failed");
        let child =
            |class: PCWSTR, text: PCWSTR, style: WINDOW_STYLE, y: i32, w: i32, id: usize| {
                CreateWindowExW(
                    Default::default(),
                    class,
                    text,
                    WS_CHILD | WS_VISIBLE | style,
                    20,
                    y,
                    w,
                    32,
                    Some(hwnd),
                    Some(HMENU(id as *mut _)),
                    Some(instance),
                    None,
                )
                .expect("could not create a control")
                .0 as isize
            };
        if controls.button {
            let style = WINDOW_STYLE(BS_PUSHBUTTON as u32);
            child(w!("BUTTON"), w!("Press me"), style, 20, 120, BUTTON_ID);
        }
        let checkbox = if controls.checkbox {
            let style = WINDOW_STYLE(BS_AUTOCHECKBOX as u32);
            child(w!("BUTTON"), w!("Tick me"), style, 70, 160, 102)
        } else {
            0
        };
        let edit = if controls.edit {
            child(w!("EDIT"), w!(""), WS_BORDER, 120, 300, 103)
        } else {
            0
        };
        let _ = ShowWindow(hwnd, SW_SHOWNOACTIVATE);
        let _ = UpdateWindow(hwnd);
        (hwnd.0 as isize, checkbox, edit)
    }
}

unsafe extern "system" fn wndproc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    match msg {
        WM_COMMAND => {
            let id = wp.0 & 0xffff;
            let code = (wp.0 >> 16) & 0xffff;
            if id == BUTTON_ID && code == BN_CLICKED as usize {
                CLICKS.fetch_add(1, Ordering::SeqCst);
            }
            LRESULT(0)
        }
        WM_DESTROY => {
            unsafe { PostQuitMessage(0) };
            LRESULT(0)
        }
        _ => unsafe { DefWindowProcW(hwnd, msg, wp, lp) },
    }
}
