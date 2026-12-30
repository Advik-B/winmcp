//! The wallpaper of each monitor, through IDesktopWallpaper. See "Wallpaper"
//! in the whitepaper: it keys each monitor by its device path, which
//! SystemParametersInfo cannot do.

use std::path::{Path, PathBuf};

use super::keep;

use serde::{Deserialize, Serialize};
use windows::Win32::Foundation::COLORREF;
use windows::Win32::System::Com::{CLSCTX_ALL, CoCreateInstance, CoTaskMemFree};
use windows::Win32::UI::Shell::Common::ITEMIDLIST;
use windows::Win32::UI::Shell::{
    DESKTOP_SLIDESHOW_OPTIONS, DESKTOP_WALLPAPER_POSITION, DSS_SLIDESHOW, DWPOS_CENTER, DWPOS_FILL,
    DWPOS_FIT, DWPOS_SPAN, DWPOS_STRETCH, DWPOS_TILE, DesktopWallpaper, IDesktopWallpaper,
    SHCreateShellItemArrayFromIDLists, SHParseDisplayName,
};
use windows::core::{HSTRING, PWSTR};
use winmcp_core::{Monitor, WallpaperPosition, WallpaperStyle};

use super::SceneError;
use crate::com::parsing_name;

/// What SetWallpaper takes. HEIC and WebP need codecs that may be missing.
const IMAGE_EXTENSIONS: [&str; 7] = ["jpg", "jpeg", "png", "bmp", "gif", "tif", "tiff"];

fn err(step: &'static str) -> impl Fn(windows::core::Error) -> SceneError {
    move |e| SceneError::Wallpaper(format!("{step}: {}", e.message()))
}

pub(crate) fn service() -> Result<IDesktopWallpaper, SceneError> {
    unsafe { CoCreateInstance(&DesktopWallpaper, None, CLSCTX_ALL) }
        .map_err(err("DesktopWallpaper"))
}

/// Takes a string the shell allocated.
fn take(p: PWSTR) -> String {
    let s = unsafe { p.to_string() }.unwrap_or_default();
    unsafe { CoTaskMemFree(Some(p.0 as *const _)) };
    s
}

/// The device path of every active monitor, with its rect. A path of a
/// monitor that is not connected has no rect, and is left out.
fn device_paths(dw: &IDesktopWallpaper) -> Result<Vec<(String, winmcp_core::Rect)>, SceneError> {
    let count =
        unsafe { dw.GetMonitorDevicePathCount() }.map_err(err("GetMonitorDevicePathCount"))?;
    let mut out = Vec::new();
    for i in 0..count {
        let Ok(p) = (unsafe { dw.GetMonitorDevicePathAt(i) }) else {
            continue;
        };
        let path = take(p);
        if let Ok(r) = unsafe { dw.GetMonitorRECT(&HSTRING::from(&path)) } {
            out.push((path, super::monitors::rect(r)));
        }
    }
    Ok(out)
}

fn wallpaper_of(dw: &IDesktopWallpaper, device_path: &str) -> Option<PathBuf> {
    let p = unsafe { dw.GetWallpaper(&HSTRING::from(device_path)) }.ok()?;
    let s = take(p);
    (!s.is_empty()).then(|| s.into())
}

/// Fills in each monitor's wallpaper, and returns the style that all
/// monitors share. Monitors are joined by device path, which does not
/// depend on DPI, or else by rect.
pub fn read(monitors: &mut [Monitor]) -> Result<WallpaperStyle, SceneError> {
    let dw = service()?;
    for (path, rect) in device_paths(&dw)? {
        let found = monitors
            .iter()
            .position(|m| m.device_path.eq_ignore_ascii_case(&path))
            .or_else(|| monitors.iter().position(|m| m.rect == rect));
        if let Some(i) = found {
            let m = &mut monitors[i];
            m.wallpaper = wallpaper_of(&dw, &path);
            m.device_path = path;
        }
    }
    style(&dw)
}

fn style(dw: &IDesktopWallpaper) -> Result<WallpaperStyle, SceneError> {
    let position = unsafe { dw.GetPosition() }.map_err(err("GetPosition"))?;
    let background = unsafe { dw.GetBackgroundColor() }.map_err(err("GetBackgroundColor"))?;
    let status = unsafe { dw.GetStatus() }.map_err(err("GetStatus"))?;
    Ok(WallpaperStyle {
        position: from_dwpos(position),
        background: to_hex(background),
        slideshow: status.0 & DSS_SLIDESHOW.0 != 0,
    })
}

fn from_dwpos(p: DESKTOP_WALLPAPER_POSITION) -> WallpaperPosition {
    match p {
        DWPOS_CENTER => WallpaperPosition::Center,
        DWPOS_TILE => WallpaperPosition::Tile,
        DWPOS_STRETCH => WallpaperPosition::Stretch,
        DWPOS_FIT => WallpaperPosition::Fit,
        DWPOS_SPAN => WallpaperPosition::Span,
        _ => WallpaperPosition::Fill,
    }
}

fn to_dwpos(p: WallpaperPosition) -> DESKTOP_WALLPAPER_POSITION {
    match p {
        WallpaperPosition::Center => DWPOS_CENTER,
        WallpaperPosition::Tile => DWPOS_TILE,
        WallpaperPosition::Stretch => DWPOS_STRETCH,
        WallpaperPosition::Fit => DWPOS_FIT,
        WallpaperPosition::Fill => DWPOS_FILL,
        WallpaperPosition::Span => DWPOS_SPAN,
    }
}

/// COLORREF is 0x00BBGGRR.
fn to_hex(c: COLORREF) -> String {
    let (r, g, b) = (c.0 & 0xff, (c.0 >> 8) & 0xff, (c.0 >> 16) & 0xff);
    format!("#{r:02x}{g:02x}{b:02x}")
}

/// `#rrggbb` to a COLORREF.
pub fn parse_colour(s: &str) -> Option<COLORREF> {
    let hex = s.strip_prefix('#')?;
    if hex.len() != 6 {
        return None;
    }
    let n = u32::from_str_radix(hex, 16).ok()?;
    let (r, g, b) = (n >> 16, (n >> 8) & 0xff, n & 0xff);
    Some(COLORREF(r | (g << 8) | (b << 16)))
}

/// The absolute path of an image file that SetWallpaper can show.
pub fn validate_image(path: &Path) -> Result<PathBuf, SceneError> {
    let bad = |why: &str| SceneError::BadImage(path.display().to_string(), why.to_owned());
    let ext = path
        .extension()
        .and_then(|e| e.to_str())
        .map(str::to_ascii_lowercase)
        .unwrap_or_default();
    if !IMAGE_EXTENSIONS.contains(&ext.as_str()) {
        return Err(bad(
            "it is not a .jpg, .jpeg, .png, .bmp, .gif, .tif or .tiff file",
        ));
    }
    let abs = std::path::absolute(path).map_err(|e| bad(&e.to_string()))?;
    if !abs.is_file() {
        return Err(bad("there is no such file"));
    }
    Ok(abs)
}

/// One monitor's wallpaper as it was.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MonitorWallpaper {
    pub device_path: String,
    pub path: Option<PathBuf>,
    /// A copy of the picture, for when `path` is gone by the time of the
    /// undo.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub kept: Option<PathBuf>,
}

/// A slideshow as it was: its pictures and its timing.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Slideshow {
    /// Parsing names, usually one folder.
    pub items: Vec<String>,
    pub options: i32,
    pub tick_ms: u32,
}

/// What a wallpaper change replaced: enough to undo it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WallpaperBefore {
    pub monitors: Vec<MonitorWallpaper>,
    pub position: WallpaperPosition,
    pub background: String,
    pub slideshow: Option<Slideshow>,
}

/// A checked wallpaper change, ready to apply.
#[derive(Debug, Clone)]
pub struct WallpaperPlan {
    /// The monitor index, its device path, and the image.
    pub set: Vec<(u32, String, PathBuf)>,
    pub position: Option<WallpaperPosition>,
    pub background: Option<COLORREF>,
}

/// The state now. The pictures of the monitors in `changing` are copied to
/// `keep_dir`, with a note for each one that cannot be.
fn before(
    dw: &IDesktopWallpaper,
    changing: &[&str],
    keep_dir: Option<&Path>,
    notes: &mut Vec<String>,
) -> Result<WallpaperBefore, SceneError> {
    let mut monitors = Vec::new();
    for (device_path, _) in device_paths(dw)? {
        let path = wallpaper_of(dw, &device_path);
        let mut kept = None;
        if let Some(p) = &path
            && changing.contains(&device_path.as_str())
        {
            kept = keep_dir.and_then(|dir| keep::keep(p, dir));
            if kept.is_none() {
                notes.push(format!(
                    "The old wallpaper {} could not be kept, so an undo cannot bring it back.",
                    p.display()
                ));
            }
        }
        monitors.push(MonitorWallpaper {
            device_path,
            path,
            kept,
        });
    }
    let style = style(dw)?;
    let slideshow = if style.slideshow {
        slideshow(dw).ok()
    } else {
        None
    };
    Ok(WallpaperBefore {
        monitors,
        position: style.position,
        background: style.background,
        slideshow,
    })
}

fn slideshow(dw: &IDesktopWallpaper) -> Result<Slideshow, SceneError> {
    let items = unsafe { dw.GetSlideshow() }.map_err(err("GetSlideshow"))?;
    let count = unsafe { items.GetCount() }.map_err(err("GetCount"))?;
    let mut names = Vec::new();
    for i in 0..count {
        if let Ok(item) = unsafe { items.GetItemAt(i) }
            && let Ok(name) = parsing_name(&item)
        {
            names.push(name);
        }
    }
    let mut options = DESKTOP_SLIDESHOW_OPTIONS(0);
    let mut tick_ms = 0;
    unsafe { dw.GetSlideshowOptions(&mut options, &mut tick_ms) }
        .map_err(err("GetSlideshowOptions"))?;
    Ok(Slideshow {
        items: names,
        options: options.0,
        tick_ms,
    })
}

/// Applies the plan. Returns the state it replaced, with copies of the old
/// pictures in `keep_dir`, and a note for each picture it could not keep.
pub fn apply(
    plan: &WallpaperPlan,
    keep_dir: Option<&Path>,
) -> Result<(WallpaperBefore, Vec<String>), SceneError> {
    let dw = service()?;
    let mut notes = Vec::new();
    let changing: Vec<&str> = plan.set.iter().map(|(_, d, _)| d.as_str()).collect();
    let was = before(&dw, &changing, keep_dir, &mut notes)?;
    for (_, device_path, image) in &plan.set {
        unsafe {
            dw.SetWallpaper(
                &HSTRING::from(device_path.as_str()),
                &HSTRING::from(image.as_path()),
            )
        }
        .map_err(err("SetWallpaper"))?;
    }
    if let Some(p) = plan.position {
        unsafe { dw.SetPosition(to_dwpos(p)) }.map_err(err("SetPosition"))?;
    }
    if let Some(c) = plan.background {
        unsafe { dw.SetBackgroundColor(c) }.map_err(err("SetBackgroundColor"))?;
    }
    Ok((was, notes))
}

/// Puts the wallpapers back. Returns a note for each part it could not, and
/// whether a later try could do those parts (a monitor that is plugged back
/// in), as opposed to never (a picture that is gone).
pub fn restore(was: &WallpaperBefore) -> Result<(Vec<String>, bool), SceneError> {
    let dw = service()?;
    let mut notes = Vec::new();
    let mut retry = false;
    let live: Vec<String> = device_paths(&dw)?.into_iter().map(|(p, _)| p).collect();
    for m in &was.monitors {
        if !live.contains(&m.device_path) {
            notes.push(format!(
                "The monitor {} is not connected, so its wallpaper stays.",
                m.device_path
            ));
            retry = true;
            continue;
        }
        // a monitor the change did not touch keeps what it shows
        if wallpaper_of(&dw, &m.device_path) == m.path {
            continue;
        }
        let image = match (&m.path, &m.kept) {
            (Some(p), _) if p.is_file() => HSTRING::from(p.as_path()),
            (Some(_), Some(k)) if k.is_file() => HSTRING::from(k.as_path()),
            (Some(p), _) => {
                notes.push(format!(
                    "{} is gone and no copy was kept, so that monitor keeps its wallpaper.",
                    p.display()
                ));
                continue;
            }
            // an empty path shows the background colour
            (None, _) => HSTRING::new(),
        };
        unsafe { dw.SetWallpaper(&HSTRING::from(m.device_path.as_str()), &image) }
            .map_err(err("SetWallpaper"))?;
    }
    unsafe { dw.SetPosition(to_dwpos(was.position)) }.map_err(err("SetPosition"))?;
    if let Some(c) = parse_colour(&was.background) {
        unsafe { dw.SetBackgroundColor(c) }.map_err(err("SetBackgroundColor"))?;
    }
    if let Some(show) = &was.slideshow
        && let Err(e) = restart(&dw, show)
    {
        notes.push(format!("The slideshow could not restart: {e}."));
        retry = true;
    }
    Ok((notes, retry))
}

fn restart(dw: &IDesktopWallpaper, show: &Slideshow) -> Result<(), SceneError> {
    let mut pidls: Vec<*mut ITEMIDLIST> = Vec::new();
    for name in &show.items {
        let mut pidl = std::ptr::null_mut();
        if unsafe { SHParseDisplayName(&HSTRING::from(name.as_str()), None, &mut pidl, 0, None) }
            .is_ok()
        {
            pidls.push(pidl);
        }
    }
    let res = (|| {
        let list: Vec<*const ITEMIDLIST> = pidls.iter().map(|p| *p as *const _).collect();
        let items = unsafe { SHCreateShellItemArrayFromIDLists(&list) }
            .map_err(err("SHCreateShellItemArrayFromIDLists"))?;
        unsafe { dw.SetSlideshow(&items) }.map_err(err("SetSlideshow"))?;
        unsafe { dw.SetSlideshowOptions(DESKTOP_SLIDESHOW_OPTIONS(show.options), show.tick_ms) }
            .map_err(err("SetSlideshowOptions"))
    })();
    for p in pidls {
        unsafe { CoTaskMemFree(Some(p as *const _)) };
    }
    res
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn colours() {
        let c = parse_colour("#336699").unwrap();
        assert_eq!(c.0, 0x00996633);
        assert_eq!(to_hex(c), "#336699");
        for bad in ["336699", "#3369", "#33669g", ""] {
            assert!(parse_colour(bad).is_none(), "{bad}");
        }
    }

    #[test]
    fn positions_round_trip() {
        use WallpaperPosition::*;
        for p in [Center, Tile, Stretch, Fit, Fill, Span] {
            assert_eq!(from_dwpos(to_dwpos(p)), p);
        }
    }

    #[test]
    fn images_are_checked() {
        let dir = std::env::temp_dir().join(format!("winmcp-wall-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let txt = dir.join("note.txt");
        std::fs::write(&txt, "x").unwrap();
        let png = dir.join("pic.PNG");
        std::fs::write(&png, "x").unwrap();

        assert!(matches!(
            validate_image(&txt),
            Err(SceneError::BadImage(..))
        ));
        assert!(matches!(
            validate_image(&dir.join("missing.png")),
            Err(SceneError::BadImage(..))
        ));
        assert!(validate_image(&png).unwrap().is_absolute());
        let _ = std::fs::remove_dir_all(dir);
    }
}
