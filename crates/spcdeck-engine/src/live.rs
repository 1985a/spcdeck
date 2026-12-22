//! Live note timeline: a copy of the sound chip runs a little ahead of playback
//! (and remembers a little behind it), so the piano roll and the learning view
//! always have notes to show — at any position, in infinite loop, after A–B
//! jumps, and before the full analysis finishes.

use spc_core::{Apu, SAMPLE_RATE};
use spc_tools::{Analysis, NoteEvent, NoteTracker};
use std::collections::BTreeMap;
use std::sync::Arc;
use std::time::{Duration, Instant};

const SR: u64 = SAMPLE_RATE as u64;
/// How far ahead of playback the timeline is kept.
pub const AHEAD: u64 = SR * 32;
/// How much is kept behind playback.
pub const BEHIND: u64 = SR * 32;

pub struct LiveNotes {
    apu: Option<Apu>,
    tracker: NoteTracker,
    /// Earliest song position the timeline is valid from.
    origin: u64,
    /// Song position the look-ahead copy has reached.
    horizon: u64,
    /// Finished notes, sorted by start, pruned behind playback.
    notes: Vec<NoteEvent>,
    cached: Option<Arc<Analysis>>,
    dirty: bool,
}

impl Default for LiveNotes {
    fn default() -> Self {
        Self::new()
    }
}

impl LiveNotes {
    pub fn new() -> Self {
        LiveNotes { apu: None, tracker: NoteTracker::default(), origin: 0, horizon: 0, notes: Vec::new(), cached: None, dirty: true }
    }

    /// Forget everything (new song).
    pub fn clear(&mut self) {
        *self = LiveNotes::new();
    }

    /// True if the copy has to be restarted from playback at `pos`.
    pub fn needs_reset(&self, pos: u64) -> bool {
        self.apu.is_none() || pos < self.origin || pos > self.horizon
    }

    /// Restart from a copy of the playing chip at song position `pos`.
    pub fn reset(&mut self, playing: &Apu, pos: u64) {
        let mut apu = playing.clone();
        apu.tempo = 1.0;
        apu.breakpoint = None;
        apu.dsp.record_events = true;
        apu.dsp.events.clear();
        apu.dsp.fast = true;
        apu.dsp.mute_mask = 0;
        apu.dsp.pitch_scale = 65536;
        // Voices already sounding become notes that start here.
        self.tracker.reset();
        self.notes.clear();
        self.origin = pos;
        self.horizon = pos;
        self.apu = Some(apu);
        self.dirty = true;
    }

    /// Advance the look-ahead copy toward `pos + AHEAD`, spending at most `budget`.
    pub fn advance(&mut self, pos: u64, budget: Duration) {
        let Some(apu) = self.apu.as_mut() else { return };
        let target = pos + AHEAD;
        let start = Instant::now();
        let mut steps = 0u32;
        while self.horizon < target {
            apu.run_sample();
            self.tracker.step(apu, self.horizon);
            self.horizon += 1;
            steps += 1;
            if steps.is_multiple_of(4096) && start.elapsed() > budget {
                break;
            }
        }
        if !self.tracker.notes.is_empty() {
            let mut fresh = std::mem::take(&mut self.tracker.notes);
            fresh.sort_by_key(|n| (n.start, n.voice));
            // New notes start at or after everything kept so far, almost always;
            // merge to stay sorted either way.
            if self.notes.last().map(|l| l.start <= fresh[0].start).unwrap_or(true) {
                self.notes.extend(fresh);
            } else {
                self.notes.extend(fresh);
                self.notes.sort_by_key(|n| (n.start, n.voice));
            }
            self.dirty = true;
        }
        if steps > 0 {
            self.dirty = true;
        }
        // Drop what is too far behind playback.
        let keep_from = pos.saturating_sub(BEHIND);
        if keep_from > self.origin {
            let cut = self.notes.partition_point(|n| n.end < keep_from && n.start < keep_from);
            if cut > 256 {
                self.notes.drain(..cut);
            }
            self.origin = keep_from;
        }
    }

    /// Rebuild the timeline next time (e.g. sample tuning changed).
    pub fn touch(&mut self) {
        self.dirty = true;
    }

    pub fn horizon(&self) -> u64 {
        self.horizon
    }

    /// The timeline as an `Analysis` (no loop: positions are absolute song time).
    /// Sample tuning comes from the full analysis when there is one.
    pub fn timeline(&mut self, full: Option<&Analysis>) -> Arc<Analysis> {
        if !self.dirty {
            if let Some(c) = &self.cached {
                return c.clone();
            }
        }
        let mut notes = self.notes.clone();
        notes.extend(self.tracker.open_notes(self.horizon));
        let mut samples = self.tracker.samples.clone();
        let mut offsets = BTreeMap::new();
        if let Some(a) = full {
            for (k, v) in &a.samples {
                samples.insert(*k, v.clone());
            }
            offsets = a.tuning_offsets.clone();
        }
        let mut a = Analysis::from_notes(notes, samples, offsets);
        if let Some(f) = full {
            a.bpm = f.bpm;
        }
        let a = Arc::new(a);
        self.cached = Some(a.clone());
        self.dirty = false;
        a
    }
}
