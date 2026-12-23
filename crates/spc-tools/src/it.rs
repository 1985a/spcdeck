//! Impulse Tracker (.it) export: the song's own samples, one instrument per sample
//! with the SNES envelope (ADSR/GAIN) rebuilt as a volume envelope, and the notes
//! laid out on patterns. The loop of the song becomes a jump back in the order
//! list, so trackers (OpenMPT, Schism Tracker, MilkyTracker…) play it forever.
//!
//! Timing: speed 6 (ticks per row) and a tempo derived from the song's BPM so a
//! beat spans a whole number of rows. Notes off the row grid use the note-delay
//! command (SDx), which gives 1/6-row precision.

use spcdeck_i18n::tr;
use crate::analysis::{Analysis, NoteEvent};
use spc_core::brr::DecodedSample;
use spc_core::{Tags, SAMPLE_RATE};
use std::collections::BTreeMap;

const SPEED: u32 = 6;
const NOTE_CUT: u8 = 254;
/// Channel used for B (jump) / C (break) commands, after the 8 voices.
const CONTROL_CH: usize = 8;
const CHANNELS: usize = 9;

#[derive(Clone, Debug, Default)]
pub struct ItOptions {
    /// Override the tempo used to lay out rows (defaults to the analyzed BPM, else 120).
    pub bpm: Option<f64>,
    /// Voices to leave out (bit n = voice n).
    pub skip_voices: u8,
}

/// Summary of what was written.
#[derive(Clone, Debug)]
pub struct ItInfo {
    pub instruments: usize,
    pub patterns: usize,
    pub notes: usize,
    pub tempo: u8,
    pub rows_per_beat: u32,
    /// Order the song jumps back to at the end (the start of its loop).
    pub loop_order: Option<usize>,
}

#[derive(Clone, Copy, Default, PartialEq, Debug)]
struct Cell {
    note: Option<u8>,
    ins: u8,
    vol: Option<u8>,
    cmd: Option<(u8, u8)>,
}

/// Hardware envelope rates: samples between steps (0 = never).
const RATES: [u32; 32] = [0, 2048, 1536, 1280, 1024, 768, 640, 512, 384, 320, 256, 192, 160, 128, 96, 80, 64, 48, 40, 32, 24, 20, 16, 12, 10, 8, 6, 5, 4, 3, 2, 1];

/// The envelope level (0..=0x7FF) after key-on, sampled every `step` output samples
/// for at most `max` samples. Decreasing GAIN modes start from full level: drivers
/// set them after the note has started.
fn envelope_curve(adsr1: u8, adsr2: u8, gain: u8, step: f64, max: usize) -> Vec<i32> {
    #[derive(PartialEq)]
    enum Mode {
        Attack,
        Decay,
        Sustain,
    }
    let mut out = Vec::new();
    let mut env: i32 = 0;
    let mut mode = Mode::Attack;
    let adsr = adsr1 & 0x80 != 0;
    let gain_mode = (gain >> 5) & 3;
    if !adsr && gain & 0x80 != 0 && gain_mode < 2 {
        env = 0x7FF;
    } else if !adsr && gain & 0x80 == 0 {
        env = (gain & 0x7F) as i32 * 16;
    }
    // Each tick takes the level in the middle of its span, so an instant attack
    // is already loud on the first tick.
    let mut next = step / 2.0;
    for t in 0..max {
        if t as f64 >= next {
            out.push(env);
            next += step;
        }
        let rate = if adsr {
            match mode {
                Mode::Attack => ((adsr1 & 0x0F) * 2 + 1) as usize,
                Mode::Decay => (((adsr1 >> 4) & 7) * 2 + 16) as usize,
                Mode::Sustain => (adsr2 & 0x1F) as usize,
            }
        } else if gain & 0x80 == 0 {
            env = (gain & 0x7F) as i32 * 16;
            0
        } else {
            (gain & 0x1F) as usize
        };
        let period = RATES[rate];
        if period == 0 || !(t as u32).is_multiple_of(period) {
            continue;
        }
        if adsr {
            match mode {
                Mode::Attack => {
                    env += if rate == 31 { 1024 } else { 32 };
                    if env >= 0x7E0 {
                        mode = Mode::Decay;
                    }
                }
                Mode::Decay | Mode::Sustain => {
                    env -= ((env - 1) >> 8) + 1;
                    if mode == Mode::Decay && (env >> 8) as u8 <= adsr2 >> 5 {
                        mode = Mode::Sustain;
                    }
                }
            }
        } else {
            match gain_mode {
                0 => env -= 32,
                1 => env -= ((env - 1) >> 8) + 1,
                2 => env += 32,
                _ => env += if env < 0x600 { 32 } else { 8 },
            }
        }
        env = env.clamp(0, 0x7FF);
        if env == 0 && mode != Mode::Attack {
            out.push(0);
            break;
        }
    }
    out
}

/// IT volume envelope nodes (tick, 0..=64), at most 25, that follow `curve`
/// (one value per tick) within the least error.
fn envelope_nodes(curve: &[i32]) -> Vec<(u16, u8)> {
    let mut pts: Vec<(u16, u8)> = curve.iter().enumerate().map(|(i, &e)| (i.min(65535) as u16, ((e * 64 + 0x3FF) / 0x7FF).clamp(0, 64) as u8)).collect();
    // Drop runs of equal values (keep the ends of each run).
    let mut keep: Vec<(u16, u8)> = Vec::new();
    for (i, p) in pts.iter().enumerate() {
        let prev = i.checked_sub(1).map(|j| pts[j].1);
        let nxt = pts.get(i + 1).map(|q| q.1);
        if prev == Some(p.1) && nxt == Some(p.1) {
            continue;
        }
        keep.push(*p);
    }
    pts = keep;
    while pts.len() > 25 {
        // Remove the interior node whose removal changes the shape least.
        let mut best = (f64::MAX, 1);
        for i in 1..pts.len() - 1 {
            let (a, b, c) = (pts[i - 1], pts[i], pts[i + 1]);
            let f = (b.0 - a.0) as f64 / (c.0 - a.0).max(1) as f64;
            let err = (a.1 as f64 + (c.1 as f64 - a.1 as f64) * f - b.1 as f64).abs();
            if err < best.0 {
                best = (err, i);
            }
        }
        pts.remove(best.1);
    }
    if pts.is_empty() {
        pts.push((0, 64));
    }
    pts
}

fn ascii(s: &str, max: usize) -> Vec<u8> {
    let mut out: Vec<u8> = s
        .chars()
        .map(|c| match c {
            'á' | 'à' | 'â' | 'ä' => 'a',
            'é' | 'è' | 'ê' | 'ë' => 'e',
            'í' | 'ì' | 'î' | 'ï' => 'i',
            'ó' | 'ò' | 'ô' | 'ö' => 'o',
            'ú' | 'ù' | 'û' | 'ü' => 'u',
            'Á' => 'A',
            'É' => 'E',
            'Í' => 'I',
            'Ó' => 'O',
            'Ú' => 'U',
            'ñ' => 'n',
            'Ñ' => 'N',
            '—' | '–' => '-',
            '~' => '~',
            c if c.is_ascii() && !c.is_ascii_control() => c,
            _ => '?',
        })
        .map(|c| c as u8)
        .take(max)
        .collect();
    out.resize(max, 0);
    out
}

fn u16le(v: u16, out: &mut Vec<u8>) {
    out.extend_from_slice(&v.to_le_bytes());
}
fn u32le(v: u32, out: &mut Vec<u8>) {
    out.extend_from_slice(&v.to_le_bytes());
}

/// Most common (adsr1, adsr2, gain) of a sample's notes.
fn usual_envelope(notes: &[&NoteEvent]) -> (u8, u8, u8) {
    let mut counts: BTreeMap<(u8, u8, u8), usize> = BTreeMap::new();
    for n in notes {
        *counts.entry((n.adsr1, n.adsr2, n.gain)).or_default() += 1;
    }
    counts.into_iter().max_by_key(|x| x.1).map(|x| x.0).unwrap_or((0x8F, 0xE0, 0))
}

/// Build the .it file. `decoded` holds the song's samples by SRCN (as decoded
/// from the SPC); samples without notes are left out.
pub fn export_it(a: &Analysis, decoded: &BTreeMap<u8, DecodedSample>, tags: &Tags, opts: &ItOptions) -> (Vec<u8>, ItInfo) {
    let bpm = opts.bpm.or(a.bpm).unwrap_or(120.0).clamp(20.0, 400.0);
    // Rows per beat so that tempo = bpm * rows * speed / 24 stays in 32..=255.
    let mut rpb = 4u32;
    while bpm * rpb as f64 * SPEED as f64 / 24.0 > 255.0 && rpb > 1 {
        rpb /= 2;
    }
    while bpm * (rpb as f64) * SPEED as f64 / 24.0 < 32.0 {
        rpb *= 2;
    }
    let tempo = (bpm * rpb as f64 * SPEED as f64 / 24.0).round().clamp(32.0, 255.0) as u8;
    let ticks_per_sec = tempo as f64 * 0.4;
    let tick_of = |s: u64| -> u64 { (s as f64 * ticks_per_sec / SAMPLE_RATE as f64).round() as u64 };

    // Song section: intro + one pass of the loop, or up to the end.
    let (song_end, lp) = match a.song_loop {
        Some(l) if l.length > 0 => (l.start + l.length, Some(l)),
        _ => (a.end.unwrap_or(a.analyzed).max(1), None),
    };
    let notes: Vec<&NoteEvent> = a.notes.iter().filter(|n| n.start < song_end && n.end > n.start && opts.skip_voices & (1 << n.voice) == 0).collect();

    // Rows: the loop starts on a row of its own so the jump lands exactly there.
    let loop_row = lp.map(|l| tick_of(l.start) / SPEED as u64);
    let tick_at = |s: u64| -> u64 {
        match lp {
            Some(l) if s >= l.start => loop_row.unwrap() * SPEED as u64 + tick_of(s - l.start),
            Some(_) => tick_of(s).min(loop_row.unwrap() * SPEED as u64),
            None => tick_of(s),
        }
    };
    let total_rows = (tick_at(song_end) as f64 / SPEED as f64).ceil().max(1.0) as u64;

    // Instruments: one per sample with notes, in SRCN order.
    let mut srcns: Vec<u8> = notes.iter().map(|n| n.srcn).collect();
    srcns.sort_unstable();
    srcns.dedup();
    srcns.retain(|s| decoded.get(s).map(|d| d.pcm.len() >= 2).unwrap_or(false));
    let ins_of: BTreeMap<u8, u8> = srcns.iter().enumerate().map(|(i, &s)| (s, i as u8 + 1)).collect();
    // Playback rate that sounds C-5 for each sample.
    let c5: BTreeMap<u8, f64> = srcns
        .iter()
        .map(|&s| {
            let info = a.samples.get(&s);
            let pitched = info.map(|i| !i.percussive && i.base_hz.is_some()).unwrap_or(false);
            let rate = if pitched {
                SAMPLE_RATE as f64 * 261.625_565 / a.base_hz(s)
            } else {
                // Unpitched: its usual pitch plays as C-5.
                let mut p: Vec<u16> = notes.iter().filter(|n| n.srcn == s).map(|n| n.pitch).collect();
                p.sort_unstable();
                SAMPLE_RATE as f64 * p.get(p.len() / 2).copied().unwrap_or(0x1000) as f64 / 4096.0
            };
            (s, rate.clamp(1.0, 9_999_999.0))
        })
        .collect();

    // Events per channel, laid out on the grid.
    let mut grid: Vec<[Cell; CHANNELS]> = vec![[Cell::default(); CHANNELS]; total_rows as usize];
    let mut placed = 0usize;
    let mut sorted = notes.clone();
    sorted.sort_by_key(|n| (n.start, n.voice));
    let place = |grid: &mut Vec<[Cell; CHANNELS]>, tick: u64, ch: usize, cell: Cell| -> bool {
        let row = (tick / SPEED as u64) as usize;
        let Some(r) = grid.get_mut(row) else { return false };
        let old = r[ch];
        let new_is_cut = cell.note == Some(NOTE_CUT);
        if old.note.is_some() {
            // A note wins over a cut; otherwise the first one stays.
            if new_is_cut || old.note != Some(NOTE_CUT) {
                return false;
            }
        }
        let sub = (tick % SPEED as u64) as u8;
        r[ch] = Cell { cmd: if sub > 0 { Some((19, 0xD0 | sub)) } else { None }, ..cell };
        true
    };
    for n in &sorted {
        let Some(&ins) = ins_of.get(&n.srcn) else { continue };
        let rate = SAMPLE_RATE as f64 * n.pitch.max(1) as f64 / 4096.0;
        let note = (60.0 + 12.0 * (rate / c5[&n.srcn]).log2()).round().clamp(0.0, 119.0) as u8;
        let vol = ((n.volume as u32 * 64 + 63) / 127).clamp(1, 64) as u8;
        let ch = n.voice as usize;
        if place(&mut grid, tick_at(n.start), ch, Cell { note: Some(note), ins, vol: Some(vol), cmd: None }) {
            placed += 1;
        }
        let end = n.end.min(song_end);
        let end_tick = if end >= song_end { tick_at(song_end).saturating_sub(1) } else { tick_at(end) };
        place(&mut grid, end_tick, ch, Cell { note: Some(NOTE_CUT), ..Default::default() });
    }

    // Patterns: up to 64 rows (more for very long songs, up to 200), the loop
    // starting a pattern of its own.
    let per_pat = ((total_rows as usize).div_ceil(199)).clamp(64, 200);
    let mut pattern_rows: Vec<(usize, usize)> = Vec::new(); // (first row, rows)
    let split = |from: usize, to: usize, out: &mut Vec<(usize, usize)>| {
        let mut r = from;
        while r < to {
            let n = per_pat.min(to - r);
            out.push((r, n));
            r += n;
        }
    };
    let lr = loop_row.map(|r| r as usize).unwrap_or(0).min(total_rows as usize);
    split(0, lr, &mut pattern_rows);
    let loop_order = lp.map(|_| pattern_rows.len());
    split(lr, total_rows as usize, &mut pattern_rows);
    // Short patterns are padded to 32 rows (the classic minimum) and end with a break.
    let mut patterns: Vec<Vec<u8>> = Vec::new();
    let mut pat_lens = Vec::new();
    let last = pattern_rows.len().saturating_sub(1);
    for (pi, &(first, rows)) in pattern_rows.iter().enumerate() {
        let len = rows.max(32);
        let mut cells: Vec<[Cell; CHANNELS]> = (0..len).map(|i| if i < rows { grid[first + i] } else { [Cell::default(); CHANNELS] }).collect();
        if pi == last {
            if let Some(o) = loop_order {
                cells[rows - 1][CONTROL_CH].cmd = Some((2, o as u8)); // Bxx: jump to the loop
            } else if rows < len {
                cells[rows - 1][CONTROL_CH].cmd = Some((3, 0));
            }
        } else if rows < len || Some(pi + 1) == loop_order && rows < per_pat {
            cells[rows - 1][CONTROL_CH].cmd = Some((3, 0)); // Cxx: next pattern
        }
        let mut data = Vec::new();
        for row in &cells {
            for (ch, c) in row.iter().enumerate() {
                if *c == Cell::default() {
                    continue;
                }
                let mut mask = 0u8;
                if c.note.is_some() {
                    mask |= 1;
                }
                if c.ins > 0 {
                    mask |= 2;
                }
                if c.vol.is_some() {
                    mask |= 4;
                }
                if c.cmd.is_some() {
                    mask |= 8;
                }
                data.push((ch as u8 + 1) | 0x80);
                data.push(mask);
                if let Some(n) = c.note {
                    data.push(n);
                }
                if c.ins > 0 {
                    data.push(c.ins);
                }
                if let Some(v) = c.vol {
                    data.push(v);
                }
                if let Some((cmd, p)) = c.cmd {
                    data.push(cmd);
                    data.push(p);
                }
            }
            data.push(0);
        }
        pat_lens.push(len);
        patterns.push(data);
    }

    // Channel panning from where each voice usually sits.
    let mut pans = [32u8; 64];
    for (v, pan) in pans.iter_mut().enumerate().take(8) {
        let (mut l, mut r) = (0i64, 0i64);
        for n in notes.iter().filter(|n| n.voice as usize == v) {
            l += (n.vol_l as i64).abs();
            r += (n.vol_r as i64).abs();
        }
        if l + r > 0 {
            *pan = (32 + 32 * (r - l) / (l + r)).clamp(0, 64) as u8;
        }
    }
    for p in pans.iter_mut().skip(CHANNELS) {
        *p = 32 | 128; // disabled
    }

    // Message with the song's details.
    let mut message = String::new();
    for (k, v) in [(tr("Juego"), &tags.game), (tr("Titulo"), &tags.title), (tr("Compositor"), &tags.artist), (tr("Dump"), &tags.dumper)] {
        if !v.is_empty() {
            message.push_str(&format!("{k}: {v}\r"));
        }
    }
    message.push_str(tr("Exportado con SPC Deck desde un SPC de SNES.\r"));
    if lp.is_some() {
        message.push_str(tr("La cancion vuelve a su bucle al final (como en la consola).\r"));
    }
    message.push_str(tr("Envolventes rehechas desde ADSR/GAIN; eco y efectos de tono no se exportan."));
    let mut msg = ascii(&message, message.chars().count());
    msg.push(0);

    // Layout.
    let ord_num = patterns.len() + 1;
    let header_len = 192 + ord_num + 4 * (srcns.len() * 2 + patterns.len());
    let msg_off = header_len;
    let ins_off0 = msg_off + msg.len();
    let ins_len = 554;
    let smp_off0 = ins_off0 + ins_len * srcns.len();
    let pat_off0 = smp_off0 + 80 * srcns.len();
    let mut pat_offs = Vec::new();
    let mut off = pat_off0;
    for p in &patterns {
        pat_offs.push(off);
        off += 8 + p.len();
    }
    let mut data_offs = Vec::new();
    for s in &srcns {
        data_offs.push(off);
        off += decoded[s].pcm.len() * 2;
    }

    let mut out = Vec::with_capacity(off);
    out.extend_from_slice(b"IMPM");
    let name = if tags.title.is_empty() { "SPC".to_string() } else { tags.title.clone() };
    out.extend_from_slice(&ascii(&name, 25));
    out.push(0);
    out.push(rpb as u8); // row highlight: beat
    out.push((rpb * 4).min(255) as u8); // bar
    u16le(ord_num as u16, &mut out);
    u16le(srcns.len() as u16, &mut out);
    u16le(srcns.len() as u16, &mut out);
    u16le(patterns.len() as u16, &mut out);
    u16le(0x0214, &mut out); // Cwt/v
    u16le(0x0214, &mut out); // Cmwt
    u16le(1 | 4 | 8, &mut out); // stereo, instruments, linear slides
    u16le(1, &mut out); // song message attached
    out.extend_from_slice(&[128, 48, SPEED as u8, tempo, 128, 0]);
    u16le(msg.len() as u16, &mut out);
    u32le(msg_off as u32, &mut out);
    u32le(0, &mut out);
    out.extend_from_slice(&pans);
    out.extend_from_slice(&[64u8; 64]);
    out.extend((0..patterns.len()).map(|i| i as u8));
    out.push(255);
    for i in 0..srcns.len() {
        u32le((ins_off0 + i * ins_len) as u32, &mut out);
    }
    for i in 0..srcns.len() {
        u32le((smp_off0 + i * 80) as u32, &mut out);
    }
    for &o in &pat_offs {
        u32le(o as u32, &mut out);
    }
    debug_assert_eq!(out.len(), msg_off);
    out.extend_from_slice(&msg);

    // Instruments.
    for (i, &s) in srcns.iter().enumerate() {
        let sn: Vec<&NoteEvent> = notes.iter().filter(|n| n.srcn == s).copied().collect();
        let (a1, a2, g) = usual_envelope(&sn);
        let step = SAMPLE_RATE as f64 / ticks_per_sec;
        let curve = envelope_curve(a1, a2, g, step, SAMPLE_RATE as usize * 12);
        let nodes = envelope_nodes(&curve);
        let start = out.len();
        out.extend_from_slice(b"IMPI");
        out.extend_from_slice(&ascii(&format!("SRC{s:02X}.ITI"), 12));
        out.push(0);
        out.extend_from_slice(&[0, 0, 0]); // NNA cut, no duplicate check
        u16le(0, &mut out); // fadeout
        out.extend_from_slice(&[0, 60]); // pitch-pan separation, center
        out.extend_from_slice(&[128, 32]); // global volume, default pan (unused)
        out.extend_from_slice(&[0, 0]); // random volume/pan
        u16le(0x0214, &mut out);
        out.push(1);
        out.push(0);
        let kind = a.instrument_of(s).map(|g| format!(" {}", g.kind.name())).unwrap_or_default();
        out.extend_from_slice(&ascii(&format!("SRC {s:02X}{kind}"), 26));
        out.extend_from_slice(&[0, 0]); // filter cutoff/resonance (off)
        out.extend_from_slice(&[0, 0]); // MIDI channel/program
        u16le(0xFFFF, &mut out);
        for note in 0..120u8 {
            out.push(note);
            out.push(i as u8 + 1);
        }
        // Volume envelope.
        out.push(1); // on
        out.push(nodes.len() as u8);
        out.extend_from_slice(&[0, 0, 0, 0]);
        for k in 0..25 {
            let (t, y) = nodes.get(k).copied().unwrap_or((0, 0));
            out.push(y);
            u16le(t, &mut out);
        }
        out.push(0);
        // Panning and pitch envelopes: off.
        for _ in 0..2 {
            out.extend_from_slice(&[0, 2, 0, 0, 0, 0]);
            for k in 0..25 {
                out.push(0);
                u16le(if k == 1 { 100 } else { 0 }, &mut out);
            }
            out.push(0);
        }
        out.resize(start + ins_len, 0);
    }
    // Sample headers.
    for (i, &s) in srcns.iter().enumerate() {
        let d = &decoded[&s];
        let looped = d.loop_start.filter(|&l| l < d.pcm.len());
        out.extend_from_slice(b"IMPS");
        out.extend_from_slice(&ascii(&format!("SRC{s:02X}.BRR"), 12));
        out.push(0);
        out.push(64); // global volume
        out.push(1 | 2 | if looped.is_some() { 0x10 } else { 0 });
        out.push(64); // default volume
        let kind = a.instrument_of(s).map(|g| format!(" {}", g.kind.name())).unwrap_or_default();
        out.extend_from_slice(&ascii(&format!("SRC {s:02X}{kind}"), 26));
        out.push(1); // signed
        out.push(32); // default pan (not used)
        u32le(d.pcm.len() as u32, &mut out);
        u32le(looped.unwrap_or(0) as u32, &mut out);
        u32le(if looped.is_some() { d.pcm.len() as u32 } else { 0 }, &mut out);
        u32le(c5[&s].round() as u32, &mut out);
        u32le(0, &mut out);
        u32le(0, &mut out);
        u32le(data_offs[i] as u32, &mut out);
        out.extend_from_slice(&[0, 0, 0, 0]); // no vibrato
    }
    // Patterns.
    for (p, &rows) in patterns.iter().zip(&pat_lens) {
        u16le(p.len() as u16, &mut out);
        u16le(rows as u16, &mut out);
        out.extend_from_slice(&[0, 0, 0, 0]);
        out.extend_from_slice(p);
    }
    // Sample data.
    for s in &srcns {
        for v in &decoded[s].pcm {
            out.extend_from_slice(&v.to_le_bytes());
        }
    }
    let info = ItInfo { instruments: srcns.len(), patterns: patterns.len(), notes: placed, tempo, rows_per_beat: rpb, loop_order };
    (out, info)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::analysis::{analyze, AnalysisOptions};
    use spc_core::brr::decode_sample;
    use spc_core::demo::demo_spc;
    use spc_core::Apu;

    #[test]
    fn envelopes() {
        // Instant attack, sustain at 4/8 held: rises to 64, settles at ~32.
        let c = envelope_curve(0x8F, 0x60, 0, 640.0, 32000 * 4);
        let n = envelope_nodes(&c);
        assert!(n[0].1 >= 62, "{n:?}");
        assert!(n.iter().any(|p| p.1 >= 62), "{n:?}");
        assert!((30..=34).contains(&n.last().unwrap().1), "{n:?}");
        // Direct GAIN: flat.
        let n = envelope_nodes(&envelope_curve(0x00, 0x00, 0x40, 640.0, 32000));
        assert!(n.iter().all(|p| p.1 == 32), "{n:?}");
        // Fades to zero.
        let c = envelope_curve(0x8F, 0x1F, 0, 640.0, 32000 * 12);
        assert_eq!(*c.last().unwrap(), 0);
        assert!(envelope_nodes(&c).len() <= 25);
    }

    #[test]
    fn demo_song_structure() {
        let spc = demo_spc();
        let a = analyze(&spc, &AnalysisOptions::default());
        let apu = Apu::from_spc(&spc);
        let decoded: BTreeMap<u8, DecodedSample> = a
            .samples
            .keys()
            .map(|&s| {
                let (st, lp) = apu.dsp.sample_addresses(&apu.ram, s);
                (s, decode_sample(&apu.ram, st, lp, 4096))
            })
            .collect();
        let (it, info) = export_it(&a, &decoded, &spc.tags, &ItOptions::default());
        assert_eq!(&it[..4], b"IMPM");
        assert_eq!(info.instruments, 2);
        let pats = u16::from_le_bytes([it[38], it[39]]) as usize;
        assert_eq!(pats, info.patterns);
        let ord_num = u16::from_le_bytes([it[32], it[33]]) as usize;
        assert_eq!(it[192 + ord_num - 1], 255);
        // Every offset points at the right block.
        let ins = 192 + ord_num;
        for k in 0..info.instruments {
            let o = u32::from_le_bytes(it[ins + 4 * k..ins + 4 * k + 4].try_into().unwrap()) as usize;
            assert_eq!(&it[o..o + 4], b"IMPI");
            let so = u32::from_le_bytes(it[ins + 4 * (info.instruments + k)..][..4].try_into().unwrap()) as usize;
            assert_eq!(&it[so..so + 4], b"IMPS");
            let data = u32::from_le_bytes(it[so + 72..so + 76].try_into().unwrap()) as usize;
            let len = u32::from_le_bytes(it[so + 48..so + 52].try_into().unwrap()) as usize;
            assert!(data + len * 2 <= it.len());
        }
        let notes = a.notes.iter().filter(|n| n.start < a.song_loop.map(|l| l.start + l.length).unwrap_or(u64::MAX)).count();
        assert!(info.notes * 10 >= notes * 9, "{} of {notes}", info.notes);
    }
}
