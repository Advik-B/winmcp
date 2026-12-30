//! Plain Win32 windows that the foreground tests own, so they never capture
//! the person's own windows.

use std::sync::mpsc;
use std::thread::JoinHandle;

use windows::Win32::Foundation::{COLORREF, HWND, LPARAM, LRESULT, WPARAM};
use windows::Win32::Graphics::Gdi::{CreateSolidBrush, UpdateWindow};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::WindowsAndMessaging::{
    BS_PUSHBUTTON, CreateWindowExW, DefWindowProcW, DispatchMessageW, GetMessageW, HWND_TOP, MSG,
    PostMessageW, PostQuitMessage, RegisterClassW, SW_SHOWNOACTIVATE, SWP_NOACTIVATE, SWP_NOMOVE,
    SWP_NOSIZE, SetWindowPos, ShowWindow, TranslateMessage, WINDOW_STYLE, WM_CLOSE, WM_DESTROY,
    WNDCLASSW, WS_CHILD, WS_OVERLAPPEDWINDOW, WS_VISIBLE,
};
use windows::core::{HSTRING, PCWSTR, w};

pub const MAGENTA: [u8; 3] = [255, 0, 255];
pub const GREEN: [u8; 3] = [0, 160, 0];

/// A top-level window filled with one colour, with its own message pump. It
/// closes on drop.
pub struct TestWindow {
    pub hwnd: isize,
    pump: Option<JoinHandle<()>>,
}

impl TestWindow {
    /// Opens the window without activating it, so the person's foreground
    /// window keeps focus.
    pub fn open(title: &str, rgb: [u8; 3], button: Option<&str>) -> Self {
        let title = HSTRING::from(title);
        let button = button.map(HSTRING::from);
        let (tx, rx) = mpsc::channel();
        let pump = std::thread::spawn(move || unsafe {
            let hwnd = create(&title, rgb, button.as_ref());
            tx.send(hwnd.0 as isize).unwrap();
            let mut msg = MSG::default();
            while GetMessageW(&mut msg, None, 0, 0).as_bool() {
                let _ = TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
        });
        let hwnd = rx.recv().expect("the test window thread died");
        Self {
            hwnd,
            pump: Some(pump),
        }
    }

    pub fn id(&self) -> String {
        format!("{:#x}", self.hwnd as usize)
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

    fn handle(&self) -> HWND {
        HWND(self.hwnd as *mut _)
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

unsafe fn create(title: &HSTRING, rgb: [u8; 3], button: Option<&HSTRING>) -> HWND {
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
        // 0 when another test in this process registered it already, which is fine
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
        if let Some(label) = button {
            CreateWindowExW(
                Default::default(),
                w!("BUTTON"),
                label,
                WS_CHILD | WS_VISIBLE | WINDOW_STYLE(BS_PUSHBUTTON as u32),
                20,
                20,
                120,
                40,
                Some(hwnd),
                None,
                Some(instance),
                None,
            )
            .expect("could not create the button");
        }
        let _ = ShowWindow(hwnd, SW_SHOWNOACTIVATE);
        let _ = UpdateWindow(hwnd);
        hwnd
    }
}

unsafe extern "system" fn wndproc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    if msg == WM_DESTROY {
        unsafe { PostQuitMessage(0) };
        return LRESULT(0);
    }
    unsafe { DefWindowProcW(hwnd, msg, wp, lp) }
}
