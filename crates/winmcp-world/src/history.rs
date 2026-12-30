//! The undo history: the state each change replaced, so it can be put back.
//!
//! It lives on disk, one file per change in `%LOCALAPPDATA%\WinMCP\history\`,
//! named `u000007.json` for change `u7`. So a later session (a new WinMCP
//! process) can still undo what an earlier one did. Files are written with
//! create-new, so two sessions never overwrite each other's changes.
//!
//! Undo works like a stack: undoing `u3` while `u4` and `u5` exist undoes
//! u5, then u4, then u3, so the state stays consistent. A change that is
//! undone leaves the history. There is no redo yet.

use std::collections::HashSet;
use std::fs::{self, OpenOptions};
use std::io::{self, Write};
use std::path::PathBuf;

use jiff::Timestamp;
use serde::{Deserialize, Serialize};
use winmcp_core::{ChangeInfo, SettingKind};

use crate::com::desktop::{self, IconsBefore};
use crate::scene::theme::{self, ThemeBefore};
use crate::scene::wallpaper::{self, WallpaperBefore};
use crate::scene::{SceneError, keep};

/// Older changes than this are dropped.
pub const KEEP: usize = 50;

/// What a change replaced. Later kinds of change add variants here.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Undo {
    Icons(IconsBefore),
    Wallpaper(WallpaperBefore),
    Theme(ThemeBefore),
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Change {
    pub id: String,
    pub setting: SettingKind,
    pub what: String,
    pub at: Timestamp,
    pub undo: Undo,
}

impl Change {
    pub fn info(&self) -> ChangeInfo {
        ChangeInfo {
            id: self.id.clone(),
            setting: self.setting,
            what: self.what.clone(),
            at: self.at,
        }
    }
}

#[derive(Debug, thiserror::Error)]
pub enum HistoryError {
    #[error("there is nothing to undo")]
    Empty,
    #[error("there is no change {0} to undo. Call `desktop` to see the changes")]
    NoChange(String),
    #[error("the undo history has no folder: LOCALAPPDATA is not set")]
    NoDir,
    #[error("the undo history could not be written: {0}")]
    Io(#[from] io::Error),
}

/// The history in one folder.
#[derive(Debug, Clone)]
pub struct History {
    dir: Option<PathBuf>,
}

impl Default for History {
    /// `%LOCALAPPDATA%\WinMCP\history`.
    fn default() -> Self {
        Self {
            dir: std::env::var_os("LOCALAPPDATA")
                .map(|d| PathBuf::from(d).join("WinMCP").join("history")),
        }
    }
}

fn number(id: &str) -> Option<u32> {
    id.strip_prefix('u')?.parse().ok()
}

fn file_name(n: u32) -> String {
    format!("u{n:06}.json")
}

impl History {
    pub fn at(dir: impl Into<PathBuf>) -> Self {
        Self {
            dir: Some(dir.into()),
        }
    }

    /// Where the copies of old wallpaper pictures go.
    pub fn images(&self) -> Option<PathBuf> {
        self.dir.as_ref().map(|d| d.join("images"))
    }

    /// Deletes the picture copies that no change in the history needs.
    fn sweep(&self) {
        let Some(images) = self.images() else { return };
        let needed: HashSet<PathBuf> = self
            .numbers()
            .into_iter()
            .filter_map(|n| self.load(n))
            .flat_map(|c| match c.undo {
                Undo::Wallpaper(w) => w.monitors.into_iter().filter_map(|m| m.kept).collect(),
                Undo::Icons(_) | Undo::Theme(_) => Vec::new(),
            })
            .collect();
        keep::sweep(&images, &needed);
    }

    fn dir(&self) -> Result<&PathBuf, HistoryError> {
        self.dir.as_ref().ok_or(HistoryError::NoDir)
    }

    /// The numbers of the change files, oldest first.
    fn numbers(&self) -> Vec<u32> {
        let Some(dir) = &self.dir else {
            return Vec::new();
        };
        let Ok(entries) = fs::read_dir(dir) else {
            return Vec::new();
        };
        let mut out: Vec<u32> = entries
            .filter_map(|e| e.ok())
            .filter_map(|e| {
                let name = e.file_name().into_string().ok()?;
                let n = number(name.strip_suffix(".json")?)?;
                (name == file_name(n)).then_some(n)
            })
            .collect();
        out.sort_unstable();
        out
    }

    fn load(&self, n: u32) -> Option<Change> {
        let text = fs::read_to_string(self.dir.as_ref()?.join(file_name(n))).ok()?;
        serde_json::from_str(&text).ok()
    }

    /// Keeps a change, and returns its id.
    pub fn push(
        &self,
        setting: SettingKind,
        what: &str,
        undo: Undo,
    ) -> Result<String, HistoryError> {
        let dir = self.dir()?;
        fs::create_dir_all(dir)?;
        let mut n = self.numbers().last().copied().unwrap_or(0) + 1;
        // another session may take the same number at the same moment
        let file = loop {
            match OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(dir.join(file_name(n)))
            {
                Ok(f) => break f,
                Err(e) if e.kind() == io::ErrorKind::AlreadyExists => n += 1,
                Err(e) => return Err(e.into()),
            }
        };
        let change = Change {
            id: format!("u{n}"),
            setting,
            what: what.to_owned(),
            at: Timestamp::now(),
            undo,
        };
        let json = serde_json::to_vec_pretty(&change).map_err(io::Error::other)?;
        let mut file = file;
        file.write_all(&json)?;

        let numbers = self.numbers();
        for old in numbers.iter().take(numbers.len().saturating_sub(KEEP)) {
            let _ = fs::remove_file(dir.join(file_name(*old)));
        }
        self.sweep();
        Ok(change.id)
    }

    /// The changes that can be undone, oldest first. A file that does not
    /// read is skipped.
    pub fn list(&self) -> Vec<ChangeInfo> {
        self.numbers()
            .into_iter()
            .filter_map(|n| self.load(n))
            .map(|c| c.info())
            .collect()
    }

    /// The changes to undo, newest first: back to `to`, or only the last
    /// change when `to` is None.
    pub fn pending(&self, to: Option<&str>) -> Result<Vec<Change>, HistoryError> {
        let numbers = self.numbers();
        let last = *numbers.last().ok_or(HistoryError::Empty)?;
        let first = match to {
            None => last,
            Some(id) => number(id)
                .filter(|n| numbers.contains(n))
                .ok_or_else(|| HistoryError::NoChange(id.to_owned()))?,
        };
        Ok(numbers
            .into_iter()
            .rev()
            .filter(|n| *n >= first)
            .filter_map(|n| self.load(n))
            .collect())
    }

    /// Drops a change that was undone.
    pub fn forget(&self, id: &str) -> Result<(), HistoryError> {
        let n = number(id).ok_or_else(|| HistoryError::NoChange(id.to_owned()))?;
        match fs::remove_file(self.dir()?.join(file_name(n))) {
            Err(e) if e.kind() != io::ErrorKind::NotFound => return Err(e.into()),
            _ => {}
        }
        self.sweep();
        Ok(())
    }
}

/// What an undo did.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Restored {
    /// A note for each part it could not put back.
    pub notes: Vec<String>,
    /// True when a later try could put those parts back, such as a monitor
    /// that is not plugged in. The change then stays in the history.
    pub retry: bool,
}

/// Puts back what `change` replaced.
pub fn undo(change: &Change) -> Result<Restored, SceneError> {
    crate::com::join_mta();
    Ok(match &change.undo {
        // an icon that is gone is gone: there is nothing to retry
        Undo::Icons(before) => Restored {
            notes: desktop::restore(before)?,
            retry: false,
        },
        Undo::Wallpaper(before) => {
            let (notes, retry) = wallpaper::restore(before)?;
            Restored { notes, retry }
        }
        // the registry takes every value back, or none
        Undo::Theme(before) => {
            theme::restore(before)?;
            Restored::default()
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::com::desktop::Placed;

    fn temp() -> (History, PathBuf) {
        let dir = std::env::temp_dir().join(format!(
            "winmcp-history-{}-{}",
            std::process::id(),
            Timestamp::now().as_nanosecond()
        ));
        (History::at(&dir), dir)
    }

    fn icons(x: i32) -> Undo {
        Undo::Icons(IconsBefore {
            flags: 4,
            placed: vec![Placed {
                key: "::{645FF040-5081-101B-9F08-00AA002F954E}".into(),
                name: "Recycle Bin".into(),
                x,
                y: 2,
            }],
        })
    }

    #[test]
    fn push_list_and_undo_order() {
        let (h, dir) = temp();
        assert!(matches!(h.pending(None), Err(HistoryError::Empty)));
        for x in 1..=3 {
            h.push(SettingKind::DesktopIcons, &format!("move {x}"), icons(x))
                .unwrap();
        }
        let ids: Vec<_> = h.list().into_iter().map(|c| c.id).collect();
        assert_eq!(ids, ["u1", "u2", "u3"]);

        let last: Vec<_> = h.pending(None).unwrap().into_iter().map(|c| c.id).collect();
        assert_eq!(last, ["u3"]);
        let back: Vec<_> = h
            .pending(Some("u2"))
            .unwrap()
            .into_iter()
            .map(|c| c.id)
            .collect();
        assert_eq!(back, ["u3", "u2"]);
        assert!(matches!(
            h.pending(Some("u9")),
            Err(HistoryError::NoChange(_))
        ));
        assert!(matches!(
            h.pending(Some("x")),
            Err(HistoryError::NoChange(_))
        ));

        h.forget("u3").unwrap();
        h.forget("u3").unwrap();
        assert_eq!(h.list().len(), 2);
        // a later session reads the same files
        let again = History::at(&dir);
        assert_eq!(again.pending(None).unwrap()[0].undo, icons(2));
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn keeps_the_last_changes() {
        let (h, dir) = temp();
        for x in 0..KEEP as i32 + 3 {
            h.push(SettingKind::DesktopIcons, "move", icons(x)).unwrap();
        }
        let list = h.list();
        assert_eq!(list.len(), KEEP);
        assert_eq!(list[0].id, "u4");
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn a_broken_file_is_skipped() {
        let (h, dir) = temp();
        h.push(SettingKind::Wallpaper, "a", icons(0)).unwrap();
        // u2 is there, but it does not read
        fs::write(dir.join(file_name(2)), "not json").unwrap();
        assert_eq!(h.push(SettingKind::Wallpaper, "b", icons(1)).unwrap(), "u3");
        assert_eq!(h.list().len(), 2);
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn copies_go_with_their_change() {
        let (h, dir) = temp();
        let images = h.images().unwrap();
        fs::create_dir_all(&images).unwrap();
        let kept = images.join("0123.png");
        fs::write(&kept, "picture").unwrap();
        fs::write(images.join("orphan.png"), "old").unwrap();
        let undo = Undo::Wallpaper(WallpaperBefore {
            monitors: vec![crate::scene::wallpaper::MonitorWallpaper {
                device_path: "d".into(),
                path: Some(r"C:\gone.jpg".into()),
                kept: Some(kept.clone()),
            }],
            position: winmcp_core::WallpaperPosition::Fill,
            background: "#000000".into(),
            slideshow: None,
        });
        let id = h.push(SettingKind::Wallpaper, "set", undo).unwrap();
        assert!(kept.is_file());
        assert!(!images.join("orphan.png").exists());
        h.forget(&id).unwrap();
        assert!(!kept.exists());
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn no_folder() {
        let h = History { dir: None };
        assert!(matches!(
            h.push(SettingKind::Wallpaper, "a", icons(0)),
            Err(HistoryError::NoDir)
        ));
        assert!(h.list().is_empty());
    }
}
