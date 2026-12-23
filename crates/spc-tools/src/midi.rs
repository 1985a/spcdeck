//! Standard MIDI File (format 1) export of an analyzed song: one track per DSP voice.

use spcdeck_i18n::{tr, trf};
use crate::analysis::{Analysis, NoteEvent};
use spc_core::{Tags, SAMPLE_RATE};

#[derive(Clone, Debug)]
pub struct MidiOptions {
    /// How many times to write the looping section (ignored if the song has no loop).
    pub loops: u32,
    /// Override the tempo used to lay out bars (defaults to the analyzed BPM, else 120).
    pub bpm: Option<f64>,
    /// Semitones added to every pitched note.
    pub transpose: i32,
    pub ppq: u16,
    /// Voices to leave out (bit n = voice n).
    pub skip_voices: u8,
    /// Use the guessed instrument of each sample (General MIDI program / drum key)
    /// instead of piano for every voice.
    pub instruments: bool,
    /// Play the song's own samples from a bank (SoundFont/SFZ) instead of
    /// General MIDI: sample number → program. Each voice keeps its own
    /// channel (1-8), drums included, at the pitch the sample really plays.
    pub bank: Option<std::collections::BTreeMap<u8, u8>>,
    /// Program for noise notes when `bank` is set.
    pub noise_program: u8,
    /// Named markers (song samples) in the conductor track.
    pub markers: Vec<(u64, String)>,
    /// Leave out what starts after this song sample and cut notes there
    /// (to match an audio render of the same length).
    pub end: Option<u64>,
}

impl Default for MidiOptions {
    fn default() -> Self {
        MidiOptions {
            loops: 1,
            bpm: None,
            transpose: 0,
            ppq: 480,
            skip_voices: 0,
            instruments: true,
            bank: None,
            noise_program: 0,
            markers: Vec::new(),
            end: None,
        }
    }
}

fn vlq(mut v: u32, out: &mut Vec<u8>) {
    let mut buf = [0u8; 5];
    let mut i = 4;
    buf[i] = (v & 0x7F) as u8;
    v >>= 7;
    while v > 0 {
        i -= 1;
        buf[i] = 0x80 | (v & 0x7F) as u8;
        v >>= 7;
    }
    out.extend_from_slice(&buf[i..]);
}

fn meta_text(kind: u8, text: &str, out: &mut Vec<u8>) {
    out.push(0x00);
    out.extend_from_slice(&[0xFF, kind]);
    vlq(text.len() as u32, out);
    out.extend_from_slice(text.as_bytes());
}

fn track_chunk(body: &[u8]) -> Vec<u8> {
    let mut t = b"MTrk".to_vec();
    t.extend_from_slice(&(body.len() as u32 + 4).to_be_bytes());
    t.extend_from_slice(body);
    t.extend_from_slice(&[0x00, 0xFF, 0x2F, 0x00]);
    t
}

/// Notes laid out for `loops` passes through the loop (shifted copies of the loop section).
pub fn unrolled_notes(a: &Analysis, loops: u32) -> Vec<NoteEvent> {
    let mut out = Vec::new();
    match a.song_loop {
        Some(l) => {
            let loop_end = l.start + l.length;
            for n in a.notes.iter().filter(|n| n.start < loop_end) {
                out.push(n.clone());
            }
            for k in 1..loops.max(1) as u64 {
                for n in a.notes.iter().filter(|n| n.start >= l.start && n.start < loop_end) {
                    let mut m = n.clone();
                    m.start += k * l.length;
                    m.end += k * l.length;
                    out.push(m);
                }
            }
        }
        None => {
            let end = a.end.unwrap_or(u64::MAX);
            out.extend(a.notes.iter().filter(|n| n.start < end).cloned());
        }
    }
    out
}

/// Build a .mid file. Pitched voices use the General MIDI program of the guessed
/// instrument (or piano for all, handy for learning); percussion goes to channel 10.
pub fn export_midi(a: &Analysis, tags: &Tags, opts: &MidiOptions) -> Vec<u8> {
    let bpm = opts.bpm.or(a.bpm).unwrap_or(120.0);
    let ppq = opts.ppq as f64;
    let to_tick = |s: u64| -> u32 { (s as f64 / SAMPLE_RATE as f64 * bpm / 60.0 * ppq).round() as u32 };
    let mut notes = unrolled_notes(a, opts.loops);
    if let Some(e) = opts.end {
        notes.retain(|n| n.start < e);
        notes.iter_mut().for_each(|n| n.end = n.end.min(e));
    }

    // Percussion samples get distinct drum keys in order of appearance.
    const DRUMS: [u8; 10] = [36, 38, 42, 46, 49, 45, 47, 50, 39, 51];
    let mut drum_map: Vec<u8> = Vec::new();

    let mut tracks = Vec::new();
    // Conductor track.
    let mut t0 = Vec::new();
    let title = if tags.title.is_empty() { "SPC".to_string() } else { tags.title.clone() };
    meta_text(0x03, &title, &mut t0);
    let info = [tags.game.as_str(), tags.artist.as_str()].iter().filter(|s| !s.is_empty()).cloned().collect::<Vec<_>>().join(" — ");
    if !info.is_empty() {
        meta_text(0x01, &info, &mut t0);
    }
    meta_text(0x01, tr("Exportado con SPC Deck"), &mut t0);
    let us = (60_000_000.0 / bpm).round() as u32;
    t0.extend_from_slice(&[0x00, 0xFF, 0x51, 0x03, (us >> 16) as u8, (us >> 8) as u8, us as u8]);
    t0.extend_from_slice(&[0x00, 0xFF, 0x58, 0x04, 0x04, 0x02, 0x18, 0x08]);
    let mut marks: Vec<(u32, &str)> = opts.markers.iter().map(|(s, name)| (to_tick(*s), name.as_str())).collect();
    marks.sort_by_key(|m| m.0);
    let mut last = 0;
    for (tick, name) in marks {
        vlq(tick - last, &mut t0);
        t0.extend_from_slice(&[0xFF, 0x06]);
        vlq(name.len() as u32, &mut t0);
        t0.extend_from_slice(name.as_bytes());
        last = tick;
    }
    tracks.push(track_chunk(&t0));

    for voice in 0..8u8 {
        if opts.skip_voices & (1 << voice) != 0 {
            continue;
        }
        let vnotes: Vec<&NoteEvent> = notes.iter().filter(|n| n.voice == voice).collect();
        if vnotes.is_empty() {
            continue;
        }
        let pitched_ch = if voice >= 9 { voice + 1 } else { voice };
        let mut evs: Vec<(u32, u8, Vec<u8>)> = Vec::new(); // (tick, order, bytes)
        let mut program = None;
        let mut first_program = 0u8;
        if let Some(bank) = &opts.bank {
            let program_of = |n: &NoteEvent| if n.noise { opts.noise_program } else { bank.get(&n.srcn).copied().unwrap_or(0) };
            for n in &vnotes {
                let p = program_of(n);
                if program.is_none() {
                    first_program = p;
                } else if program != Some(p) {
                    evs.push((to_tick(n.start), 1, vec![0xC0 | voice, p]));
                }
                program = Some(p);
                let key = if n.noise { 60 } else { (a.note_number(n) + opts.transpose).clamp(0, 127) as u8 };
                let vel = (40 + n.volume as u32 * 87 / 127).clamp(1, 127) as u8;
                let start = to_tick(n.start);
                evs.push((start, 2, vec![0x90 | voice, key, vel]));
                evs.push((to_tick(n.end).max(start + 1), 0, vec![0x80 | voice, key, 0]));
            }
        }
        for n in vnotes.iter().filter(|_| opts.bank.is_none()) {
            let guess = a.instrument_of(n.srcn).filter(|_| opts.instruments);
            if !a.is_percussive(n) {
                let p = guess.filter(|g| !g.kind.is_drum()).map(|g| g.kind.gm_program()).unwrap_or(0);
                if program.is_none() {
                    first_program = p;
                } else if program != Some(p) {
                    evs.push((to_tick(n.start), 1, vec![0xC0 | pitched_ch, p]));
                }
                program = Some(p);
            }
            let (ch, key) = if a.is_percussive(n) {
                let drum_key = n.drum_key.or_else(|| guess.filter(|g| g.kind.is_drum()).map(|g| g.kind.gm_drum_key()));
                let idx = match drum_map.iter().position(|&s| s == n.srcn.wrapping_add(if n.noise { 128 } else { 0 })) {
                    Some(i) => i,
                    None => {
                        drum_map.push(n.srcn.wrapping_add(if n.noise { 128 } else { 0 }));
                        drum_map.len() - 1
                    }
                };
                (9u8, drum_key.unwrap_or(if n.noise { 42 } else { DRUMS[idx % DRUMS.len()] }))
            } else {
                let k = a.note_number(n) + opts.transpose;
                (pitched_ch, k.clamp(0, 127) as u8)
            };
            let vel = (40 + n.volume as u32 * 87 / 127).clamp(1, 127) as u8;
            let start = to_tick(n.start);
            let end = to_tick(n.end).max(start + 1);
            evs.push((start, 2, vec![0x90 | ch, key, vel]));
            evs.push((end, 0, vec![0x80 | ch, key, 0]));
        }
        evs.sort_by_key(|e| (e.0, e.1));
        let mut body = Vec::new();
        meta_text(0x03, &trf!("Canal {}", voice + 1), &mut body);
        if let Some(g) = vnotes.iter().find_map(|n| a.instrument_of(n.srcn)).filter(|_| opts.instruments) {
            meta_text(0x04, g.kind.name(), &mut body); // instrument name
        }
        let program_ch = if opts.bank.is_some() { voice } else { pitched_ch };
        body.extend_from_slice(&[0x00, 0xC0 | program_ch, first_program]);
        let mut last = 0u32;
        for (tick, _, bytes) in evs {
            vlq(tick - last, &mut body);
            body.extend_from_slice(&bytes);
            last = tick;
        }
        tracks.push(track_chunk(&body));
    }

    let mut out = b"MThd".to_vec();
    out.extend_from_slice(&6u32.to_be_bytes());
    out.extend_from_slice(&1u16.to_be_bytes());
    out.extend_from_slice(&(tracks.len() as u16).to_be_bytes());
    out.extend_from_slice(&opts.ppq.to_be_bytes());
    for t in tracks {
        out.extend_from_slice(&t);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::analysis::{analyze, AnalysisOptions};
    use spc_core::demo::*;

    /// Tiny SMF reader for the test: returns (tick, status, key) of note-ons per track.
    fn parse(d: &[u8]) -> Vec<Vec<(u32, u8, u8)>> {
        let ntracks = u16::from_be_bytes([d[10], d[11]]) as usize;
        let mut p = 14;
        let mut out = Vec::new();
        for _ in 0..ntracks {
            assert_eq!(&d[p..p + 4], b"MTrk");
            let len = u32::from_be_bytes([d[p + 4], d[p + 5], d[p + 6], d[p + 7]]) as usize;
            let mut q = p + 8;
            let end = q + len;
            let mut tick = 0;
            let mut notes = Vec::new();
            while q < end {
                let mut v = 0u32;
                loop {
                    let b = d[q];
                    q += 1;
                    v = (v << 7) | (b & 0x7F) as u32;
                    if b & 0x80 == 0 {
                        break;
                    }
                }
                tick += v;
                let st = d[q];
                if st == 0xFF {
                    let l = d[q + 2] as usize;
                    q += 3 + l;
                } else if st & 0xF0 == 0xC0 {
                    q += 2;
                } else {
                    if st & 0xF0 == 0x90 {
                        notes.push((tick, st, d[q + 1]));
                    }
                    q += 3;
                }
            }
            out.push(notes);
            p = end;
        }
        out
    }

    #[test]
    fn demo_midi_has_the_melody_on_the_beat() {
        let a = analyze(&demo_spc(), &AnalysisOptions::default());
        let mid = export_midi(&a, &demo_spc().tags, &MidiOptions { loops: 2, ..Default::default() });
        let tracks = parse(&mid);
        assert_eq!(tracks.len(), 4); // conductor + 3 voices
        let mel = &tracks[1];
        let keys: Vec<u8> = mel.iter().take(8).map(|n| n.2).collect();
        assert_eq!(keys, DEMO_MELODY[0].to_vec());
        // At 120 BPM / 480 ppq the melody starts after a 1 s intro = 2 beats = 960 ticks,
        // and eighth notes are 240 ticks apart.
        assert!((mel[0].0 as i32 - 960).abs() <= 6, "{}", mel[0].0);
        assert!((mel[1].0 as i32 - mel[0].0 as i32 - 240).abs() <= 2);
        // Two passes through the loop: 2 × 32 melody notes.
        assert_eq!(mel.len(), 64, "loop {:?}", a.song_loop);
        // Hi-hat on the drum channel.
        assert!(tracks[3].iter().all(|n| n.1 == 0x99 && n.2 == 42));
    }

    #[test]
    fn bank_midi_keeps_each_voice_on_its_channel_with_markers() {
        let a = analyze(&demo_spc(), &AnalysisOptions::default());
        let bank: std::collections::BTreeMap<u8, u8> = a.samples.keys().enumerate().map(|(i, &s)| (s, i as u8)).collect();
        let opts = MidiOptions {
            loops: 2,
            bank: Some(bank),
            noise_program: 99,
            markers: vec![(32000, "Bucle".into())],
            ..Default::default()
        };
        let mid = export_midi(&a, &demo_spc().tags, &opts);
        let tracks = parse(&mid);
        assert_eq!(tracks.len(), 4);
        for (voice, t) in tracks[1..].iter().enumerate() {
            assert!(!t.is_empty());
            assert!(t.iter().all(|n| n.1 == 0x90 | voice as u8), "voz {voice}");
        }
        // The melody is unchanged; the noise hi-hat plays key 60 of its own program.
        assert_eq!(tracks[1].iter().take(8).map(|n| n.2).collect::<Vec<_>>(), DEMO_MELODY[0].to_vec());
        assert!(tracks[3].iter().all(|n| n.2 == 60));
        let find = |pat: &[u8]| mid.windows(pat.len()).any(|w| w == pat);
        assert!(find(b"\xFF\x06\x05Bucle"));
        assert!(find(&[0xC2, 99]));
    }
}
