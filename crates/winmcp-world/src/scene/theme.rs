//! Light or dark mode and the accent colour. See "Theme and accent colour" in
//! the whitepaper.
//!
//! Windows has no write API for these, so this writes the per-user values that
//! Settings itself writes, and then broadcasts WM_SETTINGCHANGE
//! "ImmersiveColorSet" and WM_THEMECHANGED so open apps redraw, as PowerToys'
//! Light Switch does.
//!
//! The writes are plain, not in a registry transaction: apps watch the
//! Personalize key, and a transacted write did not reach them, though DWM
//! took the accent. So a change is made all or nothing by hand: when a write
//! fails, the values before it are put back from the snapshot.

use serde::{Deserialize, Serialize};
use windows::Win32::Foundation::{LPARAM, WPARAM};
use windows::Win32::UI::WindowsAndMessaging::{
    HWND_BROADCAST, SMTO_ABORTIFHUNG, SendMessageTimeoutW, WM_SETTINGCHANGE, WM_THEMECHANGED,
};
use windows::core::HSTRING;
use windows_registry::{CURRENT_USER, Type};
use winmcp_core::{Theme, ThemeMode};

use super::SceneError;
use super::colour::{self, Rgb};

const PERSONALIZE: &str = r"Software\Microsoft\Windows\CurrentVersion\Themes\Personalize";
const DWM: &str = r"Software\Microsoft\Windows\DWM";
const ACCENT: &str = r"Software\Microsoft\Windows\CurrentVersion\Explorer\Accent";
const DESKTOP: &str = r"Control Panel\Desktop";

/// Every value a theme change may write, so an undo puts all of them back.
const VALUES: [(&str, &str); 11] = [
    (PERSONALIZE, "AppsUseLightTheme"),
    (PERSONALIZE, "SystemUsesLightTheme"),
    (PERSONALIZE, "ColorPrevalence"),
    (DWM, "AccentColor"),
    (DWM, "ColorizationColor"),
    (DWM, "ColorizationAfterglow"),
    (DWM, "ColorPrevalence"),
    (ACCENT, "AccentPalette"),
    (ACCENT, "AccentColorMenu"),
    (ACCENT, "StartColorMenu"),
    (DESKTOP, "AutoColorization"),
];

/// The alpha Settings writes into the colorization colour.
const COLORIZATION_ALPHA: u32 = 0xc4;

/// The eighth palette entry when there is no palette yet. Windows keeps the
/// same orange there for every accent.
const PALETTE_LAST: [u8; 4] = [0xf7, 0x63, 0x0c, 0x00];

fn err(step: &str) -> impl Fn(windows::core::Error) -> SceneError + '_ {
    move |e| SceneError::Theme(format!("{step}: {}", e.message()))
}

fn get_u32(key: &str, name: &str) -> Option<u32> {
    CURRENT_USER.open(key).ok()?.get_u32(name).ok()
}

/// 0xAABBGGRR, as DWM and Explorer store colours.
fn abgr(c: Rgb) -> u32 {
    0xff00_0000 | (c[2] as u32) << 16 | (c[1] as u32) << 8 | c[0] as u32
}

fn from_abgr(v: u32) -> Rgb {
    [v as u8, (v >> 8) as u8, (v >> 16) as u8]
}

/// 0xAARRGGBB, as the colorization colour is stored.
fn argb(c: Rgb, alpha: u32) -> u32 {
    alpha << 24 | (c[0] as u32) << 16 | (c[1] as u32) << 8 | c[2] as u32
}

fn mode(light: Option<u32>) -> ThemeMode {
    // Windows' default is light when the value is missing
    if light.unwrap_or(1) != 0 {
        ThemeMode::Light
    } else {
        ThemeMode::Dark
    }
}

/// The theme now.
pub fn read() -> Theme {
    let accent = get_u32(DWM, "AccentColor")
        .or_else(|| get_u32(ACCENT, "AccentColorMenu"))
        .map(from_abgr)
        .unwrap_or([0x00, 0x78, 0xd4]);
    Theme {
        apps: mode(get_u32(PERSONALIZE, "AppsUseLightTheme")),
        system: mode(get_u32(PERSONALIZE, "SystemUsesLightTheme")),
        accent: colour::to_hex(accent),
        automatic_accent: get_u32(DESKTOP, "AutoColorization") == Some(1),
        accent_on_taskbar: get_u32(PERSONALIZE, "ColorPrevalence") == Some(1),
        accent_on_title_bars: get_u32(DWM, "ColorPrevalence") == Some(1),
    }
}

/// Where the accent comes from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Accent {
    /// This colour, which WinMCP writes with its palette.
    Colour(Rgb),
    /// Windows picks it from the wallpaper.
    Automatic,
}

/// A checked theme change. None leaves a part as it is.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ThemePlan {
    pub apps: Option<ThemeMode>,
    pub system: Option<ThemeMode>,
    pub accent: Option<Accent>,
    pub accent_on_taskbar: Option<bool>,
    pub accent_on_title_bars: Option<bool>,
}

/// One registry value as it was. None means it did not exist.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Saved {
    pub key: String,
    pub name: String,
    pub value: Option<RegValue>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RegValue {
    U32(u32),
    Bytes(Vec<u8>),
}

/// What a theme change replaced: enough to undo it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ThemeBefore {
    pub values: Vec<Saved>,
}

fn snapshot() -> ThemeBefore {
    let values = VALUES
        .iter()
        .map(|(key, name)| {
            let value = CURRENT_USER
                .open(key)
                .and_then(|k| k.get_value(name))
                .ok()
                .and_then(|v| match v.ty() {
                    Type::U32 if v.len() == 4 => {
                        Some(RegValue::U32(u32::from_le_bytes([v[0], v[1], v[2], v[3]])))
                    }
                    Type::Bytes => Some(RegValue::Bytes(v.to_vec())),
                    _ => None,
                });
            Saved {
                key: (*key).to_owned(),
                name: (*name).to_owned(),
                value,
            }
        })
        .collect();
    ThemeBefore { values }
}

/// The 32 bytes of AccentPalette: seven shades and the last entry, each as
/// R, G, B and a zero.
fn palette_bytes(accent: Rgb, last: [u8; 4]) -> Vec<u8> {
    let mut out = Vec::with_capacity(32);
    for c in colour::shades(accent) {
        out.extend([c[0], c[1], c[2], 0]);
    }
    out.extend(last);
    out
}

/// One registry write. None removes the value.
type Write = (&'static str, &'static str, Option<RegValue>);

/// The writes that make `plan` true. `old_palette` is the AccentPalette now,
/// whose last entry a new palette keeps.
fn writes(plan: &ThemePlan, old_palette: Option<&[u8]>) -> Vec<Write> {
    let u32_of = |v: u32| Some(RegValue::U32(v));
    let light = |m: ThemeMode| u32_of(u32::from(m == ThemeMode::Light));
    let mut out: Vec<Write> = Vec::new();
    if let Some(m) = plan.apps {
        out.push((PERSONALIZE, "AppsUseLightTheme", light(m)));
    }
    if let Some(m) = plan.system {
        out.push((PERSONALIZE, "SystemUsesLightTheme", light(m)));
    }
    if let Some(on) = plan.accent_on_taskbar {
        out.push((PERSONALIZE, "ColorPrevalence", u32_of(on.into())));
    }
    if let Some(on) = plan.accent_on_title_bars {
        out.push((DWM, "ColorPrevalence", u32_of(on.into())));
    }
    match plan.accent {
        Some(Accent::Colour(c)) => {
            let last = old_palette
                .filter(|b| b.len() == 32)
                .map(|b| [b[28], b[29], b[30], b[31]])
                .unwrap_or(PALETTE_LAST);
            let palette = palette_bytes(c, last);
            let start = [palette[16], palette[17], palette[18]];
            out.extend([
                (ACCENT, "AccentPalette", Some(RegValue::Bytes(palette))),
                (ACCENT, "AccentColorMenu", u32_of(abgr(c))),
                (ACCENT, "StartColorMenu", u32_of(abgr(start))),
                (DWM, "AccentColor", u32_of(abgr(c))),
                (
                    DWM,
                    "ColorizationColor",
                    u32_of(argb(c, COLORIZATION_ALPHA)),
                ),
                (
                    DWM,
                    "ColorizationAfterglow",
                    u32_of(argb(c, COLORIZATION_ALPHA)),
                ),
                // or Windows would pick its own over this one
                (DESKTOP, "AutoColorization", u32_of(0)),
            ]);
        }
        Some(Accent::Automatic) => out.push((DESKTOP, "AutoColorization", u32_of(1))),
        None => {}
    }
    out
}

fn write_one(key: &str, name: &str, value: Option<&RegValue>) -> Result<(), SceneError> {
    let k = CURRENT_USER.create(key).map_err(err(key))?;
    match value {
        Some(RegValue::U32(v)) => k.set_u32(name, *v),
        Some(RegValue::Bytes(b)) => k.set_bytes(name, Type::Bytes, b),
        // a value that is already missing is fine
        None => k.remove_value(name).or(Ok(())),
    }
    .map_err(err(name))
}

/// Puts every value of the snapshot back, as far as it can.
fn put_back(before: &ThemeBefore) -> Result<(), SceneError> {
    let mut first_error = None;
    for saved in &before.values {
        if let Err(e) = write_one(&saved.key, &saved.name, saved.value.as_ref()) {
            first_error.get_or_insert(e);
        }
    }
    first_error.map_or(Ok(()), Err)
}

/// Applies the plan and tells open apps. Returns the state it replaced. When
/// a write fails, the values are put back and nothing changes.
pub fn apply(plan: &ThemePlan) -> Result<ThemeBefore, SceneError> {
    let before = snapshot();
    let old_palette = before
        .values
        .iter()
        .find(|v| v.name == "AccentPalette")
        .and_then(|v| match &v.value {
            Some(RegValue::Bytes(b)) => Some(b.as_slice()),
            _ => None,
        });
    for (key, name, value) in writes(plan, old_palette) {
        if let Err(e) = write_one(key, name, value.as_ref()) {
            let _ = put_back(&before);
            broadcast();
            return Err(e);
        }
    }
    broadcast();
    Ok(before)
}

/// Puts every value back as it was.
pub fn restore(before: &ThemeBefore) -> Result<(), SceneError> {
    let res = put_back(before);
    broadcast();
    res
}

/// Tells every top-level window that the colours changed, the way PowerToys'
/// Light Switch does. An app that hangs is skipped after a moment.
fn broadcast() {
    let what = HSTRING::from("ImmersiveColorSet");
    unsafe {
        SendMessageTimeoutW(
            HWND_BROADCAST,
            WM_SETTINGCHANGE,
            WPARAM(0),
            LPARAM(what.as_ptr() as isize),
            SMTO_ABORTIFHUNG,
            2000,
            None,
        );
        SendMessageTimeoutW(
            HWND_BROADCAST,
            WM_THEMECHANGED,
            WPARAM(0),
            LPARAM(0),
            SMTO_ABORTIFHUNG,
            2000,
            None,
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn colour_layouts() {
        let blue = [0x00, 0x78, 0xd4];
        // the values Windows wrote for its default blue on this machine
        assert_eq!(abgr(blue), 0xffd4_7800);
        assert_eq!(argb(blue, COLORIZATION_ALPHA), 0xc400_78d4);
        assert_eq!(from_abgr(0xffd4_7800), blue);
    }

    #[test]
    fn the_palette_is_32_bytes_around_the_accent() {
        let blue = [0x00, 0x78, 0xd4];
        let p = palette_bytes(blue, PALETTE_LAST);
        assert_eq!(p.len(), 32);
        assert_eq!(&p[12..16], &[0x00, 0x78, 0xd4, 0x00]);
        assert_eq!(&p[28..], &PALETTE_LAST);
        assert!(p.chunks(4).all(|c| c[3] == 0));
    }

    #[test]
    fn writes_only_what_the_plan_names() {
        let modes = ThemePlan {
            apps: Some(ThemeMode::Dark),
            system: Some(ThemeMode::Light),
            ..ThemePlan::default()
        };
        assert_eq!(
            writes(&modes, None),
            vec![
                (PERSONALIZE, "AppsUseLightTheme", Some(RegValue::U32(0))),
                (PERSONALIZE, "SystemUsesLightTheme", Some(RegValue::U32(1))),
            ]
        );
        let auto = ThemePlan {
            accent: Some(Accent::Automatic),
            ..ThemePlan::default()
        };
        assert_eq!(
            writes(&auto, None),
            vec![(DESKTOP, "AutoColorization", Some(RegValue::U32(1)))]
        );
        assert!(writes(&ThemePlan::default(), None).is_empty());
    }

    #[test]
    fn an_exact_accent_writes_every_place_and_turns_off_automatic() {
        let red = [0xc4, 0x2b, 0x1c];
        let mut old = vec![0u8; 32];
        old[28..].copy_from_slice(&[1, 2, 3, 0]);
        let plan = ThemePlan {
            accent: Some(Accent::Colour(red)),
            ..ThemePlan::default()
        };
        let w = writes(&plan, Some(&old));
        let get = |key, name| {
            w.iter()
                .find(|(k, n, _)| *k == key && *n == name)
                .and_then(|(_, _, v)| v.clone())
        };
        assert_eq!(get(DWM, "AccentColor"), Some(RegValue::U32(abgr(red))));
        assert_eq!(
            get(ACCENT, "AccentColorMenu"),
            Some(RegValue::U32(abgr(red)))
        );
        assert_eq!(get(DESKTOP, "AutoColorization"), Some(RegValue::U32(0)));
        let Some(RegValue::Bytes(p)) = get(ACCENT, "AccentPalette") else {
            panic!("no palette")
        };
        // the last entry stays as Windows had it
        assert_eq!(&p[28..], &[1, 2, 3, 0]);
        let shade4 = [p[16], p[17], p[18]];
        assert_eq!(
            get(ACCENT, "StartColorMenu"),
            Some(RegValue::U32(abgr(shade4)))
        );
        // every value written is one the snapshot saves
        for (k, n, _) in &w {
            assert!(VALUES.contains(&(*k, *n)), "{k} {n} is not in the snapshot");
        }
    }

    #[test]
    fn reads_the_real_theme() {
        let t = read();
        assert!(colour::parse_hex(&t.accent).is_some(), "{t:?}");
        let before = snapshot();
        assert_eq!(before.values.len(), VALUES.len());
    }
}
