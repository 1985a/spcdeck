//! Piano practice: the player plays one voice of the song on a MIDI keyboard
//! (or the computer keyboard / mouse) and gets scored.
//!
//! - **Esperar** (wait): the song stops at each note of the practised voice until
//!   it is played (every note of a chord), like the "wait mode" of piano tutors.
//! - **Ritmo** (rhythm): the song keeps going; each note counts as a hit if it is
//!   played within a time window around its start, and the timing error is kept.
//!
//! Positions are in song samples (32 kHz) as reported by the player; a practice
//! tempo below 100 % slows the song, so windows are scaled by it.

use spcdeck_i18n::{tk, tr};
use spc_tools::Analysis;
use std::collections::{BTreeSet, VecDeque};
use std::time::{Duration, Instant};

const SR: f64 = 32000.0;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum PracticeMode {
    #[default]
    Off,
    Wait,
    Rhythm,
}

impl PracticeMode {
    /// Name in the language in use.
    pub fn name(self) -> &'static str {
        tr(self.key())
    }
    /// Spanish name, stable across languages (stored in the practice history).
    pub fn key(self) -> &'static str {
        match self {
            PracticeMode::Off => tk("Apagada"),
            PracticeMode::Wait => tk("Esperar notas"),
            PracticeMode::Rhythm => tk("Ritmo"),
        }
    }
    pub fn next(self) -> Self {
        match self {
            PracticeMode::Off => PracticeMode::Wait,
            PracticeMode::Wait => PracticeMode::Rhythm,
            PracticeMode::Rhythm => PracticeMode::Off,
        }
    }
}

#[derive(Clone, Debug, Default)]
pub struct PracticeStats {
    /// Notes of the song played right.
    pub hits: u32,
    /// Keys played that were not asked for.
    pub wrong: u32,
    /// Notes of the song that went by unplayed (rhythm mode).
    pub missed: u32,
    pub streak: u32,
    pub best_streak: u32,
    /// Sum of |timing error| in real milliseconds over `timed` hits (rhythm mode).
    pub timing_sum_ms: f64,
    pub timed: u32,
}

impl PracticeStats {
    /// Share of right notes among everything played or missed, 0..=100.
    pub fn accuracy(&self) -> Option<f64> {
        let total = self.hits + self.wrong + self.missed;
        (total > 0).then(|| self.hits as f64 * 100.0 / total as f64)
    }
    pub fn mean_timing_ms(&self) -> Option<f64> {
        (self.timed > 0).then(|| self.timing_sum_ms / self.timed as f64)
    }
}

/// What the app should do with playback after an update.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PracticeAction {
    None,
    Pause,
    Resume,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
struct Target {
    start: u64,
    voice: u8,
    key: i32,
}

pub struct Practice {
    pub mode: PracticeMode,
    /// Accept the right note in any octave (for small keyboards or beginners).
    pub ignore_octave: bool,
    /// Silence the practised voice so the player supplies it.
    pub play_myself: bool,
    /// Voice muted for that, and whether it was muted before.
    muted: u8,
    pub timing_window: f64,
    pub piano: bool,
    pub stats: PracticeStats,
    /// Keys the user holds down now.
    held: BTreeSet<i32>,
    inputs: VecDeque<(i32, Instant)>,
    /// Keys struck for the chord being waited on.
    struck: BTreeSet<i32>,
    /// Notes already played or counted as missed.
    done: BTreeSet<Target>,
    /// Notes before this position are not asked for (practice started or the
    /// user jumped elsewhere in the song).
    since: Option<u64>,
    range: Option<(u64, u64)>,
    last_pos: u64,
    last_update: Option<Instant>,
    /// The chord being waited on (wait mode), as keys and as notes.
    due: Vec<i32>,
    due_targets: Vec<Target>,
    paused_by_us: bool,
    /// Recent judgements for display: key, right or wrong, when.
    feedback: VecDeque<(i32, bool, Instant)>,
}

impl Default for Practice {
    fn default() -> Self {
        Self::new()
    }
}

impl Practice {
    pub fn new() -> Self {
        Practice {
            mode: PracticeMode::Off,
            ignore_octave: false,
            play_myself: true,
            muted: 0,
            timing_window: 0.2,
            piano: true,
            stats: PracticeStats::default(),
            held: BTreeSet::new(),
            inputs: VecDeque::new(),
            struck: BTreeSet::new(),
            done: BTreeSet::new(),
            since: None,
            range: None,
            last_pos: 0,
            last_update: None,
            due: Vec::new(),
            due_targets: Vec::new(),
            paused_by_us: false,
            feedback: VecDeque::new(),
        }
    }

    pub fn set_mode(&mut self, mode: PracticeMode) {
        if mode != self.mode {
            self.mode = mode;
            self.restart();
        }
    }

    /// Clear the score and start asking from the current position.
    pub fn restart(&mut self) {
        self.stats = PracticeStats::default();
        self.done.clear();
        self.struck.clear();
        self.since = None;
        self.last_update = None;
        self.inputs.clear();
        self.due_targets.clear();
        self.due.clear();
        self.feedback.clear();
    }

    /// Restore only the mutes owned by practice. A user pause must survive leaving the tab.
    pub fn stop(&mut self, engine: &mut crate::Engine) {
        self.release_keys();
        self.set_mode(PracticeMode::Off);
        let resume = std::mem::take(&mut self.paused_by_us);
        engine.with_player(|p| {
            p.keyboard(0);
            if resume {
                p.paused = false;
            }
        });
        if self.muted != 0 {
            engine.update_settings(|s| s.mute_mask &= !self.muted);
            self.muted = 0;
        }
    }

    pub fn release_keys(&mut self) {
        self.held.clear();
        self.inputs.clear();
    }
    pub fn note_on(&mut self, key: i32) {
        self.held.insert(key);
        self.inputs.push_back((key, Instant::now()));
    }

    pub fn note_off(&mut self, key: i32) {
        self.held.remove(&key);
    }

    pub fn held(&self) -> impl Iterator<Item = i32> + '_ {
        self.held.iter().copied()
    }

    /// Keys of the chord the song is waiting for (wait mode).
    pub fn due(&self) -> &[i32] {
        &self.due
    }

    /// Give up on the chord being waited for (counts as missed); playback resumes
    /// on the next update.
    pub fn skip(&mut self) {
        for t in std::mem::take(&mut self.due_targets) {
            self.since = Some(t.start + 1);
            self.stats.missed += 1;
        }
        self.stats.streak = 0;
        self.due.clear();
        self.struck.clear();
    }

    /// True while playback is stopped waiting for the user.
    pub fn waiting(&self) -> bool {
        self.paused_by_us
    }

    /// Recent right (true) / wrong (false) keys, newest last, for highlighting.
    pub fn feedback(&self, within: Duration) -> Vec<(i32, bool)> {
        let now = Instant::now();
        self.feedback.iter().filter(|f| now.duration_since(f.2) < within).map(|f| (f.0, f.1)).collect()
    }

    fn same(&self, a: i32, b: i32) -> bool {
        if self.ignore_octave {
            a.rem_euclid(12) == b.rem_euclid(12)
        } else {
            a == b
        }
    }

    fn judge(&mut self, key: i32, ok: bool) {
        self.feedback.push_back((key, ok, Instant::now()));
        while self.feedback.len() > 32 {
            self.feedback.pop_front();
        }
        if ok {
            self.stats.hits += 1;
            self.stats.streak += 1;
            self.stats.best_streak = self.stats.best_streak.max(self.stats.streak);
        } else {
            self.stats.wrong += 1;
            self.stats.streak = 0;
        }
    }

    /// Notes of `voices` starting in `[from, to)` (song positions), keys transposed.
    fn targets(tl: &Analysis, from: u64, to: u64, voices: &[u8], transpose: i32) -> Vec<Target> {
        let mut out: Vec<_> = tl
            .attacks(from, to, voices)
            .into_iter()
            .map(|(start, _, n)| Target { start, voice: n.voice, key: tl.note_number(n) + transpose })
            .collect();
        // Two SPC voices in unison need only one piano key.
        out.sort_by_key(|t| (t.start, t.key, t.voice));
        out.dedup_by_key(|t| (t.start, t.key));
        out
    }

    /// One step against a running engine: follow its position, pause and resume
    /// it, and silence the practised voice when `play_myself` is on.
    pub fn drive(&mut self, engine: &mut crate::Engine, voices: &[u8]) {
        let vis = engine.vis();
        let range = engine.settings.repeat_range();
        if self.range != range {
            self.range = range;
            self.since = None;
            self.done.clear();
        }
        if !vis.finished || self.mode == PracticeMode::Off {
            let tl = engine.analysis.clone().filter(|a| a.complete).or_else(|| engine.timeline.clone()).or_else(|| engine.analysis.clone());
            let (tempo, tr) = (engine.settings.tempo * engine.settings.speed, engine.settings.pitch_semitones);
            match self.update(vis.song_pos, vis.paused, tempo, tl.as_deref(), voices, tr) {
                PracticeAction::Pause => {
                    engine.with_player(|p| p.paused = true);
                }
                PracticeAction::Resume => {
                    engine.with_player(|p| p.paused = false);
                }
                PracticeAction::None => {}
            }
        }
        let want = if self.mode != PracticeMode::Off && self.play_myself { voices.iter().fold(0u8, |mask, v| mask | (1 << *v)) } else { 0 };
        let held = if self.piano { self.held.iter().filter(|k| **k >= 0 && **k < 128).fold(0u128, |m, k| m | (1u128 << *k)) } else { 0 };
        engine.with_player(|p| p.keyboard(held));
        let original = engine.settings.mute_mask & !self.muted;
        self.muted = want & !original;
        if engine.settings.mute_mask != original | want {
            engine.update_settings(|s| s.mute_mask = original | want);
        }
    }

    fn expire(&mut self, tl: &Analysis, from: u64, to: u64, voices: &[u8], transpose: i32) {
        if to <= from {
            return;
        }
        for t in Self::targets(tl, from, to, voices, transpose) {
            if !self.done.contains(&t) {
                self.stats.missed += 1;
                self.stats.streak = 0;
            }
        }
        self.since = Some(to);
        self.done.retain(|t| t.start >= to);
    }

    /// Advance the practice to song position `pos`. `paused` is the player's
    /// state; `tempo` the practice tempo (1.0 = normal).
    pub fn update(&mut self, pos: u64, paused: bool, tempo: f64, tl: Option<&Analysis>, voices: &[u8], transpose: i32) -> PracticeAction {
        let now = Instant::now();
        let tempo = tempo.max(0.05);
        let inputs: Vec<(i32, Instant)> = self.inputs.drain(..).collect();
        if self.mode == PracticeMode::Off {
            self.due.clear();
            return if std::mem::take(&mut self.paused_by_us) { PracticeAction::Resume } else { PracticeAction::None };
        }
        let Some(tl) = tl else { return PracticeAction::None };
        // Jumps (seek, new song): start asking from here.
        let frame = self.last_update.map(|t| now.duration_since(t).as_secs_f64()).unwrap_or(0.0);
        let expected = (frame * SR * tempo) as i64 + (0.5 * SR) as i64;
        let jumped = pos < self.last_pos.saturating_sub((0.05 * SR) as u64) || pos as i64 - self.last_pos as i64 > expected;
        let cycle = self.range.filter(|&(a, b)| a <= pos && pos < b);
        let wrapped = cycle.is_some_and(|(a, b)| {
            self.since.is_some() && pos < self.last_pos && b.saturating_sub(self.last_pos) <= expected as u64 && pos - a <= expected as u64
        });
        if wrapped && self.mode == PracticeMode::Rhythm {
            // Close the previous pass, including its last (partially open) timing window.
            self.expire(tl, self.since.unwrap(), cycle.unwrap().1, voices, transpose);
        }
        if self.since.is_none() || jumped || wrapped {
            self.since = Some(cycle.filter(|&(a, _)| wrapped || self.since.is_none() && pos - a <= expected as u64).map_or(pos, |r| r.0));
            self.done.clear();
            self.struck.clear();
            self.due_targets.clear();
            self.due.clear();
        }
        let limit = cycle.map_or(u64::MAX, |r| r.1);
        self.last_pos = pos;
        self.last_update = Some(now);
        let since = self.since.unwrap_or(pos);

        match self.mode {
            PracticeMode::Wait => {
                let lead = (0.06 * SR * tempo) as u64;
                let horizon = (pos + (0.3 * SR * tempo) as u64 + 1).min(limit);
                let mut next = Self::targets(tl, since, horizon, voices, transpose);
                let first = next.first().map_or(u64::MAX, |t| t.start);
                next.retain(|t| t.start <= first.saturating_add((0.025 * SR) as u64));
                let mut pitches = BTreeSet::new();
                next.retain(|t| pitches.insert(if self.ignore_octave { t.key.rem_euclid(12) } else { t.key }));
                for (key, _) in inputs {
                    if let Some(t) = next.iter().find(|t| self.same(t.key, key) && !self.struck.contains(&t.key)) {
                        self.struck.insert(t.key);
                        self.judge(key, true);
                    } else {
                        self.judge(key, false);
                    }
                }
                let mut due = Vec::new();
                if next.is_empty() {
                    self.since = Some(pos.max(since));
                }
                if first <= pos + lead {
                    due = next.iter().filter(|t| !self.struck.contains(&t.key)).copied().collect();
                    if due.is_empty() {
                        self.since = Some(first + (0.025 * SR) as u64 + 1);
                        self.struck.clear();
                    }
                }
                self.due_targets = due.clone();
                self.due = due.iter().map(|t| t.key).collect();
                if !due.is_empty() && !paused {
                    self.paused_by_us = true;
                    return PracticeAction::Pause;
                }
                if due.is_empty() && self.paused_by_us {
                    self.paused_by_us = false;
                    return PracticeAction::Resume;
                }
                PracticeAction::None
            }
            PracticeMode::Rhythm => {
                let win = (self.timing_window * SR * tempo) as u64;
                let cands = Self::targets(tl, since, (pos + win + 1).min(limit), voices, transpose);
                for (key, at) in inputs {
                    // Where the song was when the key went down.
                    let back = if paused { 0.0 } else { now.duration_since(at).as_secs_f64() * SR * tempo };
                    let p = (pos as f64 - back).max(0.0) as i64;
                    let best = cands
                        .iter()
                        .filter(|t| !self.done.contains(t) && self.same(t.key, key) && (t.start as i64 - p).unsigned_abs() <= win)
                        .min_by_key(|t| (t.start as i64 - p).unsigned_abs())
                        .copied();
                    match best {
                        Some(t) => {
                            self.done.insert(t);
                            let err_ms = (p - t.start as i64) as f64 / SR * 1000.0 / tempo;
                            self.stats.timing_sum_ms += err_ms.abs();
                            self.stats.timed += 1;
                            self.judge(key, true);
                        }
                        None => self.judge(key, false),
                    }
                }
                // Notes whose window has gone by unplayed.
                self.expire(tl, since, pos.saturating_sub(win).min(limit), voices, transpose);
                self.due.clear();
                if std::mem::take(&mut self.paused_by_us) {
                    return PracticeAction::Resume;
                }
                PracticeAction::None
            }
            PracticeMode::Off => PracticeAction::None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use spc_tools::{NoteEvent, SampleInfo};
    use std::collections::BTreeMap;

    /// Voice 0 plays C4, then E4+G4 together, then C5, half a second apart.
    fn song() -> Analysis {
        let mk = |voice, start: u64, pitch: u16| NoteEvent {
            voice,
            start,
            end: start + 12000,
            pitch,
            srcn: 0,
            keyed: true,
            volume: 100,
            ..Default::default()
        };
        // Sample tuned to C4 at pitch $1000.
        let mut samples = BTreeMap::new();
        samples.insert(
            0,
            SampleInfo { srcn: 0, base_hz: Some(261.6256), confidence: 1.0, looped: true, length: 100, percussive: false, instrument: None },
        );
        let st = |semi: f64| (4096.0 * 2f64.powf(semi / 12.0)).round() as u16;
        let notes = vec![mk(0, 16000, st(0.0)), mk(0, 32000, st(4.0)), mk(0, 32000, st(7.0)), mk(0, 48000, st(12.0)), mk(1, 20000, st(-12.0))];
        Analysis::from_notes(notes, samples, BTreeMap::new())
    }

    #[test]
    fn wait_mode_stops_until_the_chord_is_played() {
        let a = song();
        let mut p = Practice::new();
        p.set_mode(PracticeMode::Wait);
        let v = [0u8];
        assert_eq!(p.update(0, false, 1.0, Some(&a), &v, 0), PracticeAction::None);
        assert_eq!(p.update(8000, false, 1.0, Some(&a), &v, 0), PracticeAction::None);
        // Reaches the first note: stop and wait for C4 (60).
        assert_eq!(p.update(15000, false, 1.0, Some(&a), &v, 0), PracticeAction::Pause);
        assert_eq!(p.due(), &[60]);
        p.note_on(62); // wrong
        assert_eq!(p.update(15200, true, 1.0, Some(&a), &v, 0), PracticeAction::None);
        assert_eq!(p.stats.wrong, 1);
        p.note_on(60);
        assert_eq!(p.update(15200, true, 1.0, Some(&a), &v, 0), PracticeAction::Resume);
        assert_eq!(p.stats.hits, 1);
        // Chord: both notes needed.
        assert_eq!(p.update(31500, false, 1.0, Some(&a), &v, 0), PracticeAction::Pause);
        assert_eq!(p.due(), &[64, 67]);
        p.note_on(64);
        assert_eq!(p.update(31600, true, 1.0, Some(&a), &v, 0), PracticeAction::None);
        p.note_on(67);
        assert_eq!(p.update(31600, true, 1.0, Some(&a), &v, 0), PracticeAction::Resume);
        assert_eq!(p.stats.hits, 3);
        // Any octave when asked.
        p.ignore_octave = true;
        assert_eq!(p.update(47500, false, 1.0, Some(&a), &v, 0), PracticeAction::Pause);
        p.note_on(48);
        assert_eq!(p.update(47600, true, 1.0, Some(&a), &v, 0), PracticeAction::Resume);
        assert_eq!(p.stats.hits, 4);
        assert_eq!(p.stats.best_streak, 4);
    }

    #[test]
    fn rhythm_mode_scores_timing_and_misses() {
        let a = song();
        let mut p = Practice::new();
        p.set_mode(PracticeMode::Rhythm);
        let v = [0u8];
        p.update(0, true, 1.0, Some(&a), &v, 0);
        p.update(12000, true, 1.0, Some(&a), &v, 0);
        // Played 50 ms late (paused, so the input time is the current position).
        p.note_on(60);
        p.update(16000 + 1600, true, 1.0, Some(&a), &v, 0);
        assert_eq!(p.stats.hits, 1);
        assert!((p.stats.mean_timing_ms().unwrap() - 50.0).abs() < 1.0);
        // The chord goes by unplayed: two misses.
        for pos in [25000, 33000, 40000] {
            p.update(pos, true, 1.0, Some(&a), &v, 0);
        }
        assert_eq!(p.stats.missed, 2);
        // A key far from any note is wrong.
        p.note_on(70);
        p.update(40000, true, 1.0, Some(&a), &v, 0);
        assert_eq!(p.stats.wrong, 1);
        assert_eq!(p.stats.accuracy().map(|x| x.round()), Some(25.0));
    }

    #[test]
    fn timing_windows_and_ab_at_three_tempos() {
        let a = song();
        for tempo in [0.5, 0.75, 1.] {
            for mode in [PracticeMode::Rhythm, PracticeMode::Wait] {
                let mut p = Practice::new();
                p.set_mode(mode);
                p.range = Some((16000, 48000));
                for pass in 1..=3 {
                    let pos = 16000 + (1600. * tempo) as u64;
                    p.note_on(60);
                    p.update(pos, true, tempo, Some(&a), &[0], 0);
                    assert_eq!(p.stats.hits, pass * 3 - 2);
                    p.note_on(64);
                    p.note_on(67);
                    p.update(32000, true, tempo, Some(&a), &[0], 0);
                    p.update(47999, true, tempo, Some(&a), &[0], 0);
                    assert!(p.due().is_empty());
                    assert_eq!(p.stats.hits, pass * 3);
                    assert_eq!(p.stats.missed + p.stats.wrong, 0);
                    if mode == PracticeMode::Rhythm {
                        assert!((p.stats.mean_timing_ms().unwrap() - 50. / 3.).abs() < 0.01);
                    }
                }
            }
        }
    }

    #[test]
    fn misses_are_counted_once_even_after_ten_seconds() {
        let a = song();
        let mut p = Practice::new();
        p.set_mode(PracticeMode::Rhythm);
        for step in 0..=160 {
            if step == 4 {
                p.note_on(60);
            }
            p.update(4000 * step, true, 1., Some(&a), &[0], 0);
        }
        assert_eq!((p.stats.hits, p.stats.missed), (1, 3));
        p.restart();
        p.range = Some((16000, 33000));
        for pos in [16000, 29000, 32990, 16005] {
            p.update(pos, true, 1., Some(&a), &[0], 0);
        }
        assert_eq!(p.stats.missed, 3);
    }

    #[test]
    fn transposition_and_jumps() {
        let a = song();
        let mut p = Practice::new();
        p.set_mode(PracticeMode::Wait);
        let v = [0u8];
        p.update(0, false, 1.0, Some(&a), &v, 2);
        assert_eq!(p.update(15500, false, 1.0, Some(&a), &v, 2), PracticeAction::Pause);
        assert_eq!(p.due(), &[62]);
        // Skipping counts as missed and lets the song go on.
        p.skip();
        assert_eq!(p.stats.missed, 1);
        assert_eq!(p.update(15600, true, 1.0, Some(&a), &v, 2), PracticeAction::Resume);
        // Jumping ahead does not ask for the skipped notes.
        assert_eq!(p.update(30000, false, 1.0, Some(&a), &v, 2), PracticeAction::None);
        assert_eq!(p.update(31500, false, 1.0, Some(&a), &v, 2), PracticeAction::Pause);
        assert_eq!(p.update(60000, true, 1.0, Some(&a), &v, 2), PracticeAction::Resume);
        assert!(p.due().is_empty());
    }
}
