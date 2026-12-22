//! Offline song analysis: note timeline, sample tuning, loop and tempo detection.
//!
//! The song is emulated silently from the start while key-on/key-off events and
//! voice states are collected. Times are in "song samples" (32 kHz at tempo 1.0).

use crate::notes::{hz_to_midi, pitch_to_midi};
use spc_core::brr::{decode_sample, DecodedSample};
use spc_core::{Apu, DspEvent, SpcFile, SAMPLE_RATE};
use std::collections::BTreeMap;

/// Base frequency assumed for samples whose tuning could not be measured
/// ($1000 → C5), the usual convention of SPC note displays.
pub const FALLBACK_BASE_HZ: f64 = 523.251_130_6;

#[derive(Clone, Debug)]
pub struct AnalysisOptions {
    /// Give up after emulating this long.
    pub max_seconds: f64,
    /// Stop early once a loop has been seen repeating twice.
    pub stop_when_loop_found: bool,
}

impl Default for AnalysisOptions {
    fn default() -> Self {
        AnalysisOptions { max_seconds: 480.0, stop_when_loop_found: true }
    }
}

/// One played note (a key-on until key-off/silence, split on large pitch changes).
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
#[derive(Clone, Debug, PartialEq, Default)]
pub struct NoteEvent {
    pub voice: u8,
    pub start: u64,
    pub end: u64,
    pub srcn: u8,
    /// DSP pitch register at the start of the note.
    pub pitch: u16,
    /// 0-127, from the voice volume.
    pub volume: u8,
    /// Played through the noise generator (percussion).
    pub noise: bool,
    /// Original channel-10 key, independent of the SPC sample used for playback.
    #[cfg_attr(feature = "serde", serde(default, skip_serializing_if = "Option::is_none"))]
    pub drum_key: Option<u8>,
    /// Started by a key-on (false = pitch slide/legato continuation).
    pub keyed: bool,
    /// Voice registers at key-on, so a note can be played back as it sounded.
    #[cfg_attr(feature = "serde", serde(default))]
    pub vol_l: i8,
    #[cfg_attr(feature = "serde", serde(default))]
    pub vol_r: i8,
    #[cfg_attr(feature = "serde", serde(default))]
    pub adsr1: u8,
    #[cfg_attr(feature = "serde", serde(default))]
    pub adsr2: u8,
    #[cfg_attr(feature = "serde", serde(default))]
    pub gain: u8,
    #[cfg_attr(feature = "serde", serde(default))]
    pub echo: bool,
    #[cfg_attr(feature = "serde", serde(default))]
    pub automation: Modulation,
}
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Modulation {
    pub glide: i8,
    pub vibrato: u8,
    pub fade: bool,
    pub echo_toggle: bool,
}

#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
#[derive(Clone, Debug)]
pub struct SampleInfo {
    pub srcn: u8,
    /// Frequency of the sample's fundamental at pitch $1000.
    pub base_hz: Option<f64>,
    pub confidence: f64,
    pub looped: bool,
    /// Decoded length in samples.
    pub length: usize,
    pub percussive: bool,
    /// What it most likely is (an estimate, see [`crate::instrument`]).
    #[cfg_attr(feature = "serde", serde(default))]
    pub instrument: Option<crate::instrument::InstrumentGuess>,
}

#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct LoopInfo {
    /// Where the repeating section starts (end of the intro).
    pub start: u64,
    pub length: u64,
}

#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
#[derive(Clone, Debug, Default)]
pub struct Analysis {
    pub notes: Vec<NoteEvent>,
    pub samples: BTreeMap<u8, SampleInfo>,
    pub song_loop: Option<LoopInfo>,
    /// The song ends (silence) at this time.
    pub end: Option<u64>,
    pub bpm: Option<f64>,
    /// How much of the song was emulated.
    pub analyzed: u64,
    /// Per-sample semitone corrections chosen by the user (Kankichi-kun style base pitch).
    pub tuning_offsets: BTreeMap<u8, f64>,
    max_note_len: u64,
    /// False while the analysis is still running (partial results).
    #[cfg_attr(feature = "serde", serde(default))]
    pub complete: bool,
}

impl Analysis {
    /// A timeline built from notes collected elsewhere (live look-ahead).
    pub fn from_notes(mut notes: Vec<NoteEvent>, samples: BTreeMap<u8, SampleInfo>, tuning_offsets: BTreeMap<u8, f64>) -> Analysis {
        notes.sort_by_key(|n| (n.start, n.voice));
        let max_note_len = notes.iter().map(|n| n.end - n.start).max().unwrap_or(0);
        let analyzed = notes.iter().map(|n| n.end).max().unwrap_or(0);
        Analysis { notes, samples, tuning_offsets, max_note_len, analyzed, ..Default::default() }
    }

    pub fn base_hz(&self, srcn: u8) -> f64 {
        let base = self.samples.get(&srcn).and_then(|s| s.base_hz).unwrap_or(FALLBACK_BASE_HZ);
        match self.tuning_offsets.get(&srcn) {
            Some(off) => base * 2f64.powf(off / 12.0),
            None => base,
        }
    }

    /// Fractional MIDI note for a voice playing `srcn` at `pitch`.
    pub fn midi_note(&self, srcn: u8, pitch: u16) -> f64 {
        pitch_to_midi(pitch, self.base_hz(srcn))
    }

    pub fn note_number(&self, n: &NoteEvent) -> i32 {
        let m = self.midi_note(n.srcn, n.pitch);
        if m.is_finite() {
            m.round() as i32
        } else {
            0
        }
    }

    /// Guess the instrument of every sample from its sound and how the song plays it.
    pub fn identify_instruments(&mut self, decoded: &BTreeMap<u8, DecodedSample>) {
        let srcns: Vec<u8> = self.samples.keys().copied().collect();
        for srcn in srcns {
            let Some(dec) = decoded.get(&srcn) else { continue };
            let notes: Vec<&NoteEvent> = self.notes.iter().filter(|n| n.srcn == srcn && n.end > n.start).collect();
            if notes.is_empty() {
                continue;
            }
            // A DSP noise hit can share SRCN with a melodic voice. Never let it
            // relabel the actual pitched instrument as a drum.
            let noise = notes.iter().all(|n| n.noise);
            let notes = if noise { notes } else { notes.into_iter().filter(|n| !n.noise).collect() };
            let info = &self.samples[&srcn];
            let t = crate::instrument::traits(dec, info.base_hz, &notes, &|n| self.midi_note(n.srcn, n.pitch));
            let g = crate::instrument::classify(&t, !info.percussive, noise);
            self.samples.get_mut(&srcn).unwrap().instrument = Some(g);
        }
    }

    /// The instrument guess for a note's sample.
    pub fn instrument_of(&self, srcn: u8) -> Option<crate::instrument::InstrumentGuess> {
        self.samples.get(&srcn).and_then(|s| s.instrument)
    }

    pub fn is_percussive(&self, n: &NoteEvent) -> bool {
        n.drum_key.is_some() || n.noise || self.samples.get(&n.srcn).map(|s| s.percussive).unwrap_or(false)
    }

    /// Map a playback position (which may run past the analyzed part while
    /// looping forever) back into the analyzed timeline.
    pub fn timeline_position(&self, t: u64) -> u64 {
        match self.song_loop {
            Some(l) if l.length > 0 && t >= l.start + l.length => l.start + (t - l.start) % l.length,
            _ => t,
        }
    }

    /// Notes sounding at any point of `[from, to)` in timeline coordinates.
    pub fn notes_between(&self, from: u64, to: u64) -> impl Iterator<Item = &NoteEvent> {
        let lo = from.saturating_sub(self.max_note_len);
        let i = self.notes.partition_point(|n| n.start < lo);
        self.notes[i..].iter().take_while(move |n| n.start < to).filter(move |n| n.end > from)
    }

    /// Melodic attacks in [from, to) in absolute playback time. Stop a note
    /// at the loop boundary and never replay the introduction on later passes.
    pub fn attacks(&self, from: u64, to: u64, voices: &[u8]) -> Vec<(u64, u64, &NoteEvent)> {
        let mut out = Vec::new();
        if to == u64::MAX {
            return out;
        }
        let mut at = from;
        while at < to {
            let pos = self.timeline_position(at);
            let span = self.song_loop.filter(|l| l.length > 0).map_or(to - at, |l| (l.start + l.length - pos).min(to - at));
            if span == 0 {
                break;
            }
            for n in self.notes_between(pos, pos + span).filter(|n| n.start >= pos && n.keyed && !self.is_percussive(n) && voices.contains(&n.voice))
            {
                out.push((at + (n.start - pos), at + (n.end.min(pos + span) - pos), n));
            }
            at += span;
        }
        out
    }

    /// Notes in a window that may wrap around the loop point, with each note's
    /// time shifted so that it is relative to the unwrapped position `t`.
    pub fn upcoming_notes(&self, t: u64, before: u64, after: u64) -> Vec<(i64, i64, &NoteEvent)> {
        let pos = self.timeline_position(t) as i64;
        let from = pos - before as i64;
        let to = pos + after as i64;
        // (from, to, shift) ranges of the analyzed timeline to show.
        let mut ranges = Vec::new();
        match self.song_loop {
            Some(l) if l.length > 0 => {
                let (ls, le) = (l.start as i64, (l.start + l.length) as i64);
                ranges.push((from, to.min(le), 0));
                if to > le {
                    ranges.push((ls, ls + (to - le), le - ls));
                }
                if from < ls && pos >= ls && t >= l.start + l.length {
                    ranges.push((le - (ls - from), le, ls - le));
                }
            }
            _ => ranges.push((from, to, 0)),
        }
        let mut out = Vec::new();
        for (f, e, shift) in ranges {
            if e <= 0 {
                continue;
            }
            for n in self.notes_between(f.max(0) as u64, e as u64) {
                out.push((n.start as i64 + shift - pos, n.end as i64 + shift - pos, n));
            }
        }
        out
    }

    /// Suggested playback length in samples: intro + `loops` repetitions, or the song end.
    pub fn length_for_loops(&self, loops: u32) -> Option<u64> {
        if let Some(l) = self.song_loop {
            return Some(l.start + l.length * loops.max(1) as u64);
        }
        self.end
    }
}

/// Emulate the song and collect everything the displays and exporters need.
pub fn analyze(spc: &SpcFile, opts: &AnalysisOptions) -> Analysis {
    analyze_with_progress(spc, opts, &mut |_| true)
}

/// Like [`analyze`], but hands out partial results while it runs (the first
/// ones after a few milliseconds) so displays can start right away. Returning
/// `false` from `progress` cancels the analysis.
pub fn analyze_with_progress(spc: &SpcFile, opts: &AnalysisOptions, progress: &mut dyn FnMut(&Analysis) -> bool) -> Analysis {
    let mut apu = Apu::from_spc(spc);
    apu.dsp.record_events = true;
    apu.dsp.fast = true;
    let max = spc.sequence.as_ref().map_or((opts.max_seconds * SAMPLE_RATE as f64) as u64, |s| s.end);
    let mut tr = NoteTracker { record_kons: true, ..Default::default() };
    let mut song_loop = None;
    let mut end = None;
    let mut t = 0u64;
    // Short chunks first so the first partial result arrives almost at once.
    let chunk_for = |t: u64| {
        if t < SAMPLE_RATE as u64 * 20 {
            SAMPLE_RATE as u64 * 2
        } else {
            SAMPLE_RATE as u64 * 5
        }
    };
    let mut next_report = SAMPLE_RATE as u64 * 2;

    'outer: while t < max {
        let chunk = chunk_for(t).min(max - t);
        for _ in 0..chunk {
            apu.run_sample();
            tr.step(&mut apu, t);
            t += 1;
        }

        if t >= next_report {
            next_report = t + if t < SAMPLE_RATE as u64 * 30 { SAMPLE_RATE as u64 * 4 } else { SAMPLE_RATE as u64 * 20 };
            let mut a = Analysis::from_notes(tr.snapshot(t), tr.samples.clone(), BTreeMap::new());
            a.analyzed = t;
            a.identify_instruments(&tr.decoded);
            if !progress(&a) {
                return a;
            }
        }
        if spc.sequence.is_some() {
            continue;
        }
        let any_active = (0..8).any(|v| apu.dsp.voice_info(v).active);
        if t - tr.last_loud > SAMPLE_RATE as u64 * 6 && t - tr.last_event > SAMPLE_RATE as u64 * 6 && !any_active && !tr.notes.is_empty() {
            end = Some(tr.last_loud + SAMPLE_RATE as u64 / 2);
            break 'outer;
        }
        if t >= SAMPLE_RATE as u64 * 20 {
            song_loop = detect_loop(&tr.kons, t);
            if let Some(l) = song_loop {
                if opts.stop_when_loop_found && t >= l.start + 2 * l.length + SAMPLE_RATE as u64 * 5 {
                    break 'outer;
                }
            }
        }
    }
    if let Some(seq) = &spc.sequence {
        song_loop = seq.loop_start.map(|start| LoopInfo { start, length: seq.end - start });
        if song_loop.is_none() {
            end = Some(seq.end);
        }
    }
    tr.close_all(t);
    let (bfrom, bto) = match song_loop {
        Some(l) => (l.start, l.start + l.length),
        None => (0, t),
    };
    let bpm = estimate_bpm(&tr.kons, bfrom, bto);
    let mut a = Analysis::from_notes(std::mem::take(&mut tr.notes), tr.samples, BTreeMap::new());
    a.song_loop = song_loop;
    a.end = end;
    a.bpm = bpm;
    a.analyzed = t;
    a.complete = true;
    a.identify_instruments(&tr.decoded);
    a
}

/// Turns the DSP's key-on/key-off stream into notes. Call [`NoteTracker::step`]
/// after every emulated sample with the song position `t`.
#[derive(Default)]
pub struct NoteTracker {
    open: [Option<NoteEvent>; 8],
    pending: [Option<u64>; 8],
    /// Finished notes, in the order they ended.
    pub notes: Vec<NoteEvent>,
    pub samples: BTreeMap<u8, SampleInfo>,
    /// The samples as decoded when first played (for instrument guessing).
    pub decoded: BTreeMap<u8, DecodedSample>,
    record_kons: bool,
    kons: Vec<Kon>,
    pub last_loud: u64,
    pub last_event: u64,
}

impl NoteTracker {
    pub fn step(&mut self, apu: &mut Apu, t: u64) {
        if !apu.dsp.events.is_empty() {
            for ev in std::mem::take(&mut apu.dsp.events) {
                self.last_event = t;
                match ev {
                    DspEvent::KeyOn { voice, srcn, pitch, .. } => {
                        let v = voice as usize;
                        self.pending[v] = None;
                        if let Some(mut n) = self.open[v].take() {
                            n.end = t;
                            self.notes.push(n);
                        }
                        let info = apu.dsp.voice_info(v);
                        let r = &apu.dsp.regs[v * 16..v * 16 + 16];
                        let volume = (((info.vol_l as i32).abs() + (info.vol_r as i32).abs()) / 2).min(127) as u8;
                        self.open[v] = Some(NoteEvent {
                            voice,
                            start: t,
                            end: t,
                            srcn,
                            pitch,
                            volume,
                            noise: info.noise,
                            drum_key: None,
                            automation: Default::default(),
                            keyed: true,
                            vol_l: info.vol_l,
                            vol_r: info.vol_r,
                            adsr1: r[5],
                            adsr2: r[6],
                            gain: r[7],
                            echo: info.echo,
                        });
                        if self.record_kons {
                            self.kons.push(Kon { t, voice, srcn, pitch });
                        }
                        if let std::collections::btree_map::Entry::Vacant(slot) = self.samples.entry(srcn) {
                            let (start, lp) = apu.dsp.sample_addresses(&apu.ram, srcn);
                            let dec = decode_sample(&apu.ram, start, lp, 4096);
                            slot.insert(sample_info(srcn, &dec));
                            self.decoded.insert(srcn, dec);
                        }
                    }
                    DspEvent::KeyOff { voice, .. } => {
                        if let Some(mut n) = self.open[voice as usize].take() {
                            n.end = t;
                            self.notes.push(n);
                        }
                    }
                }
            }
        }
        if !t.is_multiple_of(32) {
            return;
        }
        if (0..8).any(|v| apu.dsp.voice_info(v).env > 16) {
            self.last_loud = t;
        }
        for (v, slot) in self.open.iter_mut().enumerate() {
            let Some(n) = slot else { continue };
            let info = apu.dsp.voice_info(v);
            if !info.active && t > n.start + 64 {
                let mut n = slot.take().unwrap();
                n.end = t;
                self.notes.push(n);
            } else if info.pitch != 0 && n.pitch != 0 {
                let ratio = info.pitch as f64 / n.pitch as f64;
                if !(0.971..=1.03).contains(&ratio) {
                    // More than half a semitone away: a slide or arpeggio by pitch,
                    // unless it is just the pitch of the next note being written
                    // right before its key-on. Require it to last 3 ms.
                    match self.pending[v] {
                        None => self.pending[v] = Some(t),
                        Some(since) if t - since >= 96 => {
                            let mut done = slot.take().unwrap();
                            done.end = since;
                            let next = NoteEvent { start: since, end: since, pitch: info.pitch, keyed: false, ..done.clone() };
                            self.notes.push(done);
                            *slot = Some(next);
                            self.pending[v] = None;
                        }
                        _ => {}
                    }
                } else {
                    self.pending[v] = None;
                }
            }
        }
    }

    /// Finished notes plus the ones still sounding, cut at `t`.
    pub fn snapshot(&self, t: u64) -> Vec<NoteEvent> {
        let mut v = self.notes.clone();
        v.extend(self.open.iter().flatten().map(|n| NoteEvent { end: t, ..n.clone() }));
        v
    }

    /// Notes still sounding at `t`, cut there.
    pub fn open_notes(&self, t: u64) -> impl Iterator<Item = NoteEvent> + '_ {
        self.open.iter().flatten().map(move |n| NoteEvent { end: t.max(n.start + 1), ..n.clone() })
    }

    pub fn close_all(&mut self, t: u64) {
        for slot in self.open.iter_mut() {
            if let Some(mut n) = slot.take() {
                n.end = t;
                self.notes.push(n);
            }
        }
    }

    /// Forget everything (after a jump in the song).
    pub fn reset(&mut self) {
        self.open = Default::default();
        self.pending = [None; 8];
        self.notes.clear();
        self.kons.clear();
    }
}

#[derive(Clone, Copy, Debug)]
struct Kon {
    t: u64,
    voice: u8,
    srcn: u8,
    pitch: u16,
}

impl Kon {
    fn key(&self) -> (u8, u8, u16) {
        (self.voice, self.srcn, self.pitch)
    }
}

fn has_match(ev: &[Kon], t: i64, key: (u8, u8, u16), tolerance: u64) -> bool {
    if t < 0 {
        return false;
    }
    let lo = (t as u64).saturating_sub(tolerance);
    let i = ev.partition_point(|e| e.t < lo);
    ev[i..].iter().take_while(|e| e.t <= t as u64 + tolerance).any(|e| e.key() == key)
}

/// Find the shortest period with which the key-on stream repeats exactly.
fn detect_loop(ev: &[Kon], total: u64) -> Option<LoopInfo> {
    // Try strict timing first. For drivers with variable execution time, require
    // two complete passes, matches both ways and enough distinct attacks.
    period(ev, total, 24).or_else(|| period(ev, total, 160))
}

fn period(ev: &[Kon], total: u64, tolerance: u64) -> Option<LoopInfo> {
    const MIN_LOOP: u64 = SAMPLE_RATE as u64; // 1 s
    if ev.len() < 8 {
        return None;
    }
    let last = ev.last().unwrap();
    let half = total / 2;
    let mut cands: Vec<u64> =
        ev.iter().rev().skip(1).filter(|e| e.key() == last.key()).map(|e| last.t - e.t).filter(|&d| d >= MIN_LOOP && d <= half).collect();
    cands.sort_unstable();
    cands.dedup_by(|a, b| a.abs_diff(*b) <= tolerance);
    cands.truncate(512);
    for d in cands {
        let from = total - d;
        let window = &ev[ev.partition_point(|e| e.t < from)..];
        if window.len() < if tolerance > 24 { 16 } else { 4 } {
            continue;
        }
        let fwd = window.iter().all(|e| has_match(ev, e.t as i64 - d as i64, e.key(), tolerance));
        if !fwd {
            continue;
        }
        let b0 = ev.partition_point(|e| e.t < from - d);
        let back = ev[b0..].iter().take_while(|e| e.t + d < total - tolerance).all(|e| has_match(ev, (e.t + d) as i64, e.key(), tolerance));
        if !back {
            continue;
        }
        // Earliest point from which everything repeats.
        let mut start = ev[0].t;
        for e in ev.iter().filter(|e| e.t + d + tolerance < total) {
            if !has_match(ev, (e.t + d) as i64, e.key(), tolerance) {
                start = u64::MAX; // mark: next matching event becomes start
            } else if start == u64::MAX {
                start = e.t;
            }
        }
        if start == u64::MAX {
            continue;
        }
        // If everything repeats from the very first key-on, the loop starts at 0.
        let start = if start == ev[0].t { 0 } else { start };
        return Some(LoopInfo { start, length: d });
    }
    None
}

fn sample_info(srcn: u8, dec: &DecodedSample) -> SampleInfo {
    let (base_hz, confidence) = estimate_base_hz(dec);
    let looped = dec.loop_start.is_some();
    // Unpitched, or a short one-shot whose pitch is uncertain (drums, hits).
    let percussive = base_hz.is_none() || (!looped && dec.pcm.len() < 9600 && confidence < 0.85);
    SampleInfo { srcn, base_hz, confidence, looped, length: dec.pcm.len(), percussive, instrument: None }
}

/// Fundamental frequency of a BRR sample at pitch $1000 (YIN pitch detector).
pub fn estimate_base_hz(dec: &DecodedSample) -> (Option<f64>, f64) {
    let mut buf: Vec<f32> = Vec::with_capacity(4096);
    match dec.loop_start {
        Some(ls) if dec.pcm.len() - ls >= 2 => {
            let lp = &dec.pcm[ls..];
            while buf.len() < 4096 {
                buf.extend(lp.iter().map(|&s| s as f32));
            }
        }
        _ => {
            let st = dec.pcm.len() / 8;
            buf.extend(dec.pcm[st..].iter().take(4096).map(|&s| s as f32));
        }
    }
    estimate_pitch(&buf, SAMPLE_RATE as f64)
}

/// Fundamental frequency of a sound (YIN). `buf` holds about 4096 samples
/// at `rate` Hz, 16-bit scale.
pub fn estimate_pitch(buf: &[f32], rate: f64) -> (Option<f64>, f64) {
    if buf.len() < 600 {
        return (None, 0.0);
    }
    let energy: f32 = buf.iter().map(|x| x * x).sum::<f32>() / buf.len() as f32;
    if energy < 100.0 {
        return (None, 0.0);
    }
    let w = (buf.len() / 2).min(1024);
    let max_tau = w.min(1000);
    let mut d = vec![0f32; max_tau + 1];
    for (tau, dv) in d.iter_mut().enumerate().skip(1) {
        let mut s = 0f32;
        for j in 0..w {
            let x = buf[j] - buf[j + tau];
            s += x * x;
        }
        *dv = s;
    }
    let mut cmnd = vec![1f32; max_tau + 1];
    let mut run = 0f32;
    for tau in 1..=max_tau {
        run += d[tau];
        cmnd[tau] = if run > 0.0 { d[tau] * tau as f32 / run } else { 1.0 };
    }
    let mut best = None;
    let mut tau = 2;
    while tau < max_tau {
        if cmnd[tau] < 0.12 {
            while tau + 1 < max_tau && cmnd[tau + 1] < cmnd[tau] {
                tau += 1;
            }
            best = Some(tau);
            break;
        }
        tau += 1;
    }
    let tau = best.unwrap_or_else(|| (2..max_tau).min_by(|&a, &b| cmnd[a].partial_cmp(&cmnd[b]).unwrap()).unwrap());
    let conf = (1.0 - cmnd[tau]).clamp(0.0, 1.0) as f64;
    if conf < 0.6 {
        return (None, conf);
    }
    // Parabolic refinement.
    let refined = if tau > 1 && tau < max_tau {
        let (a, b, c) = (cmnd[tau - 1], cmnd[tau], cmnd[tau + 1]);
        let den = a - 2.0 * b + c;
        if den.abs() > 1e-9 {
            tau as f64 + (0.5 * (a - c) / den) as f64
        } else {
            tau as f64
        }
    } else {
        tau as f64
    };
    let hz = rate / refined;
    let midi = hz_to_midi(hz);
    if !(10.0..=120.0).contains(&midi) {
        return (None, conf);
    }
    (Some(hz), conf)
}

/// Tempo from the key-on onsets (60-200 BPM). Like the original player's analyzer,
/// it is a helpful guess rather than a guarantee.
fn estimate_bpm(kons: &[Kon], from: u64, to: u64) -> Option<f64> {
    let bin = SAMPLE_RATE as u64 / 100; // 10 ms
    if to <= from + bin * 200 {
        return None;
    }
    let n = ((to - from) / bin) as usize + 1;
    let mut onset = vec![0f64; n];
    let mut count = 0;
    for k in kons.iter().filter(|k| k.t >= from && k.t < to) {
        onset[((k.t - from) / bin) as usize] += 1.0;
        count += 1;
    }
    if count < 16 {
        return None;
    }
    let max_lag = 420.min(n - 1);
    let mut ac = vec![0f64; max_lag + 1];
    for (lag, a) in ac.iter_mut().enumerate().skip(1) {
        let mut s = 0.0;
        for i in 0..n - lag {
            s += onset[i] * onset[i + lag];
        }
        *a = s;
    }
    let at = |x: f64| -> f64 {
        if x >= max_lag as f64 {
            return 0.0;
        }
        let i = x.floor() as usize;
        let f = x - i as f64;
        ac[i] * (1.0 - f) + ac[(i + 1).min(max_lag)] * f
    };
    let mut best = (0.0, 0.0);
    let mut bpm = 60.0;
    while bpm <= 200.0 {
        let lag = 6000.0 / bpm;
        let mut score = 0.0;
        for k in 1..=4 {
            score += at(lag * k as f64) / k as f64;
        }
        let prior = (-0.5 * ((bpm / 120.0f64).log2() / 0.6).powi(2)).exp();
        score *= prior;
        if score > best.1 {
            best = (bpm, score);
        }
        bpm += 0.5;
    }
    (best.1 > 0.0).then(|| check_beat_grid(kons, from, to, best.0))
}

/// Dense repeated figures can dominate the summed autocorrelation. Check
/// competing subdivisions against *independent* voices, giving a sustained
/// bass line the same vote as a fast arpeggio. This only affects notation,
/// practice and the displayed estimate, never the SPC clock.
fn check_beat_grid(kons: &[Kon], from: u64, to: u64, estimate: f64) -> f64 {
    let mut last = [None; 8];
    let mut gaps: [Vec<f64>; 8] = Default::default();
    for k in kons.iter().filter(|k| k.t >= from && k.t < to) {
        let v = k.voice as usize;
        if let Some(prev) = last[v].replace(k.t) {
            let gap = (k.t - prev) as f64 / SAMPLE_RATE as f64;
            if (0.055..=8.).contains(&gap) && gaps[v].len() < 512 {
                gaps[v].push(gap);
            }
        }
    }
    let voices: Vec<_> = gaps.iter().filter(|v| v.len() >= 8).collect();
    if voices.len() < 3 {
        return estimate;
    }
    let score = |bpm: f64| {
        let beat = 60. / bpm;
        let fit = |&gap: &f64| {
            // Prefer whole beats, allow eighths and sixteenths. A small
            // tolerance covers driver jitter and the 10 ms onset bins.
            [(1., 1.), (0.5, 0.78), (0.25, 0.63)]
                .into_iter()
                .map(|(fraction, weight)| {
                    let step = beat * fraction;
                    let error = gap - step * (gap / step).round().max(1.);
                    weight * (-0.5 * (error / 0.018).powi(2)).exp()
                })
                .fold(0., f64::max)
        };
        let support = voices.iter().map(|v| v.iter().map(fit).sum::<f64>() / v.len() as f64).sum::<f64>() / voices.len() as f64;
        let prior = (-0.5 * ((bpm / 100.).log2() / 0.85).powi(2)).exp();
        support * prior
    };
    let original = score(estimate);
    if original >= 0.4 {
        return estimate;
    }
    let mut best = (estimate, original);
    for ratio in [2. / 3., 3. / 4., 4. / 3., 3. / 2.] {
        for i in -4..=4 {
            let b = (estimate * ratio * 4.).round() / 4. + i as f64 * 0.25;
            if (60.0..=200.0).contains(&b) {
                let support = score(b);
                if support >= 0.60 && support > original + 0.30 && support > best.1 {
                    best = (b, support);
                }
            }
        }
    }
    best.0
}

#[cfg(test)]
mod tests {
    use super::*;
    use spc_core::demo::*;

    #[test]
    fn loop_with_small_timing_variations_requires_matching_notes() {
        let mut ev: Vec<_> = (0..40u64)
            .map(|i| Kon { t: 1000 + i * 3200 + if i >= 20 && i % 2 == 0 { 80 } else { 0 }, voice: 0, srcn: 0, pitch: (400 + i % 20) as u16 })
            .collect();
        assert!(period(&ev, 128000, 24).is_none());
        assert_eq!(detect_loop(&ev, 128000).unwrap().length, 64000);
        ev[31].pitch += 1;
        assert!(detect_loop(&ev, 128000).is_none());
    }

    #[test]
    fn sustained_parts_disambiguate_fast_arpeggios() {
        for period in [23488, 25600] {
            let mut ev = Vec::new();
            let total = period * 128;
            for (voice, step) in [period / 4, period / 4, period * 2, period * 4, period, period / 2].into_iter().enumerate() {
                for t in (0..total).step_by(step as usize) {
                    ev.push(Kon { t, voice: voice as u8, srcn: 0, pitch: 4096 });
                }
            }
            ev.sort_by_key(|k| k.t);
            let bpm = 60. * SAMPLE_RATE as f64 / period as f64;
            assert!((check_beat_grid(&ev, 0, total, bpm * 4. / 3.) - bpm).abs() < 0.3);
            assert_eq!(check_beat_grid(&ev, 0, total, bpm), bpm);
        }
    }

    #[test]
    fn demo_analysis() {
        let a = analyze(&demo_spc(), &AnalysisOptions::default());
        // Instruments: 1000 Hz at pitch $1000.
        let s0 = &a.samples[&0];
        assert!((s0.base_hz.unwrap() - DEMO_BASE_HZ).abs() < 2.0, "{:?}", s0);
        // Melody notes match the score.
        let mel: Vec<i32> = a.notes.iter().filter(|n| n.voice == 0).take(8).map(|n| a.note_number(n)).collect();
        assert_eq!(mel, DEMO_MELODY[0].iter().map(|&n| n as i32).collect::<Vec<_>>());
        let bass: Vec<i32> = a.notes.iter().filter(|n| n.voice == 1).take(6).map(|n| a.note_number(n)).collect();
        assert_eq!(bass, vec![48, 55, 48, 55, 60, 55]);
        // Loop: 64 rows of 4000 samples after the 8-row intro.
        let l = a.song_loop.expect("loop found");
        assert_eq!(l.length, DEMO_LOOP_ROWS as u64 * DEMO_SAMPLES_PER_ROW);
        let intro = DEMO_INTRO_ROWS as u64 * DEMO_SAMPLES_PER_ROW;
        assert!(l.start.abs_diff(intro) < 4000, "loop start {} vs {}", l.start, intro);
        let bpm = a.bpm.unwrap();
        assert!((bpm - 120.0).abs() < 1.0, "bpm {bpm}");
        // Hi-hat is percussion.
        assert!(a.notes.iter().filter(|n| n.voice == 2).all(|n| a.is_percussive(n)));
    }
}

#[cfg(test)]
mod perf {
    use super::*;

    /// Worst case for the loop detector: a dense song that never repeats,
    /// checked every 5 s over 8 minutes like `analyze` does.
    #[test]
    fn loop_detection_stays_cheap_on_long_dense_songs() {
        let mut ev = Vec::new();
        let mut x: u64 = 12345;
        let total = SAMPLE_RATE as u64 * 480;
        let mut t = 0;
        while t < total {
            for v in 0..8u8 {
                x ^= x << 13;
                x ^= x >> 7;
                x ^= x << 17;
                if v == 7 {
                    // A hi-hat that repeats forever while the rest never does.
                    ev.push(Kon { t, voice: v, srcn: 9, pitch: 0x1000 });
                } else {
                    ev.push(Kon { t, voice: v, srcn: (x % 4) as u8, pitch: 0x800 + (x % 24) as u16 * 64 });
                }
            }
            t += 2000;
        }
        let start = std::time::Instant::now();
        let mut checks = 0;
        let mut upto = SAMPLE_RATE as u64 * 20;
        while upto <= total {
            let n = ev.partition_point(|e| e.t < upto);
            assert!(detect_loop(&ev[..n], upto).is_none());
            upto += SAMPLE_RATE as u64 * 5;
            checks += 1;
        }
        let ms = start.elapsed().as_millis();
        eprintln!("{} eventos, {checks} comprobaciones: {ms} ms", ev.len());
        assert!(ms < 3000, "loop detection too slow: {ms} ms");
    }
}
