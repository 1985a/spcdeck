//! SPC snapshot files: header, ID666 tags (text and binary) and the xid6 extension.

use spcdeck_i18n::{tr, trf};
use std::fmt;

pub const SPC_SIGNATURE: &[u8] = b"SNES-SPC700 Sound File Data";
const MIN_LEN: usize = 0x10180;

/// One xid6 tick is 1/64000 of a second.
pub const XID6_TICKS_PER_SECOND: u32 = 64000;

#[derive(Debug)]
pub enum SpcError {
    TooShort(usize),
    BadSignature,
}

impl fmt::Display for SpcError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            SpcError::TooShort(n) => write!(f, "{}", trf!("archivo SPC demasiado corto ({n} bytes)", n)),
            SpcError::BadSignature => write!(f, "{}", tr("no es un archivo SPC (firma incorrecta)")),
        }
    }
}
impl std::error::Error for SpcError {}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct CpuRegs {
    pub pc: u16,
    pub a: u8,
    pub x: u8,
    pub y: u8,
    pub psw: u8,
    pub sp: u8,
}

/// Song metadata merged from ID666 and xid6.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Tags {
    pub title: String,
    pub game: String,
    pub artist: String,
    pub dumper: String,
    pub comments: String,
    pub date: String,
    pub emulator: u8,
    /// Seconds before fading out (ID666).
    pub play_seconds: Option<u32>,
    /// Fade length in milliseconds (ID666).
    pub fade_ms: Option<u32>,
    /// Voices muted by default (bit n = voice n).
    pub muted_voices: u8,
    pub official_title: String,
    pub publisher: String,
    pub copyright_year: Option<u16>,
    pub ost_disc: Option<u8>,
    pub ost_track: Option<u8>,
    /// xid6 timing, in 1/64000 s ticks.
    pub intro_ticks: Option<u32>,
    pub loop_ticks: Option<u32>,
    pub end_ticks: Option<u32>,
    pub fade_ticks: Option<u32>,
    pub loop_count: Option<u8>,
    pub amp: Option<u32>,
    /// True when the file stored binary (not text) ID666.
    pub binary_id666: bool,
}

/// Host-side DSP automation for a project that exceeds SPC RAM. No executable
/// code is loaded. The project stores the notes, never this derived sequence.
pub struct DspSequence {
    pub writes: Vec<(u64, u8, u8)>,
    pub loop_start: Option<u64>,
    pub end: u64,
}

#[derive(Clone)]
pub(crate) struct Cursor {
    pub data: std::sync::Arc<DspSequence>,
    pub index: usize,
    pub offset: u64,
}
impl Cursor {
    pub fn tick(&mut self, sample: u64, dsp: &mut crate::Dsp) {
        let seq = &self.data;
        let mut t = sample.saturating_sub(self.offset);
        loop {
            while let Some(&(at, r, v)) = seq.writes.get(self.index) {
                if at > t {
                    return;
                }
                dsp.write(r, v);
                self.index += 1;
            }
            let Some(start) = seq.loop_start.filter(|&s| s < seq.end) else { return };
            if t < seq.end {
                return;
            }
            self.offset += seq.end - start;
            t -= seq.end - start;
            self.index = seq.writes.partition_point(|e| e.0 < start);
        }
    }
}

/// A parsed SPC snapshot.
#[derive(Clone)]
pub struct SpcFile {
    pub sequence: Option<std::sync::Arc<DspSequence>>,
    pub script: Option<std::sync::Arc<crate::script700::Program>>,
    pub regs: CpuRegs,
    pub ram: Box<[u8; 0x10000]>,
    pub dsp: [u8; 128],
    /// RAM hidden under the IPL ROM ($FFC0-$FFFF).
    pub extra_ram: [u8; 64],
    pub tags: Tags,
    pub has_id666: bool,
}

impl fmt::Debug for SpcFile {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("SpcFile").field("regs", &self.regs).field("tags", &self.tags).finish()
    }
}

fn cstr(bytes: &[u8]) -> String {
    let end = bytes.iter().position(|&b| b == 0).unwrap_or(bytes.len());
    let raw = &bytes[..end];
    // Most tags are ASCII/Shift-JIS; keep what decodes, map the rest through Latin-1.
    match std::str::from_utf8(raw) {
        Ok(s) => s.trim().to_string(),
        Err(_) => raw.iter().map(|&b| b as char).collect::<String>().trim().to_string(),
    }
}

fn ascii_number(bytes: &[u8]) -> Option<u32> {
    let s: String = bytes.iter().take_while(|&&b| b != 0).map(|&b| b as char).collect();
    let s = s.trim();
    if s.is_empty() {
        None
    } else {
        s.parse().ok()
    }
}

fn le(bytes: &[u8]) -> u32 {
    bytes.iter().rev().fold(0u32, |acc, &b| (acc << 8) | b as u32)
}

/// Decide whether the ID666 block is text or binary (there is no flag for it).
fn id666_is_text(d: &[u8]) -> bool {
    let fields = &d[0xA9..0xB1]; // seconds (3) + fade (5) in the text layout
    let digits_ok = fields.iter().all(|&c| c == 0 || c == b' ' || c.is_ascii_digit());
    if !digits_ok {
        return false;
    }
    // In the binary layout byte $B0 is the first artist character.
    let b0 = d[0xB0];
    if b0 != 0 && !b0.is_ascii_digit() {
        return false;
    }
    // A text date is "MM/DD/YYYY"-like; a binary date has a small day byte.
    let date = &d[0x9E..0xA9];
    let date_textlike = date.iter().all(|&c| c == 0 || c.is_ascii_digit() || c == b'/' || c == b'-' || c == b'.');
    date_textlike || fields.iter().any(|c| c.is_ascii_digit())
}

impl SpcFile {
    pub fn parse(d: &[u8]) -> Result<SpcFile, SpcError> {
        if d.len() < MIN_LEN {
            return Err(SpcError::TooShort(d.len()));
        }
        if &d[..SPC_SIGNATURE.len()] != SPC_SIGNATURE {
            return Err(SpcError::BadSignature);
        }
        let regs = CpuRegs { pc: u16::from_le_bytes([d[0x25], d[0x26]]), a: d[0x27], x: d[0x28], y: d[0x29], psw: d[0x2A], sp: d[0x2B] };
        let mut ram = Box::new([0u8; 0x10000]);
        ram.copy_from_slice(&d[0x100..0x10100]);
        let mut dsp = [0u8; 128];
        dsp.copy_from_slice(&d[0x10100..0x10180]);
        let mut extra_ram = [0u8; 64];
        if d.len() >= 0x10200 {
            extra_ram.copy_from_slice(&d[0x101C0..0x10200]);
        }

        let has_id666 = d[0x23] == 26;
        let mut tags = Tags::default();
        if has_id666 {
            tags.title = cstr(&d[0x2E..0x4E]);
            tags.game = cstr(&d[0x4E..0x6E]);
            tags.dumper = cstr(&d[0x6E..0x7E]);
            tags.comments = cstr(&d[0x7E..0x9E]);
            if id666_is_text(d) {
                tags.date = cstr(&d[0x9E..0xA9]);
                tags.play_seconds = ascii_number(&d[0xA9..0xAC]);
                tags.fade_ms = ascii_number(&d[0xAC..0xB1]);
                tags.artist = cstr(&d[0xB1..0xD1]);
                tags.muted_voices = d[0xD1];
                tags.emulator = d[0xD2];
            } else {
                tags.binary_id666 = true;
                let (day, month, year) = (d[0x9E], d[0x9F], u16::from_le_bytes([d[0xA0], d[0xA1]]));
                if year != 0 {
                    tags.date = format!("{:02}/{:02}/{:04}", month, day, year);
                }
                let secs = le(&d[0xA9..0xAC]);
                let fade = le(&d[0xAC..0xB0]);
                tags.play_seconds = (secs != 0).then_some(secs);
                tags.fade_ms = (fade != 0).then_some(fade);
                tags.artist = cstr(&d[0xB0..0xD0]);
                tags.muted_voices = d[0xD0];
                tags.emulator = d[0xD1];
            }
        }
        if d.len() > 0x10208 && &d[0x10200..0x10204] == b"xid6" {
            parse_xid6(&d[0x10208..], le(&d[0x10204..0x10208]) as usize, &mut tags);
        }
        Ok(SpcFile { sequence: None, script: None, regs, ram, dsp, extra_ram, tags, has_id666 })
    }

    /// Serialize back to an SPC file (text ID666 + xid6 for what doesn't fit).
    pub fn to_bytes(&self) -> Vec<u8> {
        let mut d = vec![0u8; 0x10200];
        d[..33].copy_from_slice(b"SNES-SPC700 Sound File Data v0.30");
        d[0x21] = 26;
        d[0x22] = 26;
        d[0x23] = 26;
        d[0x24] = 30;
        d[0x25..0x27].copy_from_slice(&self.regs.pc.to_le_bytes());
        d[0x27] = self.regs.a;
        d[0x28] = self.regs.x;
        d[0x29] = self.regs.y;
        d[0x2A] = self.regs.psw;
        d[0x2B] = self.regs.sp;
        write_header_tags(&mut d, &self.tags);
        d[0x100..0x10100].copy_from_slice(&self.ram[..]);
        d[0x10100..0x10180].copy_from_slice(&self.dsp);
        d[0x101C0..0x10200].copy_from_slice(&self.extra_ram);
        append_xid6(&mut d, &self.tags, &[]);
        d
    }

    /// Replace the tags of an SPC file, keeping everything else byte for byte
    /// (the snapshot, the reserved areas, and xid6 fields this program doesn't know).
    pub fn rewrite_tags(original: &[u8], tags: &Tags) -> Result<Vec<u8>, SpcError> {
        SpcFile::parse(original)?;
        let mut d = original[..original.len().min(0x10200)].to_vec();
        d.resize(0x10200, 0);
        let keep = if original.len() > 0x10208 && &original[0x10200..0x10204] == b"xid6" {
            let size = le(&original[0x10204..0x10208]) as usize;
            unknown_xid6_chunks(&original[0x10208..], size)
        } else {
            Vec::new()
        };
        write_header_tags(&mut d, tags);
        append_xid6(&mut d, tags, &keep);
        Ok(d)
    }

    /// Song length suggested by the tags: (play time, fade), in seconds.
    pub fn tagged_length(&self) -> Option<(f64, f64)> {
        let t = &self.tags;
        if let (Some(i), Some(l)) = (t.intro_ticks, t.loop_ticks) {
            let loops = t.loop_count.unwrap_or(1).max(1) as f64;
            let play = (i as f64 + l as f64 * loops + t.end_ticks.unwrap_or(0) as f64) / XID6_TICKS_PER_SECOND as f64;
            let fade = t.fade_ticks.map(|f| f as f64 / XID6_TICKS_PER_SECOND as f64);
            return Some((play, fade.or(t.fade_ms.map(|f| f as f64 / 1000.0)).unwrap_or(10.0)));
        }
        t.play_seconds.filter(|&s| s > 0).map(|s| (s as f64, t.fade_ms.unwrap_or(10_000) as f64 / 1000.0))
    }
}

/// Longest prefix of `s` that fits in `max` bytes without splitting a character.
fn clip(s: &str, max: usize) -> &str {
    if s.len() <= max {
        return s;
    }
    let mut end = max;
    while !s.is_char_boundary(end) {
        end -= 1;
    }
    &s[..end]
}

/// Text-format ID666 fields at $2E-$D2.
fn write_header_tags(d: &mut [u8], t: &Tags) {
    d[0x23] = 26;
    for b in &mut d[0x2E..0xD3] {
        *b = 0;
    }
    let mut put = |at: usize, len: usize, s: &str| {
        let b = clip(s, len).as_bytes();
        d[at..at + b.len()].copy_from_slice(b);
    };
    put(0x2E, 32, &t.title);
    put(0x4E, 32, &t.game);
    put(0x6E, 16, &t.dumper);
    put(0x7E, 32, &t.comments);
    put(0x9E, 11, &t.date);
    if let Some(s) = t.play_seconds {
        put(0xA9, 3, &s.min(999).to_string());
    }
    if let Some(f) = t.fade_ms {
        put(0xAC, 5, &f.min(99999).to_string());
    }
    put(0xB1, 32, &t.artist);
    d[0xD1] = t.muted_voices;
    d[0xD2] = t.emulator;
}

const KNOWN_XID6: [u8; 20] = [0x01, 0x02, 0x03, 0x04, 0x05, 0x06, 0x07, 0x10, 0x11, 0x12, 0x13, 0x14, 0x30, 0x31, 0x32, 0x33, 0x34, 0x35, 0x36, 0x00];

/// Raw bytes of the xid6 sub-chunks whose ids are not handled here.
fn unknown_xid6_chunks(d: &[u8], size: usize) -> Vec<Vec<u8>> {
    let end = size.min(d.len());
    let mut p = 0;
    let mut out = Vec::new();
    while p + 4 <= end {
        let id = d[p];
        let ty = d[p + 1];
        let len = u16::from_le_bytes([d[p + 2], d[p + 3]]) as usize;
        let total = if ty == 0 { 4 } else { 4 + ((len + 3) & !3) };
        if p + total > end {
            break;
        }
        if !KNOWN_XID6.contains(&id) {
            out.push(d[p..p + total].to_vec());
        }
        p += total;
    }
    out
}

/// Extended tags for what the header can't hold, plus `keep` (raw chunks).
fn append_xid6(d: &mut Vec<u8>, t: &Tags, keep: &[Vec<u8>]) {
    let mut x = Vec::new();
    let add_str = |x: &mut Vec<u8>, id: u8, s: &str| {
        if s.is_empty() {
            return;
        }
        let mut b = clip(s, 255).as_bytes().to_vec();
        b.push(0);
        x.extend_from_slice(&[id, 1]);
        x.extend_from_slice(&(b.len() as u16).to_le_bytes());
        while !b.len().is_multiple_of(4) {
            b.push(0);
        }
        x.extend_from_slice(&b);
    };
    if t.title.len() > 32 {
        add_str(&mut x, 0x01, &t.title);
    }
    if t.game.len() > 32 {
        add_str(&mut x, 0x02, &t.game);
    }
    if t.artist.len() > 32 {
        add_str(&mut x, 0x03, &t.artist);
    }
    if t.dumper.len() > 16 {
        add_str(&mut x, 0x04, &t.dumper);
    }
    if t.comments.len() > 32 {
        add_str(&mut x, 0x07, &t.comments);
    }
    add_str(&mut x, 0x10, &t.official_title);
    add_str(&mut x, 0x13, &t.publisher);
    if let Some(n) = t.ost_disc {
        x.extend_from_slice(&[0x11, 0, n, 0]);
    }
    if let Some(n) = t.ost_track {
        x.extend_from_slice(&[0x12, 0, 0, n]);
    }
    if let Some(y) = t.copyright_year {
        x.extend_from_slice(&[0x14, 0]);
        x.extend_from_slice(&y.to_le_bytes());
    }
    let add_int = |x: &mut Vec<u8>, id: u8, v: Option<u32>| {
        if let Some(v) = v {
            x.extend_from_slice(&[id, 4, 4, 0]);
            x.extend_from_slice(&v.to_le_bytes());
        }
    };
    add_int(&mut x, 0x30, t.intro_ticks);
    add_int(&mut x, 0x31, t.loop_ticks);
    add_int(&mut x, 0x32, t.end_ticks);
    add_int(&mut x, 0x33, t.fade_ticks);
    add_int(&mut x, 0x36, t.amp);
    if let Some(n) = t.loop_count {
        x.extend_from_slice(&[0x35, 0, n, 0]);
    }
    for c in keep {
        x.extend_from_slice(c);
    }
    if !x.is_empty() {
        d.extend_from_slice(b"xid6");
        d.extend_from_slice(&(x.len() as u32).to_le_bytes());
        d.extend_from_slice(&x);
    }
}

fn parse_xid6(d: &[u8], size: usize, tags: &mut Tags) {
    let end = size.min(d.len());
    let mut p = 0;
    while p + 4 <= end {
        let id = d[p];
        let ty = d[p + 1];
        let len = u16::from_le_bytes([d[p + 2], d[p + 3]]) as usize;
        p += 4;
        let (data, small) = if ty == 0 {
            (&d[0..0], len as u32)
        } else {
            if p + len > end {
                break;
            }
            let data = &d[p..p + len];
            p += (len + 3) & !3;
            (data, 0)
        };
        let text = || cstr(data);
        let int = || if ty == 0 { small } else { le(&data[..data.len().min(4)]) };
        match id {
            0x01 => tags.title = text(),
            0x02 => tags.game = text(),
            0x03 => tags.artist = text(),
            0x04 => tags.dumper = text(),
            0x05 => {
                let v = int();
                if v != 0 {
                    tags.date = format!("{:02}/{:02}/{:04}", (v / 100) % 100, v % 100, v / 10000);
                }
            }
            0x06 => tags.emulator = int() as u8,
            0x07 => tags.comments = text(),
            0x10 => tags.official_title = text(),
            0x11 => tags.ost_disc = Some(int() as u8),
            0x12 => tags.ost_track = Some((int() >> 8) as u8),
            0x13 => tags.publisher = text(),
            0x14 => tags.copyright_year = Some(int() as u16),
            0x30 => tags.intro_ticks = Some(int()),
            0x31 => tags.loop_ticks = Some(int()),
            0x32 => tags.end_ticks = Some(int()),
            0x33 => tags.fade_ticks = Some(int()),
            0x34 => tags.muted_voices = int() as u8,
            0x35 => tags.loop_count = Some(int() as u8),
            0x36 => tags.amp = Some(int()),
            _ => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rewrite_tags_keeps_the_snapshot_and_unknown_fields() {
        let mut orig = crate::demo::demo_spc_bytes();
        orig.truncate(0x10200);
        // An xid6 field this program doesn't know (id 0x50), to be preserved.
        let unknown = [0x50u8, 1, 3, 0, b'a', b'b', 0, 0];
        orig.extend_from_slice(b"xid6");
        orig.extend_from_slice(&(unknown.len() as u32).to_le_bytes());
        orig.extend_from_slice(&unknown);
        let mut t = SpcFile::parse(&orig).unwrap().tags;
        t.title = "Un título bastante largo para un campo de 32 bytes".into();
        t.game = "Juego".into();
        t.play_seconds = Some(123);
        t.fade_ms = Some(4000);
        t.publisher = "Editora".into();
        t.copyright_year = Some(1994);
        t.ost_track = Some(7);
        t.intro_ticks = Some(64000);
        t.loop_ticks = Some(64000 * 30);
        let out = SpcFile::rewrite_tags(&orig, &t).unwrap();
        // Snapshot untouched.
        assert_eq!(out[0x25..0x2E], orig[0x25..0x2E]);
        assert_eq!(out[0x100..0x10200], orig[0x100..0x10200]);
        let back = SpcFile::parse(&out).unwrap();
        assert_eq!(back.tags.title, t.title);
        assert_eq!(back.tags.game, "Juego");
        assert_eq!(back.tags.play_seconds, Some(123));
        assert_eq!(back.tags.fade_ms, Some(4000));
        assert_eq!(back.tags.publisher, "Editora");
        assert_eq!(back.tags.copyright_year, Some(1994));
        assert_eq!(back.tags.ost_track, Some(7));
        assert_eq!(back.tags.loop_ticks, Some(64000 * 30));
        // Unknown chunk carried over.
        assert!(out.windows(unknown.len()).any(|w| w == unknown));
        // Header copy of the long title is cut on a character boundary.
        assert!(std::str::from_utf8(&out[0x2E..0x4E].iter().copied().take_while(|&b| b != 0).collect::<Vec<_>>()).is_ok());
    }
}
