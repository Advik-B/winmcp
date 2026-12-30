//! Light or dark mode and the accent colour. See "Theme and accent colour" in
//! the whitepaper.
//!
//! Windows has no write API for these, so this writes the per-user values that
//! Settings itself writes, all in one registry transaction, and then
//! broadcasts WM_SETTINGCHANGE "ImmersiveColorSet" so open apps redraw.

use serde::{Deserialize, Serialize};
use windows::Win32::Foundation::{LPARAM, WPARAM};
use windows::Win32::UI::WindowsAndMessaging::{
    HWND_BROADCAST, SMTO_ABORTIFHUNG, SendMessageTimeoutW, WM_SETTINGCHANGE,
};
use windows::core::HSTRING;
use windows_registry::{CURRENT_USER, Key, Transaction, Type};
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

fn open(tx: &Transaction, path: &str) -> Result<Key, SceneError> {
    CURRENT_USER
        .options()
        .read()
        .write()
        .create()
        .transaction(tx)
        .open(path)
        .map_err(err(path))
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

/// Applies the plan in one transaction and tells open apps. Returns the
/// state it replaced.
pub fn apply(plan: &ThemePlan) -> Result<ThemeBefore, SceneError> {
    let before = snapshot();
    let tx = Transaction::new().map_err(err("Transaction"))?;
    let personalize = open(&tx, PERSONALIZE)?;
    let dwm = open(&tx, DWM)?;
    let accent = open(&tx, ACCENT)?;
    let desktop = open(&tx, DESKTOP)?;
    let light = |m: ThemeMode| u32::from(m == ThemeMode::Light);

    if let Some(m) = plan.apps {
        personalize
            .set_u32("AppsUseLightTheme", light(m))
            .map_err(err("AppsUseLightTheme"))?;
    }
    if let Some(m) = plan.system {
        personalize
            .set_u32("SystemUsesLightTheme", light(m))
            .map_err(err("SystemUsesLightTheme"))?;
    }
    if let Some(on) = plan.accent_on_taskbar {
        personalize
            .set_u32("ColorPrevalence", on.into())
            .map_err(err("ColorPrevalence"))?;
    }
    if let Some(on) = plan.accent_on_title_bars {
        dwm.set_u32("ColorPrevalence", on.into())
            .map_err(err("ColorPrevalence"))?;
    }
    match plan.accent {
        Some(Accent::Colour(c)) => {
            let last = accent
                .get_bytes("AccentPalette")
                .ok()
                .filter(|b| b.len() == 32)
                .map(|b| [b[28], b[29], b[30], b[31]])
                .unwrap_or(PALETTE_LAST);
            let palette = palette_bytes(c, last);
            let start = [palette[16], palette[17], palette[18]];
            accent
                .set_bytes("AccentPalette", Type::Bytes, &palette)
                .map_err(err("AccentPalette"))?;
            accent
                .set_u32("AccentColorMenu", abgr(c))
                .map_err(err("AccentColorMenu"))?;
            accent
                .set_u32("StartColorMenu", abgr(start))
                .map_err(err("StartColorMenu"))?;
            dwm.set_u32("AccentColor", abgr(c))
                .map_err(err("AccentColor"))?;
            dwm.set_u32("ColorizationColor", argb(c, COLORIZATION_ALPHA))
                .map_err(err("ColorizationColor"))?;
            dwm.set_u32("ColorizationAfterglow", argb(c, COLORIZATION_ALPHA))
                .map_err(err("ColorizationAfterglow"))?;
            // or Windows would pick its own over this one
            desktop
                .set_u32("AutoColorization", 0)
                .map_err(err("AutoColorization"))?;
        }
        Some(Accent::Automatic) => {
            desktop
                .set_u32("AutoColorization", 1)
                .map_err(err("AutoColorization"))?;
        }
        None => {}
    }
    tx.commit().map_err(err("commit"))?;
    broadcast();
    Ok(before)
}

/// Puts every value back as it was, in one transaction.
pub fn restore(before: &ThemeBefore) -> Result<(), SceneError> {
    let tx = Transaction::new().map_err(err("Transaction"))?;
    for saved in &before.values {
        let key = open(&tx, &saved.key)?;
        match &saved.value {
            Some(RegValue::U32(v)) => key.set_u32(&saved.name, *v),
            Some(RegValue::Bytes(b)) => key.set_bytes(&saved.name, Type::Bytes, b),
            // it did not exist before; a missing value is fine
            None => key.remove_value(&saved.name).or(Ok(())),
        }
        .map_err(err(&saved.name))?;
    }
    tx.commit().map_err(err("commit"))?;
    broadcast();
    Ok(())
}

/// Tells every top-level window that the colours changed. An app that hangs
/// is skipped after a moment.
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
    fn reads_the_real_theme() {
        let t = read();
        assert!(colour::parse_hex(&t.accent).is_some(), "{t:?}");
        let before = snapshot();
        assert_eq!(before.values.len(), VALUES.len());
    }
}
