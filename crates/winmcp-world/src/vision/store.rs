//! The vision map cache on disk, so a new session (a new WinMCP process)
//! reuses the maps of the apps it has seen.
//!
//! Each key gets two files in `%LOCALAPPDATA%\WinMCP\vision\`: `<hash>.json`
//! with the key and the elements, and `<hash>.png` with the frame. The person
//! chose to keep everything, text included. Every write goes through
//! [`super::redact`] first, which keeps text that looks sensitive off the
//! disk.

use std::fs;
use std::hash::{Hash, Hasher};
use std::path::{Path, PathBuf};

use fnv::FnvHasher;
use image::RgbImage;
use serde::{Deserialize, Serialize};
use winmcp_core::Element;

use super::cache::{Cached, Key};

#[derive(Serialize, Deserialize)]
struct File {
    key: Key,
    elements: Vec<Element>,
}

/// `%LOCALAPPDATA%\WinMCP\vision`, or None when Windows gives no such folder.
pub fn default_dir() -> Option<PathBuf> {
    std::env::var_os("LOCALAPPDATA").map(|d| PathBuf::from(d).join("WinMCP").join("vision"))
}

/// FNV, not the std hasher: its output must stay the same across Rust
/// releases, or every upgrade would orphan the cache.
fn stem(key: &Key) -> String {
    let mut h = FnvHasher::default();
    key.hash(&mut h);
    format!("{:016x}", h.finish())
}

pub fn load(dir: &Path, key: &Key) -> Option<Cached> {
    let stem = stem(key);
    let text = fs::read_to_string(dir.join(format!("{stem}.json"))).ok()?;
    let file: File = serde_json::from_str(&text).ok()?;
    // a hash collision, or a file from another layout
    if file.key != *key {
        return None;
    }
    let frame = image::open(dir.join(format!("{stem}.png"))).ok()?.to_rgb8();
    if frame.dimensions() != (key.width, key.height) {
        return None;
    }
    Some(Cached {
        frame,
        elements: file.elements,
    })
}

/// Writes the map and its frame. A failed write only loses the cache, so it
/// is reported, not fatal.
pub fn save(dir: &Path, key: &Key, cached: &Cached) -> std::io::Result<()> {
    let mut elements = cached.elements.clone();
    let mut frame: RgbImage = cached.frame.clone();
    super::redact::redact(&mut elements, &mut frame);

    fs::create_dir_all(dir)?;
    let stem = stem(key);
    let json = serde_json::to_string(&File {
        key: key.clone(),
        elements,
    })?;
    // the frame first, so a json file always has its frame next to it
    frame
        .save(dir.join(format!("{stem}.png")))
        .map_err(std::io::Error::other)?;
    fs::write(dir.join(format!("{stem}.json")), json)
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::Rgb;
    use winmcp_core::{Rect, Source};

    fn key() -> Key {
        Key {
            image_path: r"C:\apps\drawn.exe".into(),
            class: "DrawnWindow".into(),
            width: 64,
            height: 32,
            dpi: 144,
            dark: true,
        }
    }

    fn temp_dir(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("winmcp-store-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        dir
    }

    #[test]
    fn round_trips_the_map_and_the_frame() {
        let dir = temp_dir("round");
        let cached = Cached {
            frame: RgbImage::from_pixel(64, 32, Rgb([1, 2, 3])),
            elements: vec![Element {
                id: String::new(),
                role: "control".into(),
                name: "Play".into(),
                rect: Rect {
                    x: 4,
                    y: 5,
                    width: 30,
                    height: 12,
                },
                source: Source::Vision,
                confidence: Some(0.7),
            }],
        };
        save(&dir, &key(), &cached).unwrap();
        let back = load(&dir, &key()).expect("nothing loaded");
        assert_eq!(back.elements, cached.elements);
        assert_eq!(back.frame, cached.frame);

        // another layout misses
        let other = Key { dpi: 96, ..key() };
        assert!(load(&dir, &other).is_none());
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn sensitive_text_never_reaches_the_disk() {
        let dir = temp_dir("redact");
        let email = Element {
            id: String::new(),
            role: "text".into(),
            name: "advik@example.com".into(),
            rect: Rect {
                x: 2,
                y: 2,
                width: 20,
                height: 10,
            },
            source: Source::Vision,
            confidence: Some(0.9),
        };
        let label = Element {
            name: "Inbox".into(),
            rect: Rect {
                x: 30,
                ..email.rect
            },
            ..email.clone()
        };
        let cached = Cached {
            frame: RgbImage::from_pixel(64, 32, Rgb([255, 255, 255])),
            elements: vec![email, label],
        };
        save(&dir, &key(), &cached).unwrap();

        let json = fs::read_to_string(dir.join(format!("{}.json", stem(&key())))).unwrap();
        assert!(!json.contains("example.com"), "{json}");
        let back = load(&dir, &key()).unwrap();
        assert_eq!(back.elements.len(), 1);
        assert_eq!(back.elements[0].name, "Inbox");
        // the email's place is painted over, so the next diff re-reads it
        assert_ne!(*back.frame.get_pixel(5, 5), Rgb([255, 255, 255]));
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn the_stem_is_stable() {
        // changes only if the key's fields change, never with the toolchain
        assert_eq!(stem(&key()), stem(&key()));
        assert_eq!(stem(&key()).len(), 16);
    }
}
