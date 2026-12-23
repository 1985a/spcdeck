//! Playback engine shared by the SPC Deck terminal and graphical interfaces.

pub mod audition;
#[cfg(feature = "audio")]
pub mod audio;
pub mod cache;
pub mod config;
pub mod effects;
pub mod engine;
pub mod export;
pub mod live;
#[cfg(feature = "mpris")]
pub mod media;
#[cfg(feature = "midi")]
pub mod midi_in;
pub mod player;
pub mod practice;
pub mod repair;
pub mod resample;
pub mod daw;
pub mod playlist;
pub mod session;
pub mod tagloader;

pub use config::Config;
pub use engine::Engine;
pub use player::{LoopMode, PlaybackPlan, PlaybackSettings, Player, Song, VisState};
pub use playlist::{Playlist, Repeat};
pub use spc_core;
pub use spc_tools;

/// Fractional MIDI note a voice is sounding right now, using the analyzed sample
/// tuning when available, plus the user's transposition.
pub fn voice_note(info: &spc_core::VoiceInfo, analysis: Option<&spc_tools::Analysis>, transpose: i32) -> Option<f64> {
    if !info.active || info.pitch == 0 {
        return None;
    }
    let m = match analysis {
        Some(a) => a.midi_note(info.srcn, info.pitch),
        None => spc_tools::notes::pitch_to_midi(info.pitch, spc_tools::analysis::FALLBACK_BASE_HZ),
    };
    m.is_finite().then_some(m + transpose as f64)
}

/// True when the voice plays percussion (noise or an unpitched sample).
pub fn voice_is_percussive(info: &spc_core::VoiceInfo, analysis: Option<&spc_tools::Analysis>) -> bool {
    info.noise || analysis.and_then(|a| a.samples.get(&info.srcn)).map(|s| s.percussive).unwrap_or(false)
}

/// Short instrument name for a sample ("Flauta", "Caja?" when unsure), if guessed.
pub fn instrument_label(analysis: Option<&spc_tools::Analysis>, srcn: u8) -> Option<String> {
    analysis.and_then(|a| a.instrument_of(srcn)).map(|g| g.short_label())
}

/// Format song samples as m:ss.
pub fn format_time(samples: u64) -> String {
    let s = samples / 32000;
    format!("{}:{:02}", s / 60, s % 60)
}
