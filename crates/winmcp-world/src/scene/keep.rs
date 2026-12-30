//! Copies of old wallpaper images, so an undo still works after the person
//! deletes or moves the original file.
//!
//! A copy is named by a hash of its bytes, so a picture used in many changes
//! is kept once. When the original is already gone, the copy comes from
//! Windows' own wallpaper cache, which keeps the picture it shows together
//! with the path it came from.

use std::collections::HashSet;
use std::fs;
use std::hash::Hasher;
use std::path::{Path, PathBuf};

use fnv::FnvHasher;

/// Keeps a copy of `source` in `dir`, and returns where. None when neither
/// the file nor Windows' cache has the picture.
pub fn keep(source: &Path, dir: &Path) -> Option<PathBuf> {
    let bytes = fs::read(source)
        .ok()
        .or_else(|| from_windows_cache(cache_dir()?.as_path(), source))?;
    let ext = image::guess_format(&bytes)
        .ok()
        .and_then(|f| f.extensions_str().first().copied())
        .or_else(|| source.extension().and_then(|e| e.to_str()))
        .unwrap_or("img")
        .to_owned();
    let mut h = FnvHasher::default();
    h.write(&bytes);
    let path = dir.join(format!("{:016x}.{ext}", h.finish()));
    if !path.is_file() {
        fs::create_dir_all(dir).ok()?;
        fs::write(&path, &bytes).ok()?;
    }
    Some(path)
}

/// `%APPDATA%\Microsoft\Windows\Themes\TranscodedWallpaperCache`.
fn cache_dir() -> Option<PathBuf> {
    let appdata = std::env::var_os("APPDATA")?;
    Some(
        PathBuf::from(appdata)
            .join(r"Microsoft\Windows\Themes")
            .join("TranscodedWallpaperCache"),
    )
}

/// The picture Windows cached for `source`. Each picture `X` in the cache has
/// a `X.meta` next to it that holds the source path in UTF-16. The format is
/// not documented, so this only searches for the path.
fn from_windows_cache(cache: &Path, source: &Path) -> Option<Vec<u8>> {
    let wanted = source.to_string_lossy().to_lowercase();
    for entry in fs::read_dir(cache).ok()?.flatten() {
        let meta = entry.path();
        if meta.extension().and_then(|e| e.to_str()) != Some("meta") {
            continue;
        }
        let Ok(raw) = fs::read(&meta) else { continue };
        let units: Vec<u16> = raw
            .as_chunks::<2>()
            .0
            .iter()
            .map(|c| u16::from_le_bytes(*c))
            .collect();
        if String::from_utf16_lossy(&units)
            .to_lowercase()
            .contains(&wanted)
        {
            return fs::read(meta.with_extension("")).ok();
        }
    }
    None
}

/// Deletes the copies in `dir` that no change needs any more.
pub fn sweep(dir: &Path, needed: &HashSet<PathBuf>) {
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_file() && !needed.contains(&path) {
            let _ = fs::remove_file(path);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "winmcp-keep-{name}-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    const PNG: &[u8] = b"\x89PNG\r\n\x1a\n not really the rest";

    #[test]
    fn keeps_one_copy_per_picture() {
        let dir = temp("copy");
        let source = dir.join("a picture.jpg");
        fs::write(&source, PNG).unwrap();
        let kept = dir.join("kept");
        let a = keep(&source, &kept).unwrap();
        let b = keep(&source, &kept).unwrap();
        assert_eq!(a, b);
        // named by what the bytes are, not by the source's extension
        assert_eq!(a.extension().unwrap(), "png");
        assert_eq!(fs::read(&a).unwrap(), PNG);
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn finds_a_deleted_picture_in_the_windows_cache() {
        let cache = temp("cache");
        let source = Path::new(r"C:\Users\x\Downloads\Gone.jpg");
        // the meta file holds the path among other UTF-16 bytes
        let mut meta: Vec<u8> = vec![0x26, 0, 0, 0];
        for u in r"c:\users\x\downloads\gone.jpg".encode_utf16() {
            meta.extend(u.to_le_bytes());
        }
        fs::write(cache.join("TranscodedWallpaper_1234.meta"), meta).unwrap();
        fs::write(cache.join("TranscodedWallpaper_1234"), PNG).unwrap();
        assert_eq!(from_windows_cache(&cache, source).as_deref(), Some(PNG));
        assert!(from_windows_cache(&cache, Path::new(r"C:\other.jpg")).is_none());
        let _ = fs::remove_dir_all(cache);
    }

    #[test]
    fn sweep_keeps_what_is_needed() {
        let dir = temp("sweep");
        let (a, b) = (dir.join("a.png"), dir.join("b.png"));
        fs::write(&a, "a").unwrap();
        fs::write(&b, "b").unwrap();
        sweep(&dir, &HashSet::from([a.clone()]));
        assert!(a.is_file());
        assert!(!b.exists());
        let _ = fs::remove_dir_all(dir);
    }
}
