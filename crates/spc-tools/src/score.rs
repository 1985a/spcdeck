//! Quantised study scores, one part per non-percussive SNES voice.
use spcdeck_i18n::{tk, tr, trf};
use crate::{
    notes::{is_black_key, note_name_ascii, pitch_class_name},
    Analysis, Notation,
};
use std::{fmt::Write, io, path::Path};
#[derive(Clone, Copy)]
struct Note {
    on: u64,
    off: u64,
    key: i32,
    voice: u8,
}
/// Collect attacks asked for in one pass, even when the exercise spans several song loops.
pub fn exercise(a: &Analysis, voices: &[u8], start: u64, end: u64) -> Analysis {
    if end == u64::MAX || end <= start {
        return Analysis::default();
    }
    let mut notes: Vec<_> = a
        .attacks(start, end, voices)
        .into_iter()
        .map(|(on, off, n)| {
            let mut item = n.clone();
            item.start = on - start;
            item.end = off - start;
            item
        })
        .collect();
    notes.sort_by_key(|n| (n.start, a.note_number(n), n.voice));
    notes.dedup_by_key(|n| (n.start, a.note_number(n)));
    let mut out = Analysis::from_notes(notes, a.samples.clone(), a.tuning_offsets.clone());
    out.bpm = a.bpm;
    out.end = Some(end.saturating_sub(start));
    out.complete = true;
    out
}

fn quantise(a: &Analysis, transpose: i32) -> (u32, Vec<Note>, u64) {
    let bpm = a.bpm.unwrap_or(120.).clamp(25., 360.);
    let step = |t: u64| (t as f64 * bpm / 480000.).round() as u64;
    let limit = a.song_loop.map(|l| l.start + l.length).or(a.end).unwrap_or(u64::MAX);
    let mut v: Vec<_> = a
        .notes
        .iter()
        .filter(|n| n.start < limit && !a.is_percussive(n))
        .map(|n| {
            let on = step(n.start);
            Note { on, off: step(n.end.min(limit)).max(on + 1), key: (a.note_number(n) + transpose).clamp(12, 119), voice: n.voice }
        })
        .collect();
    v.sort_by_key(|n| (n.voice, n.on));
    v.dedup_by_key(|n| (n.voice, n.on));
    for i in 1..v.len() {
        if v[i].voice == v[i - 1].voice {
            v[i - 1].off = v[i - 1].off.min(v[i].on);
        }
    }
    let duration = v.iter().map(|n| n.off).max().unwrap_or(1).max(if limit < u64::MAX { step(limit) } else { 0 });
    (bpm.round() as u32, v, duration)
}

/// Keep a channel with its hand across short crossings. The median limits the
/// influence of outlying notes. Overlapping ranges need a human decision.
#[derive(Clone, Copy, Debug, Default)]
pub struct Hands {
    pub left: u8,
    pub right: u8,
    pub doubtful: u8,
}
impl Hands {
    pub fn estimate(a: &Analysis) -> Self {
        let mut ranges = Vec::new();
        let mut result = Self::default();
        let mut keys: [Vec<i32>; 8] = Default::default();
        for n in a.notes.iter().filter(|n| n.keyed && !a.is_percussive(n) && n.end > n.start) {
            keys[n.voice as usize].push(a.note_number(n));
        }
        for (v, ks) in keys.iter_mut().enumerate().filter(|(_, k)| !k.is_empty()) {
            ks.sort_unstable();
            let mid = (ks[(ks.len() - 1) / 2] + ks[ks.len() / 2]) / 2;
            ranges.push((mid, 1u8 << v, ks[0], ks[ks.len() - 1]));
            if ks.len() < 3 {
                result.doubtful |= 1 << v;
            }
        }
        ranges.sort();
        let split = ranges
            .windows(2)
            .filter(|pair| pair[1].0 - pair[0].0 >= 5)
            .max_by_key(|pair| 3 * (pair[1].0 - pair[0].0) - (pair[0].0 + pair[1].0 - 120).abs() / 2)
            .map_or(60, |pair| (pair[0].0 + pair[1].0 + 1) / 2);
        for &(mid, bit, lo, hi) in &ranges {
            if mid < split {
                result.left |= bit;
            } else {
                result.right |= bit;
            }
            if (mid - split).abs() <= 2 || lo < split && hi >= split {
                result.doubtful |= bit;
            }
        }
        if result.left == 0 || result.right == 0 {
            result.doubtful |= result.left | result.right;
        }
        result
    }
}

pub fn chord(keys: &[i32], notation: Notation) -> String {
    let Some(bass) = keys.iter().min().map(|k| k.rem_euclid(12)) else { return "—".into() };
    let mut matches = Vec::new();
    let mut mask = 0u16;
    for n in keys {
        mask |= 1 << n.rem_euclid(12);
    }
    for (intervals, kind) in [
        (&[0, 4, 7, 11][..], "maj7"),
        (&[0, 4, 7, 10], "7"),
        (&[0, 3, 7, 10], "m7"),
        (&[0, 4, 7], ""),
        (&[0, 3, 7], "m"),
        (&[0, 3, 6], "dim"),
        (&[0, 5, 7], "sus4"),
        (&[0, 2, 7], "sus2"),
    ] {
        for root in 0..12 {
            let pattern = intervals.iter().fold(0u16, |p, i| p | 1 << ((root + i) % 12));
            if pattern == mask {
                let slash = if root == bass { String::new() } else { format!("/{}", pitch_class_name(bass, notation, false)) };
                matches.push((root != bass, format!("{}{kind}{slash}", pitch_class_name(root, notation, false))));
            }
        }
    }
    matches.sort();
    match &matches[..] {
        [] => "—".into(),
        [(_, only)] => only.clone(),
        [(_, first), (_, second), ..] => format!("{first} o {second} ?"),
    }
}

pub fn tonality(a: &Analysis, notation: Notation, transpose: i32) -> String {
    let mut h = [0f64; 12];
    for n in a.notes.iter().filter(|n| !a.is_percussive(n)) {
        h[(a.note_number(n) + transpose).rem_euclid(12) as usize] += (n.end - n.start) as f64;
    }
    if h.iter().sum::<f64>() == 0. {
        return "—".into();
    }
    let total = h.iter().sum::<f64>();
    let norm_h = h.iter().map(|x| (x - total / 12.).powi(2)).sum::<f64>().sqrt();
    if h.iter().filter(|x| **x > 0.).count() < 3 || norm_h < 1e-6 {
        return tr("Indeterminada").into();
    }
    let mut best = (f64::NEG_INFINITY, String::new());
    let mut second = f64::NEG_INFINITY;
    for (scale, kind) in [
        ([6.35, 2.23, 3.48, 2.33, 4.38, 4.09, 2.52, 5.19, 2.39, 3.66, 2.29, 2.88], tk("mayor")),
        ([6.33, 2.68, 3.52, 5.38, 2.6, 3.53, 2.54, 4.75, 3.98, 2.69, 3.34, 3.17], tk("menor")),
    ] {
        let mean = scale.iter().sum::<f64>() / 12.;
        let norm = scale.iter().map(|s| (s - mean).powi(2)).sum::<f64>().sqrt();
        for r in 0..12 {
            let strength = (0..12).map(|i| h[(r + i) % 12] * (scale[i] - mean)).sum::<f64>() / norm;
            let strength = strength / norm_h;
            if strength > best.0 {
                second = best.0;
                best = (strength, format!("{} {}", pitch_class_name(r as i32, notation, false), tr(kind)));
            } else {
                second = second.max(strength);
            }
        }
    }
    if best.0 < 0.5 || best.0 - second < 0.08 {
        best.1.push_str(" ?");
    }
    best.1
}
/// Avoid inventing a thumb crossing for a phrase beyond a five-finger position.
pub fn finger_hint(key: i32, phrase: &[i32], left: bool) -> Option<i32> {
    let low = *phrase.iter().min()?;
    let high = *phrase.iter().max()?;
    if high - low > 7 || phrase.iter().any(|&k| is_black_key(k)) || high == low {
        return None;
    }
    let digit = finger(key, low, left);
    if key != low && digit == finger(low, low, left) {
        return None;
    }
    Some(digit)
}
/// Five-finger position, moving the thumb with the observed phrase.
pub fn finger(key: i32, low: i32, left: bool) -> i32 {
    let degree = |k: i32| k.div_euclid(12) * 7 + [0, 0, 1, 1, 2, 3, 3, 4, 4, 5, 5, 6][k.rem_euclid(12) as usize];
    let n = (degree(key) - degree(low)).rem_euclid(5);
    if left {
        5 - n
    } else {
        1 + n
    }
}
fn xml(title: &str, bpm: u32, notes: &[Note], duration: u64) -> String {
    let title = title.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;");
    let mut s = format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<score-partwise version=\"4.0\"><work><work-title>{title}</work-title></work><part-list>"
    );
    let parts: Vec<_> = (0..8).filter(|&v| notes.iter().any(|n| n.voice == v)).collect();
    let measures = duration.div_ceil(16);
    for v in &parts {
        let _ = write!(s, "<score-part id=\"P{v}\"><part-name>{}</part-name></score-part>", trf!("Canal {}", v + 1));
    }
    s.push_str("</part-list>");
    for v in parts {
        let ns: Vec<_> = notes.iter().filter(|n| n.voice == v).collect();
        let clef = if ns.iter().map(|n| n.key as i64).sum::<i64>() < 60 * ns.len() as i64 { ("F", 4) } else { ("G", 2) };
        let _ = write!(s, "<part id=\"P{v}\">");
        for bar in 0..measures {
            let mut altered = std::collections::BTreeSet::new();
            let _ = write!(s, "<measure number=\"{}\">", bar + 1);
            if bar == 0 {
                let _=write!(s,"<attributes><divisions>4</divisions><time><beats>4</beats><beat-type>4</beat-type></time><clef><sign>{}</sign><line>{}</line></clef></attributes><direction><direction-type><words>{bpm} BPM</words></direction-type><sound tempo=\"{bpm}\"/></direction>",clef.0,clef.1);
            }
            let mut at = bar * 16;
            let end = at + 16;
            while at < end {
                let cur = ns.get(ns.partition_point(|n| n.off <= at));
                let (pitch, next) = match cur {
                    Some(n) if n.on <= at => (Some(*n), n.off.min(end)),
                    Some(n) => (None, n.on.min(end)),
                    None => (None, end),
                };
                let (dur, kind) =
                    [(16, "whole"), (8, "half"), (4, "quarter"), (2, "eighth"), (1, "16th")].into_iter().find(|(d, _)| *d <= next - at).unwrap();
                s.push_str("<note>");
                if let Some(n) = pitch {
                    let step = pitch_class_name(n.key, Notation::English, true).chars().next().unwrap();
                    let _ = write!(
                        s,
                        "<pitch><step>{step}</step><alter>{}</alter><octave>{}</octave></pitch>",
                        is_black_key(n.key) as u8,
                        n.key / 12 - 1
                    );
                } else {
                    s.push_str("<rest/>");
                }
                let _ = write!(s, "<duration>{dur}</duration>");
                let mut ties = String::new();
                for (tie, active) in [("stop", pitch.is_some_and(|n| n.on < at)), ("start", pitch.is_some_and(|n| at + dur < n.off))] {
                    if active {
                        let _ = write!(s, "<tie type=\"{tie}\"/>");
                        let _ = write!(ties, "<tied type=\"{tie}\"/>");
                    }
                }
                let _ = write!(s, "<type>{kind}</type>");
                if let Some(n) = pitch {
                    let sharp = is_black_key(n.key);
                    let white = n.key - i32::from(sharp);
                    let previous = altered.contains(&white);
                    if n.on == at && previous != sharp {
                        if sharp {
                            s.push_str("<accidental>sharp</accidental>");
                        } else {
                            s.push_str("<accidental>natural</accidental>");
                        }
                    }
                    if sharp {
                        altered.insert(white);
                    } else {
                        altered.remove(&white);
                    }
                }
                if !ties.is_empty() {
                    let _ = write!(s, "<notations>{ties}</notations>");
                }
                s.push_str("</note>");
                at += dur;
            }
            s.push_str("</measure>");
        }
        s.push_str("</part>");
    }
    s.push_str("</score-partwise>");
    s
}

// Printable piano study chart. Each row spans two bars, durations are horizontal bars.
fn pdf(title: &str, bpm: u32, notes: &[Note], duration: u64) -> Vec<u8> {
    let pages = duration.div_ceil(32 * 5);
    let ids = (0..pages).map(|i| format!("{} 0 R", 4 + i * 2)).collect::<Vec<_>>().join(" ");
    let mut objects = vec![
        "<< /Type /Catalog /Pages 2 0 R >>".to_string(),
        format!("<< /Type /Pages /Count {pages} /Kids [{ids}] >>"),
        "<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica /Encoding /WinAnsiEncoding >>".to_string(),
    ];
    let heading = pdf_text(&title.chars().take(43).collect::<String>());
    for p in 0..pages {
        let mut stream=format!("0.06 0.17 0.32 rg BT /F 17 Tf 30 800 Td ({heading}) Tj ET\nBT /F 10 Tf 30 780 Td (SPC Deck    /    Piano    /    4/4    /    {bpm} BPM) Tj ET\nBT /F 10 Tf 498 780 Td ({sheet}) Tj ET\n0.14 0.39 0.67 rg 30 767 534 2 re f\n", sheet = pdf_text(&trf!("Hoja {} de {pages}", p + 1, pages)));
        let legend = pdf_text(tr("El cuadrado indica el ataque. La barra indica la duración. Una flecha prolonga la nota del renglón anterior."));
        let _ = writeln!(stream, "0.24 g BT /F 9 Tf 30 26 Td ({legend}) Tj ET");
        for row in 0..5 {
            let start = (p * 5 + row) * 32;
            if start >= duration {
                break;
            }
            let y = 697 - row as i32 * 145;
            let bar = if start + 16 < duration {
                pdf_text(&trf!("Compases {} y {}", start / 16 + 1, start / 16 + 2))
            } else {
                pdf_text(&trf!("Compás {}", start / 16 + 1))
            };
            let _ = writeln!(stream, "0.35 w 0.76 G 0.2 g BT /F 9 Tf 28 {} Td ({bar}) Tj ET", y + 47);
            for (label, b) in [(pdf_text(tr("Sol")), y), (pdf_text(tr("Fa")), y - 53)] {
                let _ = writeln!(stream, "BT /F 9 Tf 25 {} Td ({label}) Tj ET", b + 10);
                for l in 0..5 {
                    let yy = b + l * 6;
                    let _ = writeln!(stream, "52 {yy} m 564 {yy} l S");
                }
            }
            for j in 0..=8 {
                let x = 52 + j * 64;
                let _ = writeln!(stream, "{} G {x} {} m {x} {} l S", if j % 4 == 0 { "0.3" } else { "0.89" }, y - 53, y + 24);
            }
            for half in 0..2 {
                let begin = start + 16 * half;
                if begin < duration && !notes.iter().any(|n| n.on < begin + 16 && n.off > begin) {
                    let _ = writeln!(stream, "0.4 g BT /F 9 Tf {} {} Td ({}) Tj ET", 165 + half * 256, y - 16, pdf_text(tr("Silencio")));
                }
            }
            for n in notes.iter().filter(|n| n.on < start + 32 && n.off > start) {
                let x = 52 + 16 * n.on.saturating_sub(start);
                let step = n.key / 12 * 7 + [0, 0, 1, 1, 2, 3, 3, 4, 4, 5, 5, 6][(n.key % 12) as usize];
                let yy = if n.key >= 60 { y + (step - 37) * 3 } else { y - 53 + (step - 25) * 3 };
                let width = (52 + 16 * (n.off.min(start + 32) - start) - x).saturating_sub(3);
                let rgb = if n.key >= 60 { "0.06 0.26 0.56" } else { "0.54 0.16 0.12" };
                let _ = writeln!(stream, "{rgb} rg {x} {yy} {width} 1.5 re f");
                if n.on < start {
                    let _ = writeln!(
                        stream,
                        "{x} {} m {} {yy} l {x} {} l h f BT /F 8 Tf {} {} Td ({}) Tj ET",
                        yy - 3,
                        x + 6,
                        yy + 3,
                        x + 1,
                        yy + 4,
                        note_name_ascii(n.key, Notation::English)
                    );
                } else {
                    let _ = writeln!(
                        stream,
                        "{x} {} 5 4 re f BT /F 8 Tf {x} {} Td ({}) Tj ET",
                        yy - 2,
                        yy + 3,
                        note_name_ascii(n.key, Notation::English)
                    );
                }
            }
        }
        objects.push(format!(
            "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 595 842] /Resources << /Font << /F 3 0 R >> >> /Contents {} 0 R >>",
            5 + p * 2
        ));
        objects.push(format!("<< /Length {} >>\nstream\n{}endstream", stream.len(), stream));
    }
    let mut out = "%PDF-1.4\n".to_string();
    let mut xref = format!("xref\n0 {}\n0000000000 65535 f \n", objects.len() + 1);
    for (i, obj) in objects.iter().enumerate() {
        let _ = writeln!(xref, "{:010} 00000 n ", out.len());
        let _ = writeln!(out, "{} 0 obj\n{obj}\nendobj", i + 1);
    }
    let start = out.len();
    let _ = write!(out, "{xref}trailer\n<< /Size {} /Root 1 0 R >>\nstartxref\n{start}\n%%EOF\n", objects.len() + 1);
    out.into_bytes()
}
pub fn save(path: &Path, title: &str, a: &Analysis, transpose: i32) -> io::Result<()> {
    save_at_tempo(path, title, a, transpose, 1.)
}

/// Practice tempo changes the beat indication, keeping note values on the original grid.
pub fn save_at_tempo(path: &Path, title: &str, a: &Analysis, transpose: i32, rate: f64) -> io::Result<()> {
    let (bpm, notes, duration) = quantise(a, transpose);
    let bpm = (bpm as f64 * rate).round().max(1.) as u32;
    if notes.is_empty() {
        return Err(io::Error::other(tr("No hay notas melódicas para la partitura")));
    }
    if duration > 65536 {
        return Err(io::Error::other(tr("Partitura demasiado extensa")));
    }
    let bytes = if path.extension().is_some_and(|e| e.eq_ignore_ascii_case("pdf")) {
        pdf(title, bpm, &notes, duration)
    } else {
        xml(title, bpm, &notes, duration).into_bytes()
    };
    std::fs::write(path, bytes)
}
/// Text for a PDF string with the built-in Helvetica (WinAnsi): parentheses
/// and backslashes escaped, Latin-1 letters as octal codes, the rest as spaces.
fn pdf_text(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        match c {
            '(' | ')' | '\\' => {
                out.push('\\');
                out.push(c);
            }
            ' '..='~' => out.push(c),
            '\u{a0}'..='\u{ff}' => {
                let _ = write!(out, "\\{:03o}", c as u32);
            }
            _ => out.push(' '),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn demo_chords_and_scores() {
        assert_eq!(chord(&[64, 67, 72], Notation::Latin), "Do/Mi");
        assert_eq!(chord(&[72, 55, 64], Notation::English), "C/G");
        assert_eq!(chord(&[60, 64, 67, 72], Notation::English), "C");
        assert!(chord(&[60, 62, 67], Notation::Latin).ends_with('?'));
        assert_eq!(chord(&[], Notation::Latin), "—");
        let a = crate::analyze(&spc_core::demo::demo_spc(), &Default::default());
        let (bpm, n, duration) = quantise(&a, 0);
        assert!(xml("A&B", bpm, &n, duration).contains("A&amp;B"));
        assert!(pdf("Demo", bpm, &n, duration).starts_with(b"%PDF-"));
    }

    fn passage(keys: &[(u8, i32, u64, u64)]) -> Analysis {
        let mut samples = std::collections::BTreeMap::new();
        samples.insert(
            0,
            crate::SampleInfo { srcn: 0, base_hz: Some(261.6256), confidence: 1., looped: true, length: 100, percussive: false, instrument: None },
        );
        let notes = keys
            .iter()
            .map(|&(voice, key, on, off)| crate::NoteEvent {
                voice,
                keyed: true,
                start: on * 4000,
                end: off * 4000,
                noise: voice == 7,
                pitch: (4096. * 2f64.powf((key - 60) as f64 / 12.)).round() as u16,
                ..Default::default()
            })
            .collect();
        let mut a = Analysis::from_notes(notes, samples, Default::default());
        a.bpm = Some(120.);
        a
    }
    #[test]
    fn hands_survive_crossing_and_noise_and_fingering_is_conservative() {
        let a = passage(&[(0, 48, 0, 2), (1, 67, 0, 2), (0, 70, 2, 4), (1, 54, 2, 4), (0, 50, 4, 8), (1, 65, 4, 8), (7, 33, 0, 8)]);
        let h = Hands::estimate(&a);
        assert_eq!((h.left, h.right, h.doubtful), (1, 2, 3));
        assert_eq!(finger_hint(64, &[60, 62, 64, 65, 67], false), Some(3));
        assert_eq!(finger_hint(60, &[60, 62, 64, 65, 67], true), Some(5));
        assert_eq!(finger_hint(60, &[60, 68, 72], true), None);
        assert_eq!(tonality(&passage(&[(7, 48, 0, 1)]), Notation::Latin, 0), "—");
        let scale = passage(&[(0, 60, 0, 8), (0, 64, 8, 12), (0, 67, 12, 16), (0, 60, 16, 24), (7, 35, 0, 60)]);
        assert!(tonality(&scale, Notation::Latin, 0).starts_with("Do mayor"));
        assert!(tonality(&scale, Notation::English, 2).starts_with("D mayor"));
    }

    #[test]
    fn looped_exercise_repeats_only_selected_attacks() {
        let mut a = passage(&[(0, 61, 0, 2), (1, 55, 0, 3), (0, 64, 4, 6), (0, 67, 6, 8), (7, 32, 4, 5)]);
        a.song_loop = Some(crate::LoopInfo { start: 4 * 4000, length: 4 * 4000 });
        let ex = exercise(&a, &[0, 7], 0, 16 * 4000);
        let keys: Vec<_> = ex.notes.iter().map(|n| ex.note_number(n)).collect();
        assert_eq!(keys, [61, 64, 67, 64, 67, 64, 67]);
        let (bpm, notes, duration) = quantise(&ex, 0);
        assert_eq!(duration, 16);
        assert_eq!(notes.len(), keys.len());
        assert_eq!(xml("Ejercicio", bpm, &notes, duration).matches("<pitch>").count(), keys.len());
        assert_eq!(String::from_utf8(pdf("Ejercicio", bpm, &notes, duration)).unwrap().matches(" 5 4 re f").count(), keys.len());
    }

    #[test]
    fn accidentals_rests_and_ties_across_pages() {
        let mut a = passage(&[(0, 61, 0, 4), (0, 60, 4, 8), (0, 66, 15, 19), (0, 69, 159, 166)]);
        a.end = Some(192 * 4000);
        let (bpm, n, duration) = quantise(&a, 0);
        let xml = xml("Prueba", bpm, &n, duration);
        assert_eq!(xml.matches("<measure number=").count(), 12);
        assert_eq!(xml.matches("<accidental>sharp").count(), 2);
        assert_eq!(xml.matches("<accidental>natural").count(), 1);
        assert!(xml.contains("<rest/>"));
        assert_eq!(xml.matches("<tie type=\"start\"").count(), xml.matches("<tie type=\"stop\"").count());
        assert!(xml.matches("<tie type=\"start\"").count() >= 2);
        let score = pdf("Prueba", bpm, &n, duration);
        let text = std::str::from_utf8(&score).unwrap();
        assert_eq!(text.matches("/Type /Page ").count(), 2);
        assert_eq!(text.matches(" 5 4 re f").count(), 4);
        if let Ok(dir) = std::env::var("DECK_SHOTS") {
            std::fs::write(Path::new(&dir).join("pagina.pdf"), score).unwrap();
            std::fs::write(Path::new(&dir).join("pagina.musicxml"), xml).unwrap();
        }
    }
}
