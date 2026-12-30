//! Colours from a wallpaper: how bright it is, and its main colour as an
//! accent. Also the accent palette, the shades Windows keeps next to the
//! accent colour.
//!
//! Windows does not document how it builds the palette. The shades here step
//! in OKLCH lightness and chroma by the amounts Windows' own palette for its
//! default blue (#0078D4) steps by, so they come out close for other colours.

use std::path::Path;

use image::imageops::FilterType;
use kmeans_colors::{Sort, get_kmeans_hamerly};
use palette::{Clamp, FromColor, IntoColor, Lab, Oklch, Srgb};
use winmcp_core::ThemeMode;

/// The image is scaled down to this edge before it is read. A wallpaper's
/// colours do not need more.
const EDGE: u32 = 160;

/// How many colour clusters to look for.
const CLUSTERS: usize = 8;

/// An accent darker or lighter than this is hard to read on Windows' own
/// surfaces, so it is pulled into this OKLCH lightness range.
const ACCENT_L: (f32, f32) = (0.45, 0.75);

/// Below this Lab chroma a cluster counts as grey.
const GREY: f32 = 12.0;

/// Mean Lab lightness from which a wallpaper counts as light.
const LIGHT_FROM: f32 = 60.0;

/// The OKLCH lightness step and chroma factor of each shade from the
/// accent, lightest first. Index 3 is the accent itself.
const SHADES: [(f32, f32); 7] = [
    (0.327, 0.51),
    (0.205, 0.81),
    (0.079, 1.10),
    (0.0, 1.0),
    (-0.052, 0.96),
    (-0.181, 0.90),
    (-0.298, 0.83),
];

pub type Rgb = [u8; 3];

/// What a wallpaper says about the theme.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Reading {
    /// Light for a bright wallpaper, dark otherwise.
    pub mode: ThemeMode,
    /// Its main colour, made fit for an accent.
    pub accent: Rgb,
}

#[derive(Debug, thiserror::Error)]
#[error("{0} could not be read as an image: {1}")]
pub struct ReadError(pub String, pub String);

/// Reads the wallpaper at `path`.
pub fn read_wallpaper(path: &Path) -> Result<Reading, ReadError> {
    let bad = |e: &dyn std::fmt::Display| ReadError(path.display().to_string(), e.to_string());
    // by its bytes: Windows' own copy of the wallpaper has no extension
    let img = image::ImageReader::open(path)
        .map_err(|e| bad(&e))?
        .with_guessed_format()
        .map_err(|e| bad(&e))?
        .decode()
        .map_err(|e| bad(&e))?
        .resize(EDGE, EDGE, FilterType::Triangle)
        .to_rgb8();
    let lab: Vec<Lab> = img
        .pixels()
        .map(|p| Srgb::new(p[0], p[1], p[2]).into_linear().into_color())
        .collect();
    Ok(read_pixels(&lab))
}

/// The reading of a set of pixels, in Lab.
pub fn read_pixels(lab: &[Lab]) -> Reading {
    if lab.is_empty() {
        return Reading {
            mode: ThemeMode::Dark,
            accent: [0x00, 0x78, 0xd4],
        };
    }
    let mean_l = lab.iter().map(|c| c.l).sum::<f32>() / lab.len() as f32;
    let mode = if mean_l >= LIGHT_FROM {
        ThemeMode::Light
    } else {
        ThemeMode::Dark
    };

    // a fixed seed, so one wallpaper always gives one accent
    let k = CLUSTERS.min(lab.len());
    let result = get_kmeans_hamerly(k, 20, 5.0, false, lab, 0);
    let clusters = Lab::sort_indexed_colors(&result.centroids, &result.indices);
    let chroma = |c: &Lab| (c.a * c.a + c.b * c.b).sqrt();
    // a colour that is both common and vivid, as a person would name it;
    // near black and near white say nothing about the picture's colour
    let vivid = clusters
        .iter()
        .filter(|c| c.centroid.l > 15.0 && c.centroid.l < 95.0 && chroma(&c.centroid) >= GREY)
        .max_by(|a, b| {
            let score = |c: &kmeans_colors::CentroidData<Lab>| c.percentage * chroma(&c.centroid);
            score(a).total_cmp(&score(b))
        });
    let main = vivid
        .or_else(|| {
            clusters
                .iter()
                .max_by(|a, b| a.percentage.total_cmp(&b.percentage))
        })
        .map(|c| c.centroid)
        .unwrap_or(lab[0]);
    Reading {
        mode,
        accent: fit_accent(main),
    }
}

/// Pulls a colour into the lightness range an accent needs.
fn fit_accent(c: Lab) -> Rgb {
    let mut lch = Oklch::from_color(c);
    lch.l = lch.l.clamp(ACCENT_L.0, ACCENT_L.1);
    to_rgb(lch)
}

fn to_rgb(lch: Oklch) -> Rgb {
    let rgb: Srgb = Srgb::from_linear(palette::LinSrgb::from_color(lch).clamp());
    let rgb: Srgb<u8> = rgb.into_format();
    [rgb.red, rgb.green, rgb.blue]
}

fn to_oklch(rgb: Rgb) -> Oklch {
    Oklch::from_color(Srgb::new(rgb[0], rgb[1], rgb[2]).into_linear())
}

/// The seven shades of the accent palette, lightest first. Index 3 is the
/// accent.
pub fn shades(accent: Rgb) -> [Rgb; 7] {
    let base = to_oklch(accent);
    SHADES.map(|(dl, dc)| {
        if dl == 0.0 {
            return accent;
        }
        let mut lch = base;
        lch.l = (base.l + dl).clamp(0.0, 1.0);
        lch.chroma = base.chroma * dc;
        to_rgb(lch)
    })
}

pub fn parse_hex(s: &str) -> Option<Rgb> {
    let hex = s.strip_prefix('#')?;
    if hex.len() != 6 || !hex.is_ascii() {
        return None;
    }
    let n = u32::from_str_radix(hex, 16).ok()?;
    Some([(n >> 16) as u8, (n >> 8) as u8, n as u8])
}

pub fn to_hex(c: Rgb) -> String {
    format!("#{:02x}{:02x}{:02x}", c[0], c[1], c[2])
}

#[cfg(test)]
mod tests {
    use super::*;

    fn lab(rgb: Rgb) -> Lab {
        Srgb::new(rgb[0], rgb[1], rgb[2]).into_linear().into_color()
    }

    #[test]
    fn hex() {
        assert_eq!(parse_hex("#0078d4"), Some([0, 0x78, 0xd4]));
        assert_eq!(to_hex([0, 0x78, 0xd4]), "#0078d4");
        for bad in ["0078d4", "#0078d", "#00x8d4", "#ééé"] {
            assert_eq!(parse_hex(bad), None, "{bad}");
        }
    }

    /// Windows' own palette for its default blue, which the steps come from.
    #[test]
    fn shades_match_windows_for_its_blue() {
        let windows = [
            [0x99, 0xeb, 0xff],
            [0x4c, 0xc2, 0xff],
            [0x00, 0x91, 0xf8],
            [0x00, 0x78, 0xd4],
            [0x00, 0x67, 0xc0],
            [0x00, 0x3e, 0x92],
            [0x00, 0x1a, 0x68],
        ];
        let ours = shades([0x00, 0x78, 0xd4]);
        for (a, b) in ours.iter().zip(windows) {
            // Windows also turns the hue a little, which the steps leave out
            let far = a.iter().zip(b).map(|(x, y)| x.abs_diff(y)).max().unwrap();
            assert!(far <= 40, "{} against {}", to_hex(*a), to_hex(b));
        }
        assert_eq!(ours[3], [0x00, 0x78, 0xd4]);
    }

    #[test]
    fn shades_go_from_light_to_dark() {
        for accent in [[0xc4, 0x2b, 0x1c], [0x10, 0x7c, 0x10], [0x88, 0x17, 0x98]] {
            let l: Vec<f32> = shades(accent).iter().map(|c| to_oklch(*c).l).collect();
            assert!(l.windows(2).all(|w| w[0] > w[1]), "{l:?}");
        }
    }

    #[test]
    fn a_dark_blue_picture_gives_dark_mode_and_a_blue_accent() {
        // mostly night sky, with some bright blue and a few stars
        let mut px = vec![lab([0x0a, 0x10, 0x30]); 700];
        px.extend(vec![lab([0x20, 0x60, 0xd0]); 250]);
        px.extend(vec![lab([0xff, 0xff, 0xff]); 50]);
        let r = read_pixels(&px);
        assert_eq!(r.mode, ThemeMode::Dark);
        let lch = to_oklch(r.accent);
        assert!(
            (220.0..290.0).contains(&lch.hue.into_positive_degrees()),
            "{}",
            to_hex(r.accent)
        );
        assert!(lch.l >= ACCENT_L.0 - 0.01 && lch.l <= ACCENT_L.1 + 0.01);
    }

    #[test]
    fn a_bright_picture_gives_light_mode() {
        let mut px = vec![lab([0xf0, 0xec, 0xe0]); 800];
        px.extend(vec![lab([0xe0, 0x80, 0x20]); 200]);
        let r = read_pixels(&px);
        assert_eq!(r.mode, ThemeMode::Light);
        let hue = to_oklch(r.accent).hue.into_positive_degrees();
        assert!((30.0..90.0).contains(&hue), "{}", to_hex(r.accent));
    }

    #[test]
    fn a_grey_picture_gives_a_grey_accent() {
        let px = vec![lab([0x60, 0x60, 0x60]); 100];
        let r = read_pixels(&px);
        let lch = to_oklch(r.accent);
        assert!(lch.chroma < 0.02, "{}", to_hex(r.accent));
    }
}
