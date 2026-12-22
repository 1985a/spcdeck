//! The playlist and playback position, saved between runs
//! (`~/.local/state/spcdeck/session.json`).

use crate::playlist::{Item, Source};
use serde::{Deserialize, Serialize};
use std::path::PathBuf;

#[derive(Serialize, Deserialize, Default)]
pub struct Session {
    pub items: Vec<Item>,
    pub current: Option<usize>,
    /// Song position in song samples.
    pub position: u64,
}

fn path() -> Option<PathBuf> {
    dirs::state_dir().or_else(dirs::data_local_dir).map(|d| d.join("spcdeck").join("session.json"))
}

impl Session {
    pub fn load() -> Option<Session> {
        let data = std::fs::read(path()?).ok()?;
        serde_json::from_slice(&data).ok()
    }

    /// Save; songs that only live in memory (the built-in demo) are left out.
    pub fn save(items: &[Item], current: Option<usize>, position: u64) {
        let Some(p) = path() else { return };
        let mut kept = Vec::new();
        let mut new_current = None;
        for (i, it) in items.iter().enumerate() {
            if matches!(it.source, Source::Memory(..)) {
                continue;
            }
            if Some(i) == current {
                new_current = Some(kept.len());
            }
            kept.push(it.clone());
        }
        let s = Session { position: if new_current.is_some() { position } else { 0 }, items: kept, current: new_current };
        if let Some(dir) = p.parent() {
            let _ = std::fs::create_dir_all(dir);
        }
        if let Ok(data) = serde_json::to_vec(&s) {
            let tmp = p.with_extension("tmp");
            if std::fs::write(&tmp, data).is_ok() {
                let _ = std::fs::rename(tmp, p);
            }
        }
    }
}
