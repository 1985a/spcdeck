//! Playlist: files, folders and .zip archives of SPC files; repeat/shuffle modes.

use spcdeck_i18n::{tr, trf};
use crate::player::Song;
use spc_core::SpcFile;
use std::io::Read;
use std::path::{Path, PathBuf};

#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum Source {
    File(PathBuf),
    ZipEntry(PathBuf, String),
    Archive(PathBuf, String),
    Memory(String, Vec<u8>),
}

#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
pub struct Item {
    pub source: Source,
    pub title: String,
    pub game: String,
    pub artist: String,
    /// Seconds from the tags (if any).
    pub tag_seconds: Option<f64>,
    /// False until the tags have been read (big folders are listed by file name
    /// first and their tags filled in the background).
    #[serde(default = "yes")]
    pub loaded: bool,
}

fn yes() -> bool {
    true
}

/// Tags shown in the list for one song.
pub struct Meta {
    pub title: String,
    pub game: String,
    pub artist: String,
    pub tag_seconds: Option<f64>,
}

/// Read just what the list needs: the header and the xid6 tail of a file
/// (a few hundred bytes instead of 66 KB).
pub fn read_meta(source: &Source) -> Result<Meta, String> {
    let data = match source {
        Source::File(p) => {
            use std::io::{Seek, SeekFrom};
            let mut f = std::fs::File::open(p).map_err(|e| e.to_string())?;
            let len = f.metadata().map_err(|e| e.to_string())?.len() as usize;
            if len < 0x10180 {
                return Err(tr("archivo demasiado corto").into());
            }
            let mut d = vec![0u8; 0x10200];
            f.read_exact(&mut d[..0x100]).map_err(|e| e.to_string())?;
            if len > 0x10200 {
                f.seek(SeekFrom::Start(0x10200)).map_err(|e| e.to_string())?;
                let mut tail = Vec::new();
                f.take(64 * 1024).read_to_end(&mut tail).map_err(|e| e.to_string())?;
                d.extend_from_slice(&tail);
            }
            d
        }
        other => source_bytes(other)?,
    };
    let spc = SpcFile::parse(&data).map_err(|e| e.to_string())?;
    let t = &spc.tags;
    Ok(Meta { title: t.title.clone(), game: t.game.clone(), artist: t.artist.clone(), tag_seconds: spc.tagged_length().map(|(p, f)| p + f) })
}

fn stem_of(name: &str) -> String {
    Path::new(name).file_stem().map(|s| s.to_string_lossy().to_string()).unwrap_or_default()
}

impl Item {
    /// A list entry known only by its name; tags come later.
    pub fn unloaded(source: Source, name: &str) -> Item {
        Item { source, title: stem_of(name), game: String::new(), artist: String::new(), tag_seconds: None, loaded: false }
    }

    pub fn apply_meta(&mut self, m: Meta) {
        if !m.title.is_empty() {
            self.title = m.title;
        }
        self.game = m.game;
        self.artist = m.artist;
        self.tag_seconds = m.tag_seconds;
        self.loaded = true;
    }
}

/// What happens when a song ends.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum Repeat {
    /// Play to the end of the list and stop.
    Off,
    /// Start the list over.
    #[default]
    All,
    /// Repeat the current song.
    One,
}

impl Repeat {
    pub fn name(self) -> &'static str {
        match self {
            Repeat::Off => tr("sin repetir"),
            Repeat::All => tr("repetir lista"),
            Repeat::One => tr("repetir pista"),
        }
    }
    pub fn next(self) -> Self {
        match self {
            Repeat::Off => Repeat::All,
            Repeat::All => Repeat::One,
            Repeat::One => Repeat::Off,
        }
    }
    pub fn key(self) -> &'static str {
        match self {
            Repeat::Off => "off",
            Repeat::All => "all",
            Repeat::One => "one",
        }
    }
    pub fn from_key(k: &str) -> Self {
        match k {
            "off" => Repeat::Off,
            "one" => Repeat::One,
            _ => Repeat::All,
        }
    }
}

#[derive(Default)]
pub struct Playlist {
    pub items: Vec<Item>,
    pub current: Option<usize>,
    pub repeat: Repeat,
    /// Play the list in a random order (each song once per round).
    pub shuffle: bool,
    order: Vec<usize>,
    generation: u64,
    rng: u64,
}

/// Read with 7-Zip over stdout, without extracting paths onto the filesystem.
fn seven(path: &Path, item: Option<&str>) -> Result<Vec<u8>, String> {
    use std::process::{Command, Stdio};
    let mut cmd = Command::new("7z");
    if item.is_some() {
        cmd.args(["x", "-so", "-spd"]);
    } else {
        cmd.args(["l", "-ba", "-slt"]);
    }
    cmd.args(["-p-", "-sccUTF-8", "--"]).arg(path);
    if let Some(n) = item {
        cmd.arg(n);
    }
    let mut child =
        cmd.stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::null()).spawn().map_err(|e| trf!("Se necesita 7-Zip (7z): {e}", e))?;
    let max = if item.is_some() { 1024 * 1024 } else { 16 * 1024 * 1024 };
    let mut data = Vec::new();
    let read = child.stdout.take().unwrap().take(max + 1).read_to_end(&mut data);
    if data.len() as u64 > max || read.is_err() {
        let _ = child.kill();
    }
    let status = child.wait().map_err(|e| e.to_string())?;
    if !status.success() || data.len() as u64 > max {
        return Err(tr("7-Zip no pudo abrir el archivo o excede el límite").into());
    }
    read.map_err(|e| e.to_string())?;
    Ok(data)
}

/// The raw bytes of a song.
pub fn source_bytes(source: &Source) -> Result<Vec<u8>, String> {
    Ok(match source {
        Source::File(p) => std::fs::read(p).map_err(|e| format!("{}: {e}", p.display()))?,
        Source::ZipEntry(p, entry) => {
            let f = std::fs::File::open(p).map_err(|e| format!("{}: {e}", p.display()))?;
            let mut zip = zip::ZipArchive::new(f).map_err(|e| e.to_string())?;
            let mut e = zip.by_name(entry).map_err(|e| e.to_string())?;
            let mut d = Vec::new();
            (&mut e).take(1024 * 1024 + 1).read_to_end(&mut d).map_err(|e| e.to_string())?;
            if d.len() > 1024 * 1024 {
                return Err(tr("Entrada SPC demasiado grande").into());
            }
            d
        }
        Source::Archive(path, name) => seven(path, Some(name))?,
        Source::Memory(_, d) => d.clone(),
    })
}

/// Read and parse a song from wherever it lives.
pub fn load_source(source: &Source) -> Result<Song, String> {
    let (data, name, path) = match source {
        Source::File(p) => (
            std::fs::read(p).map_err(|e| format!("{}: {e}", p.display()))?,
            p.file_stem().unwrap_or_default().to_string_lossy().to_string(),
            Some(p.clone()),
        ),
        Source::ZipEntry(p, entry) => {
            let f = std::fs::File::open(p).map_err(|e| format!("{}: {e}", p.display()))?;
            let mut zip = zip::ZipArchive::new(f).map_err(|e| e.to_string())?;
            let mut e = zip.by_name(entry).map_err(|e| e.to_string())?;
            let mut d = Vec::new();
            (&mut e).take(1024 * 1024 + 1).read_to_end(&mut d).map_err(|e| e.to_string())?;
            if d.len() > 1024 * 1024 {
                return Err(tr("Entrada SPC demasiado grande").into());
            }
            (d, entry.clone(), Some(p.clone()))
        }
        Source::Archive(path, name) => (source_bytes(source)?, name.clone(), Some(path.clone())),
        Source::Memory(n, d) => (d.clone(), n.clone(), None),
    };
    let mut spc = SpcFile::parse(&data).map_err(|e| e.to_string())?;
    if let Source::File(p) = source {
        let parent = p.parent().unwrap_or(Path::new("."));
        let candidates = [p.with_extension("700"), p.with_extension("7se"), parent.join("65816.700"), parent.join("65816.7se")];
        if let Some(script) = candidates.iter().find(|f| f.is_file()) {
            if script.metadata().map_err(|e| e.to_string())?.len() > 1024 * 1024 {
                return Err(tr("Script700 supera 1 MiB").into());
            }
            let data = std::fs::read(script).map_err(|e| e.to_string())?;
            spc.script = Some(spc_core::script700::Program::parse(String::from_utf8_lossy(&data).into_owned())?);
        }
    }
    Ok(Song { path, display_name: name, spc })
}

fn is_spc(name: &str) -> bool {
    let l = name.to_ascii_lowercase();
    l.ends_with(".spc") || l.ends_with(".sp0") || l.ends_with(".sp1") || l.ends_with(".sp2") || l.ends_with(".sp3")
}

impl Item {
    pub fn from_song(source: Source, spc: &SpcFile, fallback: &str) -> Item {
        let t = &spc.tags;
        Item {
            title: if t.title.is_empty() { fallback.to_string() } else { t.title.clone() },
            game: t.game.clone(),
            artist: t.artist.clone(),
            tag_seconds: spc.tagged_length().map(|(p, f)| p + f),
            source,
            loaded: true,
        }
    }
}

impl Playlist {
    pub fn new() -> Self {
        Playlist { rng: 0x2545F4914F6CDD1D ^ std::process::id() as u64, ..Default::default() }
    }

    fn item_from(source: Source, data: &[u8], fallback: String) -> Option<Item> {
        let spc = SpcFile::parse(data).ok()?;
        let t = &spc.tags;
        Some(Item {
            title: if t.title.is_empty() { fallback } else { t.title.clone() },
            game: t.game.clone(),
            artist: t.artist.clone(),
            tag_seconds: spc.tagged_length().map(|(p, f)| p + f),
            source,
            loaded: true,
        })
    }

    /// Add a file, a folder (recursively) or a zip archive. Only names are
    /// listed here (instant even for thousands of files); the tags are read
    /// afterwards (see `Engine`'s tag loader). Returns how many songs were added.
    pub fn add_path(&mut self, path: &Path) -> usize {
        let before = self.items.len();
        self.collect(path);
        self.order.clear();
        self.items.len() - before
    }

    fn collect(&mut self, path: &Path) {
        if path.is_dir() {
            let mut entries: Vec<PathBuf> = match std::fs::read_dir(path) {
                Ok(rd) => rd.filter_map(|e| e.ok().map(|e| e.path())).collect(),
                Err(_) => return,
            };
            entries.sort();
            for e in entries {
                if !e.is_symlink() {
                    self.collect(&e);
                }
            }
        } else if path.extension().map(|e| e.eq_ignore_ascii_case("zip")).unwrap_or(false) {
            self.add_zip(path);
        } else if path.extension().is_some_and(|e| e.eq_ignore_ascii_case("rsn") || e.eq_ignore_ascii_case("7z") || e.eq_ignore_ascii_case("rar")) {
            match seven(path, None) {
                Ok(data) => {
                    let listing = String::from_utf8_lossy(&data);
                    let mut names: Vec<_> = listing.lines().filter_map(|l| l.strip_prefix("Path = ")).filter(|s| is_spc(s)).collect();
                    names.sort_unstable();
                    for n in names {
                        self.items.push(Item::unloaded(Source::Archive(path.to_owned(), n.to_owned()), n));
                    }
                }
                Err(err) => eprintln!("{}: {err}", path.display()),
            }
        } else if is_spc(&path.to_string_lossy()) {
            let name = path.file_name().map(|s| s.to_string_lossy().to_string()).unwrap_or_default();
            self.items.push(Item::unloaded(Source::File(path.to_path_buf()), &name));
        }
    }

    fn add_zip(&mut self, path: &Path) {
        let Ok(f) = std::fs::File::open(path) else { return };
        let Ok(mut zip) = zip::ZipArchive::new(f) else { return };
        let mut names: Vec<String> =
            (0..zip.len()).filter_map(|i| zip.by_index(i).ok().and_then(|e| e.name().ok().map(|n| n.to_string()))).filter(|n| is_spc(n)).collect();
        names.sort();
        for name in names {
            self.items.push(Item::unloaded(Source::ZipEntry(path.to_path_buf(), name.clone()), &name));
        }
    }

    /// Changes whenever the list is emptied (so late tag results can be dropped).
    pub fn generation(&self) -> u64 {
        self.generation
    }

    pub fn add_memory(&mut self, name: &str, data: Vec<u8>) -> bool {
        match Self::item_from(Source::Memory(name.to_string(), data.clone()), &data, name.to_string()) {
            Some(it) => {
                self.items.push(it);
                true
            }
            None => false,
        }
    }

    pub fn load(&self, idx: usize) -> Result<Song, String> {
        let it = self.items.get(idx).ok_or(tr("índice fuera de la lista"))?;
        load_source(&it.source)
    }

    /// Add saved entries without re-reading the files (instant for big lists).
    pub fn add_items(&mut self, items: Vec<Item>) {
        self.items.extend(items);
        self.order.clear();
    }

    pub fn clear(&mut self) {
        self.generation += 1;
        self.items.clear();
        self.current = None;
        self.order.clear();
    }

    /// The song `next_after_finish` would pick, without changing anything.
    pub fn peek_next(&self) -> Option<usize> {
        let n = self.items.len();
        let cur = self.current?;
        if self.repeat == Repeat::One {
            return Some(cur);
        }
        if self.shuffle && self.order.len() == n {
            let p = self.order.iter().position(|&i| i == cur)?;
            return self.order.get(p + 1).copied();
        }
        if cur + 1 < n {
            Some(cur + 1)
        } else if self.repeat == Repeat::All && n > 0 {
            Some(0)
        } else {
            None
        }
    }

    fn rand(&mut self) -> u64 {
        self.rng ^= self.rng << 13;
        self.rng ^= self.rng >> 7;
        self.rng ^= self.rng << 17;
        self.rng
    }

    /// Index to play after the current song finishes, per repeat/shuffle.
    pub fn next_after_finish(&mut self) -> Option<usize> {
        let cur = self.current?;
        if self.repeat == Repeat::One {
            return Some(cur);
        }
        self.advance(false)
    }

    /// Manual "next" (always moves on, wrapping around).
    pub fn next(&mut self) -> Option<usize> {
        self.advance(true)
    }

    pub fn set_shuffle(&mut self, on: bool) {
        self.shuffle = on;
        self.order.clear();
    }

    /// New random order that starts with the current song.
    fn reshuffle(&mut self) {
        let n = self.items.len();
        self.order = (0..n).collect();
        for i in (1..n).rev() {
            let j = (self.rand() % (i as u64 + 1)) as usize;
            self.order.swap(i, j);
        }
        if let Some(cur) = self.current {
            if let Some(p) = self.order.iter().position(|&i| i == cur) {
                self.order.swap(0, p);
            }
        }
    }

    fn advance(&mut self, manual: bool) -> Option<usize> {
        let n = self.items.len();
        if n == 0 {
            return None;
        }
        let cur = self.current.unwrap_or(0);
        let wrap = manual || self.repeat != Repeat::Off;
        if !self.shuffle {
            return if cur + 1 < n {
                Some(cur + 1)
            } else if wrap {
                Some(0)
            } else {
                None
            };
        }
        if self.order.len() != n {
            self.reshuffle();
        }
        let p = self.order.iter().position(|&i| i == cur).unwrap_or(0);
        if p + 1 < n {
            return Some(self.order[p + 1]);
        }
        if !wrap {
            return None;
        }
        // New round in a new order, avoiding the song that just played.
        self.reshuffle();
        if n > 1 {
            let last = self.order.remove(0);
            let k = 1 + (self.rand() % (n as u64 - 1)) as usize;
            self.order.insert(k.min(self.order.len()), last);
        }
        Some(self.order[0])
    }

    pub fn prev(&self) -> Option<usize> {
        let n = self.items.len();
        if n == 0 {
            return None;
        }
        let cur = self.current.unwrap_or(0);
        if self.shuffle && self.order.len() == n {
            let p = self.order.iter().position(|&i| i == cur).unwrap_or(0);
            return Some(self.order[(p + n - 1) % n]);
        }
        Some((cur + n - 1) % n)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn list(n: usize) -> Playlist {
        let mut p = Playlist::new();
        for i in 0..n {
            p.items.push(Item {
                source: Source::Memory(format!("{i}"), vec![]),
                title: format!("{i}"),
                game: String::new(),
                artist: String::new(),
                tag_seconds: None,
                loaded: true,
            });
        }
        p.current = Some(0);
        p
    }

    #[test]
    fn loads_script_and_seven_zip_when_available() {
        let dir = std::env::temp_dir().join(format!("spcdeck-list-{}", std::process::id()));
        std::fs::create_dir(&dir).unwrap();
        let song = dir.join("música 1.spc");
        std::fs::write(&song, spc_core::demo::demo_spc().to_bytes()).unwrap();
        std::fs::write(song.with_extension("700"), "m #3 1\nw 256\nq").unwrap();
        assert!(load_source(&Source::File(song.clone())).unwrap().spc.script.is_some());
        if let Ok(status) = std::process::Command::new("7z")
            .current_dir(&dir)
            .args(["a", "-t7z", "demo.7z", "música 1.spc"])
            .stdout(std::process::Stdio::null())
            .status()
        {
            assert!(status.success());
            let mut list = Playlist::new();
            assert_eq!(list.add_path(&dir.join("demo.7z")), 1);
            let file = list.load(0).unwrap();
            assert!(file.spc.script.is_none());
            assert_eq!(file.spc.ram, spc_core::demo::demo_spc().ram);
        }
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn repeat_modes() {
        let mut p = list(3);
        p.repeat = Repeat::Off;
        p.current = Some(2);
        assert_eq!(p.next_after_finish(), None);
        p.repeat = Repeat::All;
        assert_eq!(p.next_after_finish(), Some(0));
        p.repeat = Repeat::One;
        assert_eq!(p.next_after_finish(), Some(2));
    }

    #[test]
    fn shuffle_plays_each_song_once_per_round() {
        let mut p = list(10);
        p.repeat = Repeat::Off;
        p.set_shuffle(true);
        let mut seen = vec![0usize];
        while let Some(i) = p.next_after_finish() {
            seen.push(i);
            p.current = Some(i);
        }
        let mut sorted = seen.clone();
        sorted.sort();
        assert_eq!(sorted, (0..10).collect::<Vec<_>>());
        assert_ne!(seen, (0..10).collect::<Vec<_>>(), "order should be shuffled");
    }
}
