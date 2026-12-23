//! Guessing what instrument each sample is.
//!
//! An SPC stores no instrument names, only the recorded sounds, so the guess
//! comes from what can be measured: the register it is played in, how notes
//! start and fade (ADSR/GAIN and the sample itself), the harmonic content of the
//! sound, and noise for percussion. It is a heuristic: right for typical
//! instruments, unsure for unusual ones (the confidence says how sure).

use spcdeck_i18n::tr;
use crate::analysis::NoteEvent;
use spc_core::brr::DecodedSample;
use spc_core::SAMPLE_RATE;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub enum InstrumentKind {
    Piano,
    Plucked,
    Harp,
    Bells,
    Organ,
    Strings,
    Choir,
    Brass,
    Flute,
    Clarinet,
    Reed,
    SynthLead,
    Bass,
    Kick,
    Snare,
    Tom,
    HiHat,
    Cymbal,
    Percussion,
}

impl InstrumentKind {
    pub fn name(self) -> &'static str {
        match self {
            InstrumentKind::Piano => tr("Piano"),
            InstrumentKind::Plucked => tr("Guitarra / pulsado"),
            InstrumentKind::Harp => tr("Arpa / marimba"),
            InstrumentKind::Bells => tr("Campanas"),
            InstrumentKind::Organ => tr("Órgano"),
            InstrumentKind::Strings => tr("Cuerdas"),
            InstrumentKind::Choir => tr("Coro / pad"),
            InstrumentKind::Brass => tr("Metales"),
            InstrumentKind::Flute => tr("Flauta"),
            InstrumentKind::Clarinet => tr("Clarinete"),
            InstrumentKind::Reed => tr("Oboe / madera"),
            InstrumentKind::SynthLead => tr("Sintetizador"),
            InstrumentKind::Bass => tr("Bajo"),
            InstrumentKind::Kick => tr("Bombo"),
            InstrumentKind::Snare => tr("Caja"),
            InstrumentKind::Tom => tr("Tom"),
            InstrumentKind::HiHat => tr("Hi-hat"),
            InstrumentKind::Cymbal => tr("Platillo"),
            InstrumentKind::Percussion => tr("Percusión"),
        }
    }

    /// Name that fits in narrow places (at most 9 characters).
    pub fn short_name(self) -> &'static str {
        match self {
            InstrumentKind::Plucked => tr("Guitarra"),
            InstrumentKind::Harp => tr("Arpa"),
            InstrumentKind::Choir => tr("Coro/pad"),
            InstrumentKind::SynthLead => tr("Sinte"),
            InstrumentKind::Reed => tr("Oboe"),
            k => k.name(),
        }
    }

    pub fn is_drum(self) -> bool {
        matches!(self, InstrumentKind::Kick | InstrumentKind::Snare | InstrumentKind::Tom | InstrumentKind::HiHat | InstrumentKind::Cymbal | InstrumentKind::Percussion)
    }

    /// General MIDI program (0-based) for pitched instruments.
    pub fn gm_program(self) -> u8 {
        match self {
            InstrumentKind::Piano => 0,
            InstrumentKind::Plucked => 24,
            InstrumentKind::Harp => 46,
            InstrumentKind::Bells => 9,
            InstrumentKind::Organ => 16,
            InstrumentKind::Strings => 48,
            InstrumentKind::Choir => 52,
            InstrumentKind::Brass => 61,
            InstrumentKind::Flute => 73,
            InstrumentKind::Clarinet => 71,
            InstrumentKind::Reed => 68,
            InstrumentKind::SynthLead => 81,
            InstrumentKind::Bass => 33,
            _ => 0,
        }
    }

    /// General MIDI drum key for percussion.
    pub fn gm_drum_key(self) -> u8 {
        match self {
            InstrumentKind::Kick => 36,
            InstrumentKind::Snare => 38,
            InstrumentKind::Tom => 45,
            InstrumentKind::HiHat => 42,
            InstrumentKind::Cymbal => 49,
            _ => 39,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct InstrumentGuess {
    pub kind: InstrumentKind,
    /// 0..1
    pub confidence: f32,
}

impl InstrumentGuess {
    /// Like [`label`](Self::label) with the short name.
    pub fn short_label(&self) -> String {
        if self.confidence < 0.5 {
            format!("{}?", self.kind.short_name())
        } else {
            self.kind.short_name().to_string()
        }
    }

    /// "Flauta", or "Flauta?" when unsure.
    pub fn label(&self) -> String {
        if self.confidence < 0.5 {
            format!("{}?", self.kind.name())
        } else {
            self.kind.name().to_string()
        }
    }
}

/// Measured traits of a sample, as used by the classifier (exposed for display/tests).
#[derive(Clone, Debug, Default)]
pub struct Traits {
    /// Median MIDI note it is played at.
    pub median_note: Option<f64>,
    /// Attack time in ms (0 = instant).
    pub attack_ms: f64,
    /// True if notes hold their level (looped sample and envelope that sustains).
    pub sustains: bool,
    /// Spectral centroid in harmonics (1 = pure sine).
    pub brightness: f64,
    /// Energy of odd harmonics (3,5,7…) over even ones (2,4,6…).
    pub odd_even: f64,
    /// Share of energy in the fundamental.
    pub fundamental: f64,
    /// Loop length in samples (0 = not looped). Long loops (thousands of samples)
    /// hold a recorded ensemble or vibrato rather than a single wave cycle.
    pub loop_len: usize,
    /// Zero-crossing frequency of the attack at playback rate, Hz (percussion).
    pub zcr_hz: f64,
    /// Typical note length in ms.
    pub note_ms: f64,
}

/// ADSR attack times (ms) per AR value, from the hardware rate table.
const ATTACK_MS: [f64; 16] = [4100.0, 2600.0, 1500.0, 1000.0, 640.0, 380.0, 260.0, 160.0, 96.0, 64.0, 40.0, 24.0, 16.0, 10.0, 6.0, 0.0];

/// Attack time and whether the level holds, from the most common ADSR/GAIN of the notes.
fn envelope(notes: &[&NoteEvent]) -> (f64, bool) {
    let mut counts: std::collections::HashMap<(u8, u8, u8), usize> = Default::default();
    for n in notes {
        *counts.entry((n.adsr1, n.adsr2, n.gain)).or_default() += 1;
    }
    let Some(((a1, a2, g), _)) = counts.into_iter().max_by_key(|x| x.1) else { return (0.0, true) };
    if a1 & 0x80 != 0 {
        let ar = (a1 & 0x0F) as usize;
        let sl = a2 >> 5; // sustain level (n+1)/8
        let sr = a2 & 0x1F; // 0 = holds, higher = fades faster
        // SR $0B and below fade by less than 1/e in 1.5 s: held for musical purposes.
        let sustains = sl >= 3 && sr <= 0x0B;
        (ATTACK_MS[ar], sustains)
    } else {
        match g >> 5 {
            0..=3 => (0.0, true),       // direct level
            4 | 5 => (0.0, false),      // decreasing
            _ => (200.0, true),         // increasing: slow attack
        }
    }
}

/// Harmonic amplitudes 1..=16 of a periodic signal with period `period` samples.
fn harmonics(x: &[f32], period: f64) -> [f64; 16] {
    let mut out = [0f64; 16];
    let n = ((x.len() as f64 / period).floor() * period) as usize;
    if n < 16 {
        return out;
    }
    // Only harmonics below the sample's own Nyquist frequency exist.
    let usable = ((period / 2.0).ceil() as usize - 1).clamp(1, 16);
    for (k, o) in out.iter_mut().enumerate().take(usable) {
        let w = 2.0 * std::f64::consts::PI * (k + 1) as f64 / period;
        let (mut re, mut im) = (0.0, 0.0);
        for (i, &v) in x[..n].iter().enumerate() {
            re += v as f64 * (w * i as f64).cos();
            im += v as f64 * (w * i as f64).sin();
        }
        *o = (re * re + im * im).sqrt() / n as f64;
    }
    out
}

/// Measure a sample. `base_hz` is its fundamental at pitch $1000.
pub fn traits(dec: &DecodedSample, base_hz: Option<f64>, notes: &[&NoteEvent], note_of: &dyn Fn(&NoteEvent) -> f64) -> Traits {
    let mut t = Traits::default();
    let (attack, holds) = envelope(notes);
    t.attack_ms = attack;
    t.loop_len = dec.loop_len().unwrap_or(0);
    t.sustains = holds && t.loop_len > 0;
    let mut ms: Vec<f64> = notes.iter().map(|n| (n.end - n.start) as f64 * 1000.0 / SAMPLE_RATE as f64).collect();
    ms.sort_by(|a, b| a.partial_cmp(b).unwrap());
    t.note_ms = ms.get(ms.len() / 2).copied().unwrap_or(0.0);
    let mut pitches: Vec<f64> = notes.iter().map(|n| note_of(n)).filter(|m| m.is_finite()).collect();
    pitches.sort_by(|a, b| a.partial_cmp(b).unwrap());
    t.median_note = pitches.get(pitches.len() / 2).copied();
    // Typical playback rate (pitch register → samples per second).
    let mut p: Vec<u16> = notes.iter().map(|n| n.pitch).collect();
    p.sort_unstable();
    let rate = p.get(p.len() / 2).map(|&v| SAMPLE_RATE as f64 * v as f64 / 4096.0).unwrap_or(SAMPLE_RATE as f64);
    // Attack part, for percussion: zero crossings per second.
    let head: Vec<f32> = dec.pcm.iter().take(2048).map(|&v| v as f32).collect();
    if head.len() > 64 {
        let zc = head.windows(2).filter(|w| (w[0] >= 0.0) != (w[1] >= 0.0)).count();
        t.zcr_hz = zc as f64 / 2.0 * rate / head.len() as f64;
    }
    // Steady part for the harmonic content: the loop repeated, or the middle.
    if let Some(hz) = base_hz {
        let mut period = SAMPLE_RATE as f64 / hz;
        let steady: Vec<f32> = match dec.loop_start {
            Some(ls) if dec.pcm.len() > ls + 2 => {
                // A looped sample repeats exactly every loop: make the period divide
                // the loop so the harmonics fall on exact bins (no leakage).
                let l = dec.pcm.len() - ls;
                let cycles = (l as f64 / period).round().max(1.0);
                period = l as f64 / cycles;
                let reps = (4096 / l).max(1);
                dec.pcm[ls..].iter().cycle().take(l * reps).map(|&v| v as f32).collect()
            }
            _ => {
                let st = dec.pcm.len() / 4;
                dec.pcm[st..].iter().take(4096).map(|&v| v as f32).collect()
            }
        };
        let h = harmonics(&steady, period);
        let mut e: Vec<f64> = h.iter().map(|a| a * a).collect();
        let total: f64 = e.iter().sum::<f64>().max(1e-9);
        // Nearly all energy on even harmonics: the sound really repeats twice per
        // detected period, so it is heard an octave higher.
        let odd_share: f64 = e.iter().step_by(2).sum::<f64>() / total;
        if odd_share < 0.15 {
            e = e.iter().skip(1).step_by(2).copied().collect();
            t.median_note = t.median_note.map(|m| m + 12.0);
        }
        let total: f64 = e.iter().sum::<f64>().max(1e-9);
        t.brightness = e.iter().enumerate().map(|(k, v)| (k + 1) as f64 * v).sum::<f64>() / total;
        t.fundamental = e[0] / total;
        let odd: f64 = e.iter().enumerate().filter(|(k, _)| k % 2 == 0 && *k >= 2).map(|x| x.1).sum();
        let even: f64 = e.iter().enumerate().filter(|(k, _)| k % 2 == 1).map(|x| x.1).sum();
        t.odd_even = odd / even.max(total * 1e-4);
    }
    t
}

/// Classify from measured traits. `noise` = played through the noise generator.
pub fn classify(t: &Traits, pitched: bool, noise: bool) -> InstrumentGuess {
    use InstrumentKind::*;
    let g = |kind, confidence: f32| InstrumentGuess { kind, confidence };
    if noise {
        return if t.note_ms > 250.0 { g(Cymbal, 0.6) } else { g(HiHat, 0.7) };
    }
    if !pitched {
        let z = t.zcr_hz;
        return if z < 250.0 {
            g(Kick, 0.65)
        } else if z < 900.0 {
            g(if t.note_ms < 400.0 { Snare } else { Tom }, 0.45)
        } else if z < 2500.0 {
            if t.note_ms > 600.0 { g(Cymbal, 0.45) } else { g(Snare, 0.6) }
        } else if t.note_ms > 300.0 || t.loop_len > 0 {
            g(Cymbal, 0.55)
        } else {
            g(HiHat, 0.6)
        };
    }
    let note = t.median_note.unwrap_or(60.0);
    let bright = t.brightness;
    let hollow = t.odd_even > 4.0 && t.fundamental < 0.9;
    let pure = t.fundamental > 0.85 && bright < 1.4;
    // Very low register: bass whatever its timbre.
    if note < 47.0 {
        return g(Bass, if note < 43.0 { 0.75 } else { 0.55 });
    }
    // Slow attack and held: bowed strings or a pad/choir.
    if t.attack_ms >= 90.0 && t.sustains {
        return if bright >= 1.7 { g(Strings, 0.6) } else { g(Choir, 0.45) };
    }
    // A long recorded loop that is held: an ensemble (strings, voices).
    if t.sustains && t.loop_len > 1000 {
        return if bright < 1.15 { g(Choir, 0.5) } else { g(Strings, 0.55) };
    }
    if !t.sustains {
        // Struck or plucked: fades out.
        if note >= 84.0 && bright < 2.2 {
            return g(Bells, 0.55);
        }
        return if bright >= 1.7 {
            g(Piano, 0.55)
        } else if bright >= 1.3 {
            g(Plucked, 0.45)
        } else {
            g(Harp, 0.4)
        };
    }
    // Held notes with a quick start: winds, brass, organ, synth.
    if pure {
        return g(Flute, 0.6);
    }
    if hollow {
        return g(Clarinet, 0.5);
    }
    if bright >= 4.0 {
        return g(SynthLead, 0.45);
    }
    if bright >= 1.6 {
        return g(Brass, 0.5);
    }
    if t.attack_ms >= 30.0 {
        return g(Strings, 0.4);
    }
    if t.attack_ms < 10.0 {
        return g(Organ, 0.4);
    }
    g(Reed, 0.4)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_of(wave: impl Fn(f64) -> f64, period: usize, cycles: usize) -> DecodedSample {
        let pcm: Vec<i16> = (0..period * cycles).map(|i| (wave(i as f64 / period as f64) * 14000.0) as i16).collect();
        DecodedSample { loop_start: Some(period * (cycles - 1)), pcm, start_addr: 0, loop_addr: 0 }
    }

    fn note(pitch: u16, adsr1: u8, adsr2: u8, len: u64) -> NoteEvent {
        NoteEvent { pitch, adsr1, adsr2, start: 0, end: len, keyed: true, ..Default::default() }
    }

    fn guess(dec: &DecodedSample, base: f64, n: NoteEvent, midi: f64) -> InstrumentKind {
        let notes = [&n];
        let t = traits(dec, Some(base), &notes, &|_| midi);
        classify(&t, true, false).kind
    }

    #[test]
    fn typical_waveforms() {
        use std::f64::consts::PI;
        let sine = sample_of(|p| (2.0 * PI * p).sin(), 32, 64);
        let square = sample_of(|p| if p.fract() < 0.5 { 1.0 } else { -1.0 }, 32, 64);
        let saw = sample_of(|p| 2.0 * p.fract() - 1.0, 32, 64);
        let held_fast = (0x8F, 0xE0); // instant attack, sustain level 8/8, no fade
        let held_slow = (0x86, 0xE0); // slow attack
        let fades = (0x8F, 0x2C); // low sustain level, fades
        let hz = 1000.0;
        assert_eq!(guess(&sine, hz, note(0x1000, held_fast.0, held_fast.1, 16000), 72.0), InstrumentKind::Flute);
        assert_eq!(guess(&square, hz, note(0x1000, held_fast.0, held_fast.1, 16000), 72.0), InstrumentKind::Clarinet);
        assert_eq!(guess(&saw, hz, note(0x1000, held_slow.0, held_slow.1, 16000), 67.0), InstrumentKind::Strings);
        assert_eq!(guess(&saw, hz, note(0x1000, fades.0, fades.1, 8000), 64.0), InstrumentKind::Piano);
        assert_eq!(guess(&sine, hz, note(0x400, held_fast.0, held_fast.1, 8000), 38.0), InstrumentKind::Bass);
        assert_eq!(guess(&saw, hz, note(0x1000, held_fast.0, held_fast.1, 16000), 70.0), InstrumentKind::Brass);
    }

    #[test]
    fn drums_by_brightness() {
        let mut x: u32 = 1;
        let mut noise = || {
            x ^= x << 13;
            x ^= x >> 17;
            x ^= x << 5;
            (x % 20000) as i16 - 10000
        };
        // Low thump: slow wave.
        let kick = DecodedSample { pcm: (0..3000).map(|i| ((i as f64 * 0.02).sin() * 14000.0 * (1.0 - i as f64 / 3000.0)) as i16).collect(), loop_start: None, start_addr: 0, loop_addr: 0 };
        let hat = DecodedSample { pcm: (0..1500).map(|_| noise()).collect(), loop_start: None, start_addr: 0, loop_addr: 0 };
        let n = note(0x1000, 0x8F, 0x00, 2000);
        let t_k = traits(&kick, None, &[&n], &|_| f64::NAN);
        let t_h = traits(&hat, None, &[&n], &|_| f64::NAN);
        assert_eq!(classify(&t_k, false, false).kind, InstrumentKind::Kick, "{t_k:?}");
        assert_eq!(classify(&t_h, false, false).kind, InstrumentKind::HiHat, "{t_h:?}");
        assert_eq!(classify(&t_h, false, true).kind, InstrumentKind::HiHat);
    }
}
