//! One frame of a window through Windows.Graphics.Capture. It works when the
//! window is behind other windows, but not when it is minimized.

pub mod marks;

use std::io::Cursor;
use std::sync::mpsc::{self, RecvTimeoutError, Sender};
use std::time::{Duration, Instant};

use image::imageops::FilterType;
use image::{ImageFormat, RgbaImage};
use windows::Win32::Foundation::HWND;
use windows::Win32::UI::WindowsAndMessaging::IsIconic;
use windows_capture::capture::{Context, GraphicsCaptureApiHandler};
use windows_capture::frame::Frame;
use windows_capture::graphics_capture_api::InternalCaptureControl;
use windows_capture::settings::{
    ColorFormat, CursorCaptureSettings, DirtyRegionSettings, DrawBorderSettings,
    MinimumUpdateIntervalSettings, SecondaryWindowSettings, Settings,
};
use windows_capture::window::Window;

/// Claude downsizes anything bigger, so don't send it.
pub const MAX_EDGE: u32 = 1568;

const FIRST_FRAME_TIMEOUT: Duration = Duration::from_secs(2);

#[derive(Debug, thiserror::Error)]
pub enum FrameError {
    #[error("the window is minimized, so it draws nothing. Ask the person to restore it")]
    Minimized,
    #[error("could not start the capture: {0}")]
    Start(String),
    #[error("the window sent no frame within {0:?}")]
    Timeout(Duration),
    #[error("could not encode the frame: {0}")]
    Encode(#[from] image::ImageError),
}

type BoxError = Box<dyn std::error::Error + Send + Sync>;

struct Grab {
    tx: Sender<RgbaImage>,
    sent: bool,
}

impl GraphicsCaptureApiHandler for Grab {
    type Flags = Sender<RgbaImage>;
    type Error = BoxError;

    fn new(ctx: Context<Self::Flags>) -> Result<Self, Self::Error> {
        Ok(Self {
            tx: ctx.flags,
            sent: false,
        })
    }

    fn on_frame_arrived(
        &mut self,
        frame: &mut Frame<'_>,
        capture_control: InternalCaptureControl,
    ) -> Result<(), Self::Error> {
        if !self.sent {
            let (w, h) = (frame.width(), frame.height());
            let buf = frame.buffer()?;
            let mut scratch = Vec::new();
            let pixels = buf.as_nopadding_buffer(&mut scratch).to_vec();
            let img = RgbaImage::from_raw(w, h, pixels).ok_or("frame buffer has the wrong size")?;
            self.sent = true;
            // the receiver is gone only if grab already gave up
            let _ = self.tx.send(img);
        }
        capture_control.stop();
        Ok(())
    }
}

/// Takes one frame of `hwnd`, without the cursor and without the yellow
/// capture border.
pub fn grab(hwnd: HWND) -> Result<RgbaImage, FrameError> {
    if unsafe { IsIconic(hwnd) }.as_bool() {
        return Err(FrameError::Minimized);
    }

    let (tx, rx) = mpsc::channel();
    let settings = Settings::new(
        Window::from_raw_hwnd(hwnd.0),
        CursorCaptureSettings::WithoutCursor,
        DrawBorderSettings::WithoutBorder,
        SecondaryWindowSettings::Default,
        MinimumUpdateIntervalSettings::Default,
        DirtyRegionSettings::Default,
        ColorFormat::Rgba8,
        tx,
    );
    let control =
        Grab::start_free_threaded(settings).map_err(|e| FrameError::Start(e.to_string()))?;

    // the control keeps the handler, and so the sender, alive, so a capture
    // thread that dies never disconnects the channel. Watch the thread instead.
    let deadline = Instant::now() + FIRST_FRAME_TIMEOUT;
    let got = loop {
        match rx.recv_timeout(Duration::from_millis(50)) {
            Ok(img) => break Some(img),
            Err(RecvTimeoutError::Disconnected) => break None,
            Err(RecvTimeoutError::Timeout) => {
                if control.is_finished() || Instant::now() >= deadline {
                    break rx.try_recv().ok();
                }
            }
        }
    };
    let stopped = control.stop();

    match got {
        Some(img) => Ok(img),
        None => match stopped {
            Err(e) => Err(FrameError::Start(e.to_string())),
            Ok(()) => Err(FrameError::Timeout(FIRST_FRAME_TIMEOUT)),
        },
    }
}

pub struct Png {
    pub bytes: Vec<u8>,
    pub width: u32,
    pub height: u32,
    /// Image pixels per frame pixel.
    pub scale: f32,
}

/// Shrinks the image so its longest edge is at most `max_edge`, and encodes
/// it as PNG.
pub fn encode_png(img: &RgbaImage, max_edge: u32) -> Result<Png, FrameError> {
    let (width, height) = fit(img.width(), img.height(), max_edge);
    let mut out = Cursor::new(Vec::new());
    if (width, height) == img.dimensions() {
        img.write_to(&mut out, ImageFormat::Png)?;
    } else {
        image::imageops::resize(img, width, height, FilterType::Lanczos3)
            .write_to(&mut out, ImageFormat::Png)?;
    }
    Ok(Png {
        bytes: out.into_inner(),
        width,
        height,
        scale: width as f32 / img.width().max(1) as f32,
    })
}

/// [`encode_png`] with numbered marks on `elements`, drawn after the shrink
/// so the labels stay readable. `window` is the screen rect the frame shows.
pub fn encode_marked(
    img: &RgbaImage,
    max_edge: u32,
    elements: &[winmcp_core::Element],
    window: winmcp_core::Rect,
) -> Result<Png, FrameError> {
    let (width, height) = fit(img.width(), img.height(), max_edge);
    let mut small = if (width, height) == img.dimensions() {
        img.clone()
    } else {
        image::imageops::resize(img, width, height, FilterType::Lanczos3)
    };
    let scale = width as f32 / img.width().max(1) as f32;
    marks::annotate(&mut small, elements, window, scale);
    let mut out = Cursor::new(Vec::new());
    small.write_to(&mut out, ImageFormat::Png)?;
    Ok(Png {
        bytes: out.into_inner(),
        width,
        height,
        scale,
    })
}

fn fit(w: u32, h: u32, max_edge: u32) -> (u32, u32) {
    let long = w.max(h);
    if long <= max_edge {
        return (w, h);
    }
    let shrink = |n: u32| ((n as u64 * max_edge as u64 + long as u64 / 2) / long as u64).max(1);
    (shrink(w) as u32, shrink(h) as u32)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fit_keeps_small_images() {
        assert_eq!(fit(800, 600, MAX_EDGE), (800, 600));
        assert_eq!(fit(MAX_EDGE, 10, MAX_EDGE), (MAX_EDGE, 10));
    }

    #[test]
    fn fit_shrinks_the_long_edge() {
        assert_eq!(fit(3136, 1764, 1568), (1568, 882));
        assert_eq!(fit(1000, 4000, 1568), (392, 1568));
        // a sliver never goes to zero
        assert_eq!(fit(10_000, 1, 1568), (1568, 1));
    }

    #[test]
    fn encode_reports_the_scale() {
        let img = RgbaImage::from_pixel(3136, 100, image::Rgba([255, 0, 255, 255]));
        let png = encode_png(&img, 1568).unwrap();
        assert_eq!(png.scale, 0.5);
        assert_eq!((png.width, png.height), (1568, 50));
        let back = image::load_from_memory(&png.bytes).unwrap();
        assert_eq!((back.width(), back.height()), (1568, 50));

        let small = RgbaImage::new(10, 10);
        assert_eq!(encode_png(&small, 1568).unwrap().scale, 1.0);
    }

    #[test]
    fn dead_window_fails_fast() {
        let start = Instant::now();
        let err = grab(HWND(std::ptr::dangling_mut())).unwrap_err();
        assert!(matches!(err, FrameError::Start(_)), "{err}");
        assert!(start.elapsed() < FIRST_FRAME_TIMEOUT);
    }
}
