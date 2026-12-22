//! On-disk cache of song analyses (`~/.cache/spcdeck/analysis/`), keyed by a
//! hash of the SPC contents, so reopening a song is instant.

use spc_core::SpcFile;
use spc_tools::Analysis;
use std::path::PathBuf;

/// Bump when the analysis format or algorithm changes.
const VERSION: u32 = 7;

/// FNV-1a over the parts of the snapshot that define the music.
pub fn song_key(spc: &SpcFile) -> u64 {
    let mut h: u64 = 0xcbf29ce484222325;
    let mut feed = |bytes: &[u8]| {
        for &b in bytes {
            h ^= b as u64;
            h = h.wrapping_mul(0x100000001b3);
        }
    };
    let r = &spc.regs;
    feed(&[r.pc as u8, (r.pc >> 8) as u8, r.a, r.x, r.y, r.psw, r.sp]);
    feed(&spc.ram[..]);
    feed(&spc.dsp);
    feed(&spc.extra_ram);
    if let Some(seq) = &spc.sequence {
        feed(b"SPC Deck sequence");
        feed(&seq.loop_start.unwrap_or(u64::MAX).to_le_bytes());
        feed(&seq.end.to_le_bytes());
        for &(at, r, v) in &seq.writes {
            feed(&at.to_le_bytes());
            feed(&[r, v]);
        }
    }
    if let Some(s) = &spc.script {
        feed(s.text.as_bytes());
    }
    h
}

fn path_for(key: u64) -> Option<PathBuf> {
    dirs::cache_dir().map(|d| d.join("spcdeck").join("analysis").join(format!("v{VERSION}-{key:016x}.json")))
}

pub fn load(key: u64) -> Option<Analysis> {
    let data = std::fs::read(path_for(key)?).ok()?;
    let a: Analysis = serde_json::from_slice(&data).ok()?;
    a.complete.then_some(a)
}

pub fn store(key: u64, a: &Analysis) {
    if !a.complete {
        return;
    }
    let Some(p) = path_for(key) else { return };
    if let Some(dir) = p.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    if let Ok(data) = serde_json::to_vec(a) {
        // Write then rename so a crash never leaves a half-written file.
        let tmp = p.with_extension("tmp");
        if std::fs::write(&tmp, data).is_ok() {
            let _ = std::fs::rename(tmp, p);
        }
    }
}

pub fn exists(key: u64) -> bool {
    path_for(key).map(|p| p.exists()).unwrap_or(false)
}
