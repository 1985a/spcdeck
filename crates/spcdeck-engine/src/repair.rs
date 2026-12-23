//! Fill in the timing tags (duration, intro, loop) that a SPC file lacks,
//! from the loop the analysis measured. The original is copied to a backup
//! folder first, so a whole batch can be undone.

use crate::cache;
use spc_core::spc_file::XID6_TICKS_PER_SECOND;
use spc_core::{SpcFile, Tags};
use spc_tools::{analyze, Analysis, AnalysisOptions};
use std::path::{Path, PathBuf};

const SR: u64 = 32000;

/// What the tags already have.
pub fn is_complete(t: &Tags) -> bool {
    let has_duration = t.play_seconds.is_some_and(|s| s > 0) || (t.intro_ticks.is_some() && t.loop_ticks.is_some());
    has_duration && t.intro_ticks.is_some() && t.loop_ticks.is_some()
}

/// The tags with what is missing filled from the analysis, or why nothing changes.
pub fn completed_tags(t: &Tags, a: &Analysis) -> Result<Tags, String> {
    let mut n = t.clone();
    let tps = XID6_TICKS_PER_SECOND as u64;
    let has_play = t.play_seconds.is_some_and(|s| s > 0);
    let has_loop = t.intro_ticks.is_some() && t.loop_ticks.is_some();
    if let Some(l) = a.song_loop.filter(|l| l.length > 0) {
        if !has_loop {
            let ticks = |samples: u64| (samples * tps / SR) as u32;
            let (count, end) = match t.play_seconds.filter(|&s| s > 0) {
                // Keep the file's duration exactly: whole loops plus what is left.
                Some(s) => {
                    let play = s as u64 * SR;
                    if l.start + l.length > play + 2 * SR {
                        return Err(format!(
                            "el bucle detectado ({}) no cuadra con la duración del archivo ({})",
                            mmss((l.start + l.length) as f64 / SR as f64),
                            mmss(s as f64)
                        ));
                    }
                    // Nearest whole number of loops, unless that overshoots by more than 2 s.
                    let body = play.saturating_sub(l.start);
                    let mut count = ((body as f64 / l.length as f64).round() as u64).clamp(1, 255);
                    if count > 1 && l.start + count * l.length > play + 2 * SR {
                        count = (body / l.length).clamp(1, 255);
                    }
                    (count, play.saturating_sub(l.start + count * l.length))
                }
                None => (2, 0),
            };
            n.intro_ticks = Some(ticks(l.start));
            n.loop_ticks = Some(ticks(l.length));
            n.loop_count = Some(count as u8);
            n.end_ticks = (end > 0).then(|| ticks(end));
        }
        if !has_play {
            let count = n.loop_count.unwrap_or(2).max(1) as u64;
            n.play_seconds = Some(((l.start + count * l.length) as f64 / SR as f64).ceil() as u32);
        }
        n.fade_ms.get_or_insert(10_000);
    } else if let Some(e) = a.end {
        if has_play {
            return Err("termina sola y ya tenía duración".into());
        }
        n.play_seconds = Some((e as f64 / SR as f64).ceil().max(1.0) as u32);
        n.fade_ms.get_or_insert(1_000);
    } else {
        return Err("no se encontró bucle ni final".into());
    }
    if n == *t {
        return Err("no hay nada que añadir".into());
    }
    Ok(n)
}

/// One line of the report, e.g. "intro 0:05 + bucle 1:02 × 2 · fundido 10 s".
fn mmss(s: f64) -> String {
    format!("{}:{:02}", (s / 60.0) as u32, (s % 60.0) as u32)
}

pub fn describe(t: &Tags) -> String {
    let secs = |ticks: u32| ticks as f64 / XID6_TICKS_PER_SECOND as f64;
    let mut parts = Vec::new();
    if let (Some(i), Some(l)) = (t.intro_ticks, t.loop_ticks) {
        parts.push(format!("intro {} + bucle {} × {}", mmss(secs(i)), mmss(secs(l)), t.loop_count.unwrap_or(1)));
    }
    if let Some(s) = t.play_seconds.filter(|&s| s > 0) {
        parts.push(format!("duración {}", mmss(s as f64)));
    }
    if let Some(f) = t.fade_ms {
        parts.push(format!("fundido {} s", (f as f64 / 1000.0).round()));
    }
    if parts.is_empty() {
        "sin datos".into()
    } else {
        parts.join(" · ")
    }
}

/// The analysis of a song, from the cache when it is there.
pub fn analysis_for(spc: &SpcFile) -> Analysis {
    let key = cache::song_key(spc);
    if let Some(a) = cache::load(key) {
        return a;
    }
    let a = analyze(spc, &AnalysisOptions::default());
    cache::store(key, &a);
    a
}

/// What happened to one file.
#[derive(Clone, Debug, PartialEq)]
pub enum Outcome {
    /// Already had duration, intro and loop.
    Complete,
    /// Written; the text says what was added.
    Fixed { before: String, after: String },
    /// Looked at but left as it was.
    Unchanged(String),
    Failed(String),
}

/// A folder holding the originals of one batch and the list to restore them.
pub struct Backup {
    pub dir: PathBuf,
    count: usize,
}

/// Where backups go: `~/.local/share/spcdeck/respaldos/`.
pub fn backups_root() -> Option<PathBuf> {
    dirs::data_dir().map(|d| d.join("spcdeck").join("respaldos"))
}

const MANIFEST: &str = "lista.tsv";

impl Backup {
    /// A new folder named after the date and time (UTC).
    pub fn new_in(root: &Path) -> std::io::Result<Backup> {
        let secs = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0);
        let mut dir = root.join(stamp(secs));
        let mut k = 1;
        while dir.exists() {
            k += 1;
            dir = root.join(format!("{}-{k}", stamp(secs)));
        }
        std::fs::create_dir_all(&dir)?;
        Ok(Backup { dir, count: 0 })
    }

    /// Copy `original`'s bytes into the folder and note where they came from.
    fn keep(&mut self, original: &Path, bytes: &[u8]) -> std::io::Result<()> {
        use std::io::Write;
        self.count += 1;
        let name = original.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_else(|| "cancion.spc".into());
        let copy = format!("{:05}-{name}", self.count);
        std::fs::write(self.dir.join(&copy), bytes)?;
        let mut f = std::fs::OpenOptions::new().create(true).append(true).open(self.dir.join(MANIFEST))?;
        writeln!(f, "{copy}\t{}", original.display())
    }

    pub fn is_empty(&self) -> bool {
        self.count == 0
    }
}

fn write_atomic(target: &Path, data: &[u8]) -> Result<(), String> {
    let tmp = target.with_extension("spc.tmp");
    std::fs::write(&tmp, data).map_err(|e| format!("{}: {e}", tmp.display()))?;
    std::fs::rename(&tmp, target).map_err(|e| format!("{}: {e}", target.display()))
}

/// Complete the timing tags of one file, keeping its original in `backup`.
pub fn repair_file(path: &Path, backup: &parking_lot::Mutex<Backup>) -> Outcome {
    let original = match std::fs::read(path) {
        Ok(d) => d,
        Err(e) => return Outcome::Failed(e.to_string()),
    };
    let spc = match SpcFile::parse(&original) {
        Ok(s) => s,
        Err(e) => return Outcome::Failed(e.to_string()),
    };
    if is_complete(&spc.tags) {
        return Outcome::Complete;
    }
    let tags = match completed_tags(&spc.tags, &analysis_for(&spc)) {
        Ok(t) => t,
        Err(why) => return Outcome::Unchanged(why),
    };
    let data = match SpcFile::rewrite_tags(&original, &tags) {
        Ok(d) => d,
        Err(e) => return Outcome::Failed(e.to_string()),
    };
    if let Err(e) = backup.lock().keep(path, &original) {
        return Outcome::Failed(format!("no se pudo guardar la copia: {e}"));
    }
    match write_atomic(path, &data) {
        Ok(()) => Outcome::Fixed { before: describe(&spc.tags), after: describe(&tags) },
        Err(e) => Outcome::Failed(e),
    }
}

/// The newest backup folder that still has a list.
pub fn latest_backup(root: &Path) -> Option<PathBuf> {
    let mut dirs: Vec<PathBuf> = std::fs::read_dir(root).ok()?.flatten().map(|e| e.path()).filter(|p| p.join(MANIFEST).exists()).collect();
    dirs.sort();
    dirs.pop()
}

/// Put every original of a backup back in place. Returns the files restored.
pub fn restore(dir: &Path) -> Result<Vec<PathBuf>, String> {
    let list = std::fs::read_to_string(dir.join(MANIFEST)).map_err(|e| e.to_string())?;
    let mut done = Vec::new();
    for line in list.lines() {
        let Some((copy, original)) = line.split_once('\t') else { continue };
        let data = std::fs::read(dir.join(copy)).map_err(|e| format!("{copy}: {e}"))?;
        let target = PathBuf::from(original);
        write_atomic(&target, &data)?;
        done.push(target);
    }
    // Restored once: rename the list so the next undo goes to the batch before.
    let _ = std::fs::rename(dir.join(MANIFEST), dir.join("lista-restaurada.tsv"));
    Ok(done)
}

/// "2026-12-23_10-30-05" from Unix seconds (UTC).
fn stamp(secs: u64) -> String {
    let days = (secs / 86400) as i64;
    let rem = secs % 86400;
    // Civil date from days since 1970-01-01 (Howard Hinnant's algorithm).
    let z = days + 719468;
    let era = z.div_euclid(146097);
    let doe = z - era * 146097;
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = yoe + era * 400 + if m <= 2 { 1 } else { 0 };
    format!("{y:04}-{m:02}-{d:02}_{:02}-{:02}-{:02}", rem / 3600, rem % 3600 / 60, rem % 60)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dates_are_readable() {
        assert_eq!(stamp(0), "1970-01-01_00-00-00");
        assert_eq!(stamp(1_797_984_000 + 3_661), "2026-12-23_01-01-01");
    }

    #[test]
    fn a_song_without_timing_is_completed_and_can_be_undone() {
        let tmp = std::env::temp_dir().join(format!("spcdeck-repair-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&tmp);
        std::fs::create_dir_all(&tmp).unwrap();
        let mut spc = spc_core::demo::demo_spc();
        let t = &mut spc.tags;
        (t.play_seconds, t.fade_ms, t.intro_ticks, t.loop_ticks, t.loop_count, t.end_ticks, t.fade_ticks) = (None, None, None, None, None, None, None);
        let file = tmp.join("demo.spc");
        let bytes = spc.to_bytes();
        std::fs::write(&file, &bytes).unwrap();
        assert!(!is_complete(&SpcFile::parse(&bytes).unwrap().tags));

        let backup = parking_lot::Mutex::new(Backup::new_in(&tmp.join("respaldos")).unwrap());
        let out = repair_file(&file, &backup);
        assert!(matches!(out, Outcome::Fixed { .. }), "{out:?}");
        let fixed = SpcFile::parse(&std::fs::read(&file).unwrap()).unwrap();
        assert!(is_complete(&fixed.tags));
        let a = analysis_for(&fixed);
        let l = a.song_loop.unwrap();
        assert_eq!(fixed.tags.intro_ticks, Some((l.start * 2) as u32));
        assert_eq!(fixed.tags.loop_ticks, Some((l.length * 2) as u32));
        assert_eq!(fixed.tags.loop_count, Some(2));
        assert_eq!(fixed.ram[..], spc.ram[..], "the music is not touched");

        // A complete file is left alone and nothing more is backed up.
        assert_eq!(repair_file(&file, &backup), Outcome::Complete);

        let dir = latest_backup(&tmp.join("respaldos")).unwrap();
        assert_eq!(restore(&dir).unwrap(), vec![file.clone()]);
        assert_eq!(std::fs::read(&file).unwrap(), bytes);
        assert!(latest_backup(&tmp.join("respaldos")).is_none());
        let _ = std::fs::remove_dir_all(&tmp);
    }

    #[test]
    fn an_existing_duration_is_kept_in_whole_loops() {
        let mut a = analysis_for(&spc_core::demo::demo_spc());
        a.song_loop = Some(spc_tools::LoopInfo { start: 32000, length: 32000 * 10 });
        let t = Tags { play_seconds: Some(61), fade_ms: Some(5000), ..Default::default() };
        let n = completed_tags(&t, &a).unwrap();
        assert_eq!((n.play_seconds, n.fade_ms, n.loop_count), (Some(61), Some(5000), Some(6)));
        // 1 s intro + 6 × 10 s = 61 s: nothing left over.
        assert_eq!(n.end_ticks, None);
        // A loop count already in the file does not shorten the song.
        let t = Tags { play_seconds: Some(84), loop_count: Some(1), ..Default::default() };
        let n = completed_tags(&t, &a).unwrap();
        let mut spc = spc_core::demo::demo_spc();
        spc.tags = n.clone();
        assert_eq!(n.loop_count, Some(8));
        assert_eq!(spc.tagged_length().unwrap().0, 84.0);
        // A loop longer than the whole song disagrees with the file: left alone.
        let t = Tags { play_seconds: Some(5), ..Default::default() };
        assert!(completed_tags(&t, &a).unwrap_err().contains("no cuadra"));
    }
}
