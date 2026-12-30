//! Plain Win32 windows that the foreground tests own, so they never touch
//! the person's own windows.
//!
//! Each window lives in a child process: the test binary runs itself with
//! only the `window_host` test. WinMCP never acts on windows of its own
//! process, and the in-process tests run WinMCP in the test process.

use std::io::{BufRead, BufReader, Read, Write};
use std::process::{Child, Command, Stdio};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::time::{Duration, Instant};

use serde_json::json;

use windows::Win32::Foundation::{COLORREF, HWND, LPARAM, LRESULT, WPARAM};
use windows::Win32::Graphics::Gdi::{
    BeginPaint, CreateFontW, CreateSolidBrush, DeleteObject, EndPaint, PAINTSTRUCT, SelectObject,
    SetBkMode, SetTextColor, TRANSPARENT, TextOutW, UpdateWindow,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::HiDpi::{
    DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2, SetProcessDpiAwarenessContext,
};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    INPUT, INPUT_0, INPUT_KEYBOARD, KEYBD_EVENT_FLAGS, KEYBDINPUT, KEYEVENTF_KEYUP, SendInput,
    VIRTUAL_KEY, VK_MENU,
};
use windows::Win32::UI::WindowsAndMessaging::{
    BM_GETCHECK, BN_CLICKED, BS_AUTOCHECKBOX, BS_PUSHBUTTON, CreateWindowExW, DefWindowProcW,
    DispatchMessageW, GetMessageW, HMENU, HWND_TOP, MSG, PostMessageW, PostQuitMessage,
    RegisterClassW, SW_MINIMIZE, SW_RESTORE, SW_SHOWNOACTIVATE, SWP_NOACTIVATE, SWP_NOMOVE,
    SWP_NOSIZE, SWP_NOZORDER, SendMessageW, SetForegroundWindow, SetWindowPos, ShowWindow,
    TranslateMessage, WINDOW_STYLE, WM_CLOSE, WM_COMMAND, WM_DESTROY, WM_GETTEXT, WM_PAINT,
    WNDCLASSW, WS_BORDER, WS_CHILD, WS_OVERLAPPEDWINDOW, WS_VISIBLE,
};
use windows::core::{HSTRING, PCWSTR, w};

pub const MAGENTA: [u8; 3] = [255, 0, 255];
pub const GREEN: [u8; 3] = [0, 160, 0];
pub const WHITE: [u8; 3] = [255, 255, 255];

/// What a `drawn` window paints. It has no control behind it, so only the
/// vision map can read it.
pub const DRAWN_TEXT: &str = "Vision reads this";

const BUTTON_ID: usize = 101;

/// Set in the host when its window paints [`DRAWN_TEXT`].
static DRAWN: AtomicBool = AtomicBool::new(false);

/// Tells the host which window to open.
const SPEC: &str = "WINMCP_TEST_WINDOW";

/// Which controls a test window gets.
#[derive(Default, Clone, Copy, serde::Serialize, serde::Deserialize)]
pub struct Controls {
    /// A push button labelled "Press me".
    pub button: bool,
    /// A check box labelled "Tick me".
    pub checkbox: bool,
    /// An empty edit field.
    pub edit: bool,
    /// Text painted straight onto the window, with no control behind it, as a
    /// custom-drawn app does.
    #[serde(default)]
    pub drawn: bool,
}

impl Controls {
    pub const NONE: Self = Self {
        button: false,
        checkbox: false,
        edit: false,
        drawn: false,
    };
    pub const ALL: Self = Self {
        button: true,
        checkbox: true,
        edit: true,
        drawn: false,
    };
}

/// A top-level window filled with one colour, in its own process. It
/// closes on drop.
pub struct TestWindow {
    pub hwnd: isize,
    pub checkbox: isize,
    pub edit: isize,
    clicks: Arc<AtomicUsize>,
    host: Child,
}

impl TestWindow {
    /// Opens the window without activating it, so the person's foreground
    /// window keeps focus.
    pub fn open(title: &str, rgb: [u8; 3], controls: Controls) -> Self {
        let spec = json!({ "title": title, "rgb": rgb, "controls": controls });
        let mut host = Command::new(std::env::current_exe().unwrap())
            .args(["window_host", "--exact", "--ignored", "--nocapture"])
            .env(SPEC, spec.to_string())
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::inherit())
            .spawn()
            .expect("could not start the window host");
        let mut lines = BufReader::new(host.stdout.take().unwrap()).lines();
        let (hwnd, checkbox, edit) = loop {
            let line = lines
                .next()
                .and_then(Result::ok)
                .expect("the window host died before its window opened");
            // libtest prints its own lines too
            if let Some(rest) = line.strip_prefix("HWND ") {
                let n: Vec<isize> = rest.split(' ').map(|x| x.parse().unwrap()).collect();
                break (n[0], n[1], n[2]);
            }
        };
        let clicks = Arc::new(AtomicUsize::new(0));
        let counter = clicks.clone();
        std::thread::spawn(move || {
            for line in lines.map_while(Result::ok) {
                if line == "CLICK" {
                    counter.fetch_add(1, Ordering::SeqCst);
                }
            }
        });
        Self {
            hwnd,
            checkbox,
            edit,
            clicks,
            host,
        }
    }

    /// How often the button was pressed.
    pub fn clicks(&self) -> usize {
        self.clicks.load(Ordering::SeqCst)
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
        // GetWindowTextW does not read controls of another process, but
        // Windows carries WM_GETTEXT across
        let mut buf = [0u16; 256];
        let n = unsafe {
            SendMessageW(
                HWND(self.edit as *mut _),
                WM_GETTEXT,
                Some(WPARAM(buf.len())),
                Some(LPARAM(buf.as_mut_ptr() as isize)),
            )
        };
        String::from_utf16_lossy(&buf[..n.0 as usize])
    }

    pub fn checked(&self) -> bool {
        let r = unsafe { SendMessageW(HWND(self.checkbox as *mut _), BM_GETCHECK, None, None) };
        r.0 == 1
    }
}

impl Drop for TestWindow {
    fn drop(&mut self) {
        // closing its stdin tells the host to close the window and exit
        drop(self.host.stdin.take());
        let deadline = Instant::now() + Duration::from_secs(5);
        while Instant::now() < deadline {
            if let Ok(Some(_)) = self.host.try_wait() {
                return;
            }
            std::thread::sleep(Duration::from_millis(50));
        }
        let _ = self.host.kill();
        let _ = self.host.wait();
    }
}

/// The body of the `window_host` test: opens the window that the parent
/// test asked for, reports it, and pumps messages until stdin closes.
pub fn host() {
    let Ok(spec) = std::env::var(SPEC) else {
        // run on its own, as itest would: nothing to host
        return;
    };
    let spec: serde_json::Value = serde_json::from_str(&spec).unwrap();
    let title = HSTRING::from(spec["title"].as_str().unwrap());
    let rgb: [u8; 3] = serde_json::from_value(spec["rgb"].clone()).unwrap();
    let controls: Controls = serde_json::from_value(spec["controls"].clone()).unwrap();
    DRAWN.store(controls.drawn, Ordering::SeqCst);

    // physical pixels, like winmcp.exe
    let _ = unsafe { SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2) };
    let (hwnd, checkbox, edit) = unsafe { create(&title, rgb, controls) };
    println!("HWND {hwnd} {checkbox} {edit}");
    let _ = std::io::stdout().flush();

    std::thread::spawn(move || {
        let _ = std::io::stdin().read_to_end(&mut Vec::new());
        let _ = unsafe { PostMessageW(Some(HWND(hwnd as *mut _)), WM_CLOSE, WPARAM(0), LPARAM(0)) };
    });
    let mut msg = MSG::default();
    while unsafe { GetMessageW(&mut msg, None, 0, 0) }.as_bool() {
        unsafe {
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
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
                println!("CLICK");
                let _ = std::io::stdout().flush();
            }
            LRESULT(0)
        }
        WM_PAINT if DRAWN.load(Ordering::SeqCst) => {
            unsafe { paint(hwnd) };
            LRESULT(0)
        }
        WM_DESTROY => {
            unsafe { PostQuitMessage(0) };
            LRESULT(0)
        }
        _ => unsafe { DefWindowProcW(hwnd, msg, wp, lp) },
    }
}

/// Paints [`DRAWN_TEXT`] in large black letters, the way a custom-drawn app
/// draws its own UI.
unsafe fn paint(hwnd: HWND) {
    unsafe {
        let mut ps = PAINTSTRUCT::default();
        let dc = BeginPaint(hwnd, &mut ps);
        let font = CreateFontW(
            56,
            0,
            0,
            0,
            700,
            0,
            0,
            0,
            Default::default(),
            Default::default(),
            Default::default(),
            Default::default(),
            0,
            w!("Segoe UI"),
        );
        let old = SelectObject(dc, font.into());
        SetBkMode(dc, TRANSPARENT);
        SetTextColor(dc, COLORREF(0));
        let text: Vec<u16> = DRAWN_TEXT.encode_utf16().collect();
        let _ = TextOutW(dc, 40, 160, &text);
        SelectObject(dc, old);
        let _ = DeleteObject(font.into());
        let _ = EndPaint(hwnd, &ps);
    }
}
