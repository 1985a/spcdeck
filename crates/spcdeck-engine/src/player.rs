//! The player: emulation + loop plan + fade + seeking + resampling + effects.

use crate::effects::Effects;
use spc_core::{Apu, Cpu, DspOptions, Interpolation, SpcFile, VoiceInfo, SAMPLE_RATE};
use spc_tools::Analysis;
use std::path::PathBuf;
use std::sync::Arc;

const SR: u64 = SAMPLE_RATE as u64;
const SNAPSHOT_EVERY: u64 = SR * 5;

/// A loaded song.
#[derive(Clone, Debug)]
pub struct Song {
    pub path: Option<PathBuf>,
    /// Name shown in lists (file name or archive entry).
    pub display_name: String,
    pub spc: SpcFile,
}

impl Song {
    pub fn title(&self) -> String {
        if self.spc.tags.title.is_empty() {
            self.display_name.clone()
        } else {
            self.spc.tags.title.clone()
        }
    }
}

/// How long a song plays before fading out.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LoopMode {
    /// Intro + the loop N times (needs the loop analysis; falls back to the tags).
    Count(u32),
    /// Never end.
    Infinite,
    /// Use the ID666/xid6 length.
    Tags,
}

impl Default for LoopMode {
    fn default() -> Self {
        LoopMode::Count(2)
    }
}

#[derive(Clone, Debug)]
pub struct PlaybackSettings {
    pub interpolation: Interpolation,
    pub dsp_options: DspOptions,
    /// Voices muted by the user (bit n = voice n).
    pub mute_mask: u8,
    pub solo: Option<u8>,
    pub levels: [f32; 8],
    pub pan: [f32; 8],
    pub click: bool,
    pub click_bpm: Option<f64>,
    /// -6..=+6 semitones.
    pub pitch_semitones: i32,
    /// Playback speed (changes pitch too), 0.01..8.0.
    pub speed: f64,
    /// Song tempo without pitch change, for practising (0.25..2.0).
    pub tempo: f64,
    /// Output volume, 0.05..4.0.
    pub volume: f64,
    pub bass_boost: bool,
    pub lowpass: bool,
    pub reverse_stereo: bool,
    pub loop_mode: LoopMode,
    /// Fade length override in seconds.
    pub fade_seconds: Option<f64>,
    /// A-B repeat points in song samples.
    pub ab: Option<(u64, u64)>,
}

impl Default for PlaybackSettings {
    fn default() -> Self {
        PlaybackSettings {
            interpolation: Interpolation::Gaussian,
            dsp_options: DspOptions::default(),
            mute_mask: 0,
            solo: None,
            levels: [1.; 8],
            pan: [0.; 8],
            click: false,
            click_bpm: None,
            pitch_semitones: 0,
            speed: 1.0,
            tempo: 1.0,
            volume: 1.0,
            bass_boost: false,
            // The console's analog output stage filters the top end; on by default
            // so it sounds like a real SNES.
            lowpass: true,
            reverse_stereo: false,
            loop_mode: LoopMode::default(),
            fade_seconds: None,
            ab: None,
        }
    }
}

impl PlaybackSettings {
    /// Sound like the real console: hardware Gaussian interpolation, analog
    /// low-pass, every DSP feature on, no extra effects, normal pitch and speed.
    /// Loop, volume and mute choices are kept.
    pub fn reset_to_hardware(&mut self) {
        let d = PlaybackSettings::default();
        self.interpolation = d.interpolation;
        self.dsp_options = d.dsp_options;
        self.levels = [1.; 8];
        self.pan = [0.; 8];
        self.click = false;
        self.pitch_semitones = 0;
        self.speed = 1.0;
        self.tempo = 1.0;
        self.bass_boost = false;
        self.lowpass = true;
        self.reverse_stereo = false;
    }

    /// One pan law for monitoring, offline rendering and writing note volumes.
    pub fn stereo_gains(&self, voice: usize) -> [f32; 2] {
        let gain = self.levels[voice].clamp(0., 2.);
        let pan = self.pan[voice].clamp(-1., 1.);
        [gain * (1. - pan.max(0.)), gain * (1. + pan.min(0.))]
    }

    /// The transport uses u64::MAX while only marker A exists.
    pub fn repeat_range(&self) -> Option<(u64, u64)> {
        self.ab.filter(|&(a, b)| a < b && b != u64::MAX)
    }

    /// Effective mask of voices left out of the mix.
    pub fn effective_mute(&self) -> u8 {
        match self.solo {
            Some(v) => !(1u8 << v),
            None => self.mute_mask,
        }
    }
}

/// When the song ends.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PlaybackPlan {
    /// Fade starts here (song samples); `None` = plays forever.
    pub end: Option<u64>,
    pub fade: u64,
    /// True when `end` comes from the loop analysis.
    pub from_analysis: bool,
}

impl PlaybackPlan {
    pub fn total(&self) -> Option<u64> {
        self.end.map(|e| e + self.fade)
    }
}

/// What displays need, captured after each audio block.
#[derive(Clone, Debug, Default)]
pub struct VisState {
    pub wave: Vec<f32>,
    pub song_pos: u64,
    pub voices: [VoiceInfo; 8],
    /// Peak level of each voice since the last capture (0..1).
    pub voice_levels: [f32; 8],
    pub levels: [f32; 2],
    pub dsp_regs: Vec<u8>,
    pub cpu: Cpu,
    pub ports_out: [u8; 4],
    pub paused: bool,
    pub finished: bool,
}

struct Resampler {
    hist: [(f32, f32); 4],
    pos: f64,
}

#[derive(Default, Clone, Copy)]
struct KeyTone {
    phase: f32,
    hz: f32,
    level: f32,
    held: bool,
}

pub struct Player {
    wave: [f32; 512],
    wave_at: usize,
    keys: [KeyTone; 128],
    /// A note heard from the editor (32 kHz stereo) and where it is.
    audition: Option<(Vec<i16>, f64)>,
    beat_phase: f64,
    click_age: usize,
    downbeat: bool,
    pub song: Arc<Song>,
    apu: Apu,
    pub settings: PlaybackSettings,
    analysis: Option<Arc<Analysis>>,
    snapshots: Vec<(u64, Box<Apu>)>,
    ab_snapshot: Option<(u64, Box<Apu>, u64)>,
    /// Song time skipped by folding a seek back into the loop: song_pos() =
    /// emulated position + pos_offset. Lets "minute 13 of an endless loop" be
    /// reached by emulating only up to the same point of the first pass.
    pos_offset: u64,
    rs: Resampler,
    effects: Effects,
    pub paused: bool,
    pub finished: bool,
    voice_peaks: [f32; 8],
    peaks: [f32; 2],
}

impl Player {
    pub fn new(song: Arc<Song>, settings: PlaybackSettings) -> Self {
        let mut apu = Apu::from_spc(&song.spc);
        apu.dsp.record_events = false;
        let mut p = Player {
            wave: [0.; 512],
            wave_at: 0,
            keys: [KeyTone::default(); 128],
            audition: None,
            beat_phase: -1.,
            click_age: usize::MAX,
            downbeat: false,
            song,
            apu,
            settings,
            analysis: None,
            snapshots: Vec::new(),
            ab_snapshot: None,
            pos_offset: 0,
            rs: Resampler { hist: [(0.0, 0.0); 4], pos: 0.0 },
            effects: Effects::default(),
            paused: false,
            finished: false,
            voice_peaks: [0.0; 8],
            peaks: [0.0; 2],
        };
        p.apply_settings();
        p
    }

    /// Push the settings into the emulator. Call after changing `settings`.
    pub fn apply_settings(&mut self) {
        let s = &self.settings;
        self.apu.dsp.interpolation = s.interpolation;
        self.apu.dsp.options = s.dsp_options;
        self.apu.dsp.mute_mask = s.effective_mute();
        for i in 0..8 {
            self.apu.dsp.gains[i] = s.stereo_gains(i);
        }
        self.apu.dsp.pitch_scale = (2f64.powf(s.pitch_semitones as f64 / 12.0) * 65536.0).round() as u32;
        self.apu.tempo = s.tempo.clamp(0.05, 4.0);
        if let Some((a, b)) = s.ab {
            if self.ab_snapshot.as_ref().map(|x| x.0) != Some(a) || b <= a {
                self.ab_snapshot = None;
            }
        } else {
            self.ab_snapshot = None;
        }
    }

    pub fn set_analysis(&mut self, a: Arc<Analysis>) {
        self.analysis = Some(a);
    }

    pub fn analysis(&self) -> Option<&Arc<Analysis>> {
        self.analysis.as_ref()
    }

    pub fn apu(&self) -> &Apu {
        &self.apu
    }

    pub fn apu_mut(&mut self) -> &mut Apu {
        &mut self.apu
    }

    /// Position in song samples (32 kHz at tempo 1), independent of tempo/speed.
    pub fn song_pos(&self) -> u64 {
        self.raw_pos() + self.pos_offset
    }

    /// Position the emulator itself is at.
    fn raw_pos(&self) -> u64 {
        self.apu.cycles / 32
    }

    /// The same musical point inside the first pass of the loop, if known.
    fn fold(&self, target: u64) -> u64 {
        match self.analysis.as_ref().and_then(|a| a.song_loop) {
            Some(l) if l.length > 0 && target >= l.start + l.length => l.start + (target - l.start) % l.length,
            _ => target,
        }
    }

    pub fn plan(&self) -> PlaybackPlan {
        let tags = self.song.spc.tagged_length();
        let tag_fade = tags.map(|t| t.1).unwrap_or(8.0);
        let fade_s = self.settings.fade_seconds.unwrap_or(tag_fade).max(0.0);
        let fade = (fade_s * SR as f64) as u64;
        let tag_end = tags.map(|t| (t.0 * SR as f64) as u64);
        let ana = self.analysis.as_deref();
        // A song that really ends (no loop) stops when it ends.
        if let Some(e) = ana.filter(|a| a.song_loop.is_none()).and_then(|a| a.end) {
            if self.settings.loop_mode != LoopMode::Infinite {
                return PlaybackPlan { end: Some(e), fade: SR / 2, from_analysis: true };
            }
        }
        match self.settings.loop_mode {
            LoopMode::Infinite => PlaybackPlan { end: None, fade, from_analysis: false },
            LoopMode::Count(n) => match ana.and_then(|a| a.song_loop.map(|_| a.length_for_loops(n))).flatten() {
                Some(e) => PlaybackPlan { end: Some(e), fade, from_analysis: true },
                None => PlaybackPlan { end: Some(tag_end.unwrap_or(SR * 180)), fade, from_analysis: false },
            },
            LoopMode::Tags => PlaybackPlan { end: Some(tag_end.unwrap_or(SR * 180)), fade, from_analysis: false },
        }
    }

    /// Jump to a song position (song samples). Uses cached snapshots, so going
    /// back is instant and going forward only emulates the gap.
    pub fn seek(&mut self, target: u64) {
        self.seek_while(target, || true);
    }
    pub(crate) fn seek_while(&mut self, target: u64, keep: impl Fn() -> bool) {
        self.beat_phase = -1.;
        self.click_age = usize::MAX;
        // Either keep emulating forward from here, or jump to the same point of
        // the first loop pass; take whichever needs less emulation.
        let here = self.song_pos();
        let raw_here = self.raw_pos();
        let folded = self.fold(target);
        let snap_before = |raw: u64| self.snapshots.iter().rev().find(|(t, _)| *t <= raw).map(|s| s.0).unwrap_or(0);
        let fold_cost = folded - snap_before(folded);
        let forward_cost = if target >= here { target - here } else { u64::MAX };
        let (target, offset) = if forward_cost <= fold_cost { (raw_here + (target - here), self.pos_offset) } else { (folded, target - folded) };
        self.pos_offset = offset;
        let snap = self.snapshots.iter().rev().find(|(t, _)| *t <= target);
        let cur = self.raw_pos();
        if !(target >= cur && snap.map(|s| s.0 <= cur).unwrap_or(true)) {
            match snap {
                Some((_, apu)) => self.apu = (**apu).clone(),
                None => self.apu = Apu::from_spc(&self.song.spc),
            }
            self.apply_settings();
        }
        let saved_tempo = self.apu.tempo;
        self.apu.tempo = 1.0;
        // Skipping doesn't need audio: run the DSP in its fast mode, except for
        // the last half second so echo and interpolation history are real again.
        let fast_until = target.saturating_sub(16000);
        let mut steps = 0;
        while self.raw_pos() < target {
            if steps == 0 && !keep() {
                return;
            }
            steps = (steps + 1) & 4095;
            self.apu.dsp.fast = self.raw_pos() < fast_until;
            self.apu.run_sample();
            if !self.apu.dsp.fast {
                self.maybe_snapshot();
            }
        }
        self.apu.dsp.fast = false;
        self.apu.tempo = saved_tempo;
        self.finished = false;
        self.rs.hist = [(0.0, 0.0); 4];
    }

    /// Restart the song from the beginning.
    pub fn restart(&mut self) {
        self.seek(0);
    }

    fn maybe_snapshot(&mut self) {
        let pos = self.raw_pos();
        let slot = pos / SNAPSHOT_EVERY;
        if pos % SNAPSHOT_EVERY < 64 && self.snapshots.last().map(|s| s.0 / SNAPSHOT_EVERY < slot).unwrap_or(true) {
            if self.snapshots.len() >= 128 {
                self.snapshots.remove(0);
            }
            self.snapshots.push((pos, Box::new(self.apu.clone())));
        }
    }

    /// One native-rate frame with gain, fade and effects applied.
    fn next_source_frame(&mut self) -> (f32, f32) {
        if self.paused || self.finished {
            return (0.0, 0.0);
        }
        let (l, r) = self.apu.run_sample();
        let mut pos = self.song_pos();
        self.maybe_snapshot();

        // Voice meters (sampled; they only feed the displays).
        if pos.is_multiple_of(16) {
            for v in 0..8 {
                let info = self.apu.dsp.voice_info(v);
                let vol = ((info.vol_l as i32).abs() + (info.vol_r as i32).abs()) as f32 / 256.0;
                let lvl = (info.out as f32).abs() / 32768.0 * vol * 2.0;
                if lvl > self.voice_peaks[v] {
                    self.voice_peaks[v] = lvl;
                }
            }
        }

        if let Some((a, b)) = self.settings.ab {
            if b > a {
                if pos >= a && self.ab_snapshot.is_none() && pos < b {
                    self.ab_snapshot = Some((a, Box::new(self.apu.clone()), self.pos_offset));
                }
                if pos >= b {
                    match &self.ab_snapshot {
                        Some((_, snap, off)) => {
                            self.apu = (**snap).clone();
                            self.pos_offset = *off;
                            self.apply_settings();
                        }
                        None => self.seek(a),
                    }
                    pos = self.song_pos();
                    self.beat_phase = -1.;
                }
            }
        }

        let mut gain = self.settings.volume as f32 / 32768.0;
        let plan = self.plan();
        if let Some(end) = plan.end.filter(|_| !self.settings.repeat_range().is_some_and(|(a, _)| pos >= a)) {
            if pos >= end {
                if plan.fade == 0 || pos >= end + plan.fade {
                    self.finished = true;
                    return (0.0, 0.0);
                }
                gain *= 1.0 - (pos - end) as f32 / plan.fade as f32;
            }
        }
        let s = &self.settings;
        let (mut l, mut r) = self.effects.process(l as f32 * gain, r as f32 * gain, s.bass_boost, s.lowpass, s.reverse_stereo);
        if s.click {
            let bpm = s.click_bpm.or_else(|| self.analysis.as_ref().and_then(|a| a.bpm)).unwrap_or(120.);
            let origin = s.repeat_range().filter(|&(a, _)| pos >= a).map_or(0, |r| r.0);
            let beat = ((pos - origin) as f64 * bpm / (SR as f64 * 60.)).floor();
            if self.beat_phase != beat {
                self.beat_phase = beat;
                self.downbeat = beat as u64 % 4 == 0;
                self.click_age = 0;
            }
            if self.click_age < 1600 {
                let t = self.click_age as f32 / SR as f32;
                let click = (std::f32::consts::TAU * t * if self.downbeat { 1760. } else { 1100. }).sin() * (-100. * t).exp() * gain * 7500.;
                l += click;
                r += click;
                self.click_age += 1;
            }
        } else {
            self.beat_phase = -1.;
        }
        self.wave[self.wave_at] = (l + r) * 0.5;
        self.wave_at = (self.wave_at + 1) & 511;
        self.peaks[0] = self.peaks[0].max(l.abs());
        self.peaks[1] = self.peaks[1].max(r.abs());
        (l, r)
    }

    /// Local piano monitor, independent of the eight SPC voices and transport.
    pub fn keyboard(&mut self, held: u128) {
        for (i, k) in self.keys.iter_mut().enumerate() {
            let down = held & (1u128 << i) != 0;
            if down && !k.held {
                k.hz = 440. * 2.0f32.powf((i as f32 - 69.) / 12.);
                k.phase = 0.;
                k.level = 0.11;
            }
            k.held = down;
        }
    }

    /// Play a short sound over the music, whether it plays or is paused
    /// (the editor's instrument preview). A new one replaces the previous.
    pub fn audition(&mut self, pcm: Vec<i16>) {
        self.audition = (!pcm.is_empty()).then_some((pcm, 0.0));
    }

    /// Fill interleaved stereo `out` at `rate` Hz.
    pub fn render(&mut self, out: &mut [f32], rate: u32) {
        let step = SR as f64 * self.settings.speed.clamp(0.01, 8.0) / rate as f64;
        for frame in out.chunks_exact_mut(2) {
            while self.rs.pos >= 1.0 {
                self.rs.pos -= 1.0;
                let f = self.next_source_frame();
                self.rs.hist = [self.rs.hist[1], self.rs.hist[2], self.rs.hist[3], f];
            }
            // Cubic Hermite between hist[1] and hist[2].
            let t = self.rs.pos as f32;
            let h = &self.rs.hist;
            let herm = |a: f32, b: f32, c: f32, d: f32| {
                let c0 = b;
                let c1 = 0.5 * (c - a);
                let c2 = a - 2.5 * b + 2.0 * c - 0.5 * d;
                let c3 = 0.5 * (d - a) + 1.5 * (b - c);
                ((c3 * t + c2) * t + c1) * t + c0
            };
            frame[0] = herm(h[0].0, h[1].0, h[2].0, h[3].0).clamp(-1.0, 1.0);
            frame[1] = herm(h[0].1, h[1].1, h[2].1, h[3].1).clamp(-1.0, 1.0);
            self.rs.pos += step;
        }
        if let Some((pcm, pos)) = &mut self.audition {
            let step = SR as f64 / rate as f64;
            let vol = self.settings.volume as f32 / 32768.0;
            let frames = pcm.len() / 2;
            for f in out.chunks_exact_mut(2) {
                let i = *pos as usize;
                if i + 1 >= frames {
                    break;
                }
                let t = (*pos - i as f64) as f32;
                for (c, y) in f.iter_mut().enumerate() {
                    let v = pcm[i * 2 + c] as f32 * (1.0 - t) + pcm[i * 2 + 2 + c] as f32 * t;
                    *y = (*y + v * vol).clamp(-1., 1.);
                }
                *pos += step;
            }
            if *pos as usize + 1 >= frames {
                self.audition = None;
            }
        }
        for k in &mut self.keys {
            if k.level < 0.00001 {
                continue;
            }
            let decay = (-if k.held { 1.4 } else { 26. } / rate as f32).exp();
            let d = std::f32::consts::TAU * k.hz / rate as f32;
            for f in out.chunks_exact_mut(2) {
                let x = k.phase;
                let value = k.level * (x.sin() + 0.35 * (2. * x).sin() + 0.13 * (3. * x).sin()) * self.settings.volume as f32;
                k.phase = (x + d) % std::f32::consts::TAU;
                k.level *= decay;
                for y in f {
                    *y = (*y + value).clamp(-1., 1.);
                }
            }
        }
    }

    /// Render native 32 kHz interleaved stereo frames as floats, unclipped:
    /// with volume 1 and no fade, `x * 32768` gives back the chip's samples exactly.
    pub fn render_native_f32(&mut self, frames: usize) -> Vec<f32> {
        let mut out = Vec::with_capacity(frames.min(1 << 24) * 2);
        for _ in 0..frames {
            if self.finished {
                break;
            }
            let (l, r) = self.next_source_frame();
            if self.finished {
                break;
            }
            out.push(l);
            out.push(r);
        }
        out
    }

    /// Render native 32 kHz frames as 16-bit (for export).
    pub fn render_native_i16(&mut self, frames: usize) -> Vec<i16> {
        let mut out = Vec::with_capacity(frames * 2);
        for _ in 0..frames {
            if self.finished {
                break;
            }
            let (l, r) = self.next_source_frame();
            out.push((l * 32767.0).clamp(-32768.0, 32767.0) as i16);
            out.push((r * 32767.0).clamp(-32768.0, 32767.0) as i16);
        }
        out
    }

    pub fn capture(&mut self) -> VisState {
        let mut vis = VisState::default();
        self.capture_into(&mut vis);
        vis
    }

    /// Reuse the buffers in the audio callback rather than allocating each period.
    pub(crate) fn capture_into(&mut self, vis: &mut VisState) {
        let mut voices = [VoiceInfo::default(); 8];
        for (v, slot) in voices.iter_mut().enumerate() {
            *slot = self.apu.dsp.voice_info(v);
        }
        let mut wave = std::mem::take(&mut vis.wave);
        wave.clear();
        wave.extend_from_slice(&self.wave[self.wave_at..]);
        wave.extend_from_slice(&self.wave[..self.wave_at]);
        let mut dsp_regs = std::mem::take(&mut vis.dsp_regs);
        dsp_regs.clear();
        dsp_regs.extend_from_slice(&self.apu.dsp.regs);
        *vis = VisState {
            wave,
            song_pos: self.song_pos(),
            voices,
            voice_levels: self.voice_peaks,
            levels: self.peaks,
            dsp_regs,
            cpu: self.apu.cpu,
            ports_out: self.apu.port_out,
            paused: self.paused,
            finished: self.finished,
        };
        for p in self.voice_peaks.iter_mut() {
            *p *= 0.5;
        }
        self.peaks = [self.peaks[0] * 0.5, self.peaks[1] * 0.5];
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use spc_core::demo::*;
    use spc_tools::{analyze, AnalysisOptions};

    fn demo_song() -> Arc<Song> {
        Arc::new(Song { path: None, display_name: "demo".into(), spc: demo_spc() })
    }

    #[test]
    fn an_open_marker_is_not_a_repeat_range() {
        let mut s = PlaybackSettings { ab: Some((100, u64::MAX)), ..Default::default() };
        assert!(s.repeat_range().is_none());
        s.ab = Some((100, 120));
        assert_eq!(s.repeat_range(), s.ab);
    }

    #[test]
    fn metronome_matches_tempo_and_restarts_at_a() {
        for tempo in [0.5, 0.75, 1.] {
            let mut p = Player::new(
                demo_song(),
                PlaybackSettings { click: true, click_bpm: Some(120.), tempo, ab: Some((3200, 35200)), ..Default::default() },
            );
            p.seek(3200);
            let mut beats = Vec::new();
            for frame in 0..(66000. / tempo) as usize {
                p.next_source_frame();
                if p.click_age == 1 {
                    beats.push((frame, p.downbeat));
                }
            }
            assert_eq!(beats.len(), 5, "tempo {tempo}: {beats:?}");
            for (i, (sample, downbeat)) in beats.into_iter().enumerate() {
                assert!(sample.abs_diff((i as f64 * 16000. / tempo).round() as usize) < 32, "tempo {tempo} beat {i} frame {sample}");
                assert_eq!(downbeat, i % 2 == 0);
            }
        }
    }

    #[test]
    fn playback_clock_is_independent_of_bpm_and_block_size() {
        let mut songs = vec![demo_song()];
        if let Some(path) = std::env::var_os("SPCDECK_CLOCK_SONG") {
            let spc = spc_core::SpcFile::parse(&std::fs::read(path).unwrap()).unwrap();
            songs.push(Arc::new(Song { path: None, display_name: "Prueba".into(), spc }));
        }
        for song in songs {
            for rate in [32000, 44100, 48000, 96000] {
                let mut player = Player::new(song.clone(), Default::default());
                let mut plain = Player::new(song.clone(), Default::default());
                for bpm in [109., 81.75] {
                    let mut a = spc_tools::Analysis::default();
                    a.bpm = Some(bpm);
                    player.set_analysis(Arc::new(a));
                    let mut rendered = vec![0f32; 2 * rate as usize];
                    for block in rendered.chunks_mut(1024 * 2) {
                        player.render(block, rate);
                    }
                    let mut reference = vec![0f32; rendered.len()];
                    plain.render(&mut reference, rate);
                    assert_eq!(player.song_pos(), plain.song_pos());
                    assert!(rendered == reference);
                }
                assert!(player.song_pos().abs_diff(64000) <= 4, "{} Hz · {}", rate, player.song_pos());
            }
        }
    }

    #[test]
    fn monitor_plays_while_paused_without_advancing() {
        let mut p = Player::new(demo_song(), Default::default());
        p.paused = true;
        let mut buf = [0f32; 2048];
        p.keyboard(1 << 69);
        p.render(&mut buf, 48000);
        assert!(buf.iter().any(|s| s.abs() > 0.03));
        assert_eq!(p.song_pos(), 0);
        p.keyboard(0);
        for _ in 0..25 {
            p.render(&mut buf, 48000);
        }
        assert!(buf.iter().all(|s| s.abs() < 0.0001));
    }

    #[test]
    fn mixer_limits_solo_and_mute_reach_the_pcm() {
        let render = |level: f32, pan: f32, solo: Option<u8>, mute_mask: u8| {
            let mut s = PlaybackSettings { levels: [level; 8], pan: [pan; 8], solo, mute_mask, ..Default::default() };
            s.dsp_options.disable_echo = true;
            let pcm = Player::new(demo_song(), s).render_native_i16(48000);
            let mut energy = [0f64; 2];
            for f in pcm.as_chunks::<2>().0 {
                for c in 0..2 {
                    energy[c] += (f[c] as f64).powi(2);
                }
            }
            energy
        };
        assert_eq!(render(0., 0., None, 0), [0.; 2]);
        assert_eq!(render(1., 0., None, 0xff), [0.; 2]);
        let solo = render(1., 0., Some(0), 0xff);
        assert_eq!(solo, render(1., 0., None, 0xfe));
        assert!(solo.iter().all(|&n| n > 0.));
        assert_eq!(render(1., 1., Some(0), 0), [0., solo[1]]);
        assert_eq!(render(1., -1., Some(0), 0), [solo[0], 0.]);
        let double = render(2., 0., Some(0), 0);
        for i in 0..2 {
            assert!((double[i] / solo[i] - 4.).abs() < 0.02);
        }
    }

    #[test]
    fn mixer_and_metronome_have_independent_output() {
        let mut s = PlaybackSettings::default();
        s.pan = [-1.; 8];
        s.dsp_options.disable_echo = true;
        let mut p = Player::new(demo_song(), s.clone());
        let pcm = p.render_native_i16(20000);
        assert!(pcm.chunks_exact(2).any(|f| f[0] != 0));
        assert!(pcm.chunks_exact(2).all(|f| f[1] == 0));
        s.levels = [0.; 8];
        let mut p = Player::new(demo_song(), s.clone());
        assert!(p.render_native_i16(20000).iter().all(|&v| v == 0));
        s.click = true;
        s.click_bpm = Some(120.);
        let pcm = Player::new(demo_song(), s).render_native_i16(20000);
        for start in [0, 32000] {
            assert!(pcm[start..start + 1000].iter().any(|v| v.unsigned_abs() > 300));
        }
        assert!(pcm[4000..30000].iter().all(|&v| v == 0));
    }

    #[test]
    fn loop_count_sets_the_end() {
        let song = demo_song();
        let a = Arc::new(analyze(&song.spc, &AnalysisOptions::default()));
        let mut p = Player::new(song.clone(), PlaybackSettings { loop_mode: LoopMode::Count(3), ..Default::default() });
        p.set_analysis(a.clone());
        let plan = p.plan();
        let l = a.song_loop.unwrap();
        assert_eq!(plan.end, Some(l.start + 3 * l.length));
        p.settings.loop_mode = LoopMode::Infinite;
        assert_eq!(p.plan().end, None);
    }

    #[test]
    fn plays_until_fade_out_then_finishes() {
        let song = demo_song();
        let a = Arc::new(analyze(&song.spc, &AnalysisOptions::default()));
        let mut p = Player::new(song, PlaybackSettings { loop_mode: LoopMode::Count(1), fade_seconds: Some(1.0), ..Default::default() });
        p.set_analysis(a.clone());
        let pcm = p.render_native_i16(SR as usize * 30);
        let l = a.song_loop.unwrap();
        let expected = (l.start + l.length + SR) as usize * 2;
        assert!(p.finished);
        assert!((pcm.len() as i64 - expected as i64).abs() < 200, "{} vs {}", pcm.len(), expected);
    }

    #[test]
    fn seeking_back_and_forth_is_consistent() {
        let song = demo_song();
        let mut p = Player::new(song.clone(), PlaybackSettings::default());
        p.seek(SR * 12);
        let a: Vec<i16> = p.render_native_i16(1000);
        p.seek(SR * 3);
        p.seek(SR * 12);
        let b: Vec<i16> = p.render_native_i16(1000);
        let close = a.iter().zip(&b).filter(|(x, y)| (**x as i32 - **y as i32).abs() <= 2).count();
        assert!(close as f64 / a.len() as f64 > 0.98);
    }

    #[test]
    fn far_seek_in_a_loop_is_fast_and_lands_on_the_same_music() {
        let song = demo_song();
        let a = Arc::new(analyze(&song.spc, &AnalysisOptions::default()));
        let l = a.song_loop.unwrap();
        let mut p = Player::new(song.clone(), PlaybackSettings { loop_mode: LoopMode::Infinite, ..Default::default() });
        p.set_analysis(a.clone());
        // Minute 13: folded into the first pass, so this is quick.
        let target = SR * 60 * 13 + 1234;
        let t = std::time::Instant::now();
        p.seek(target);
        assert!(t.elapsed().as_millis() < 500, "seek took {:?}", t.elapsed());
        assert_eq!(p.song_pos(), target);
        // Same music as the equivalent point of the first pass.
        let mut q = Player::new(song, PlaybackSettings { loop_mode: LoopMode::Infinite, ..Default::default() });
        q.set_analysis(a);
        q.seek(l.start + (target - l.start) % l.length);
        let x = p.render_native_i16(4000);
        let y = q.render_native_i16(4000);
        let close = x.iter().zip(&y).filter(|(a, b)| (**a as i32 - **b as i32).abs() <= 2).count();
        assert!(close as f64 / x.len() as f64 > 0.98);
        // Playing on keeps counting from minute 13.
        assert!(p.song_pos() >= target + 4000);
    }

    #[test]
    fn ab_repeat_jumps_back() {
        let song = demo_song();
        let mut p = Player::new(song, PlaybackSettings { ab: Some((SR * 2, SR * 3)), loop_mode: LoopMode::Infinite, ..Default::default() });
        p.render_native_i16(SR as usize * 5);
        let pos = p.song_pos();
        assert!((SR * 2..SR * 3).contains(&pos), "pos {pos}");
    }
}
