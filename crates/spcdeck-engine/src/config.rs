//! User preferences stored in `~/.config/spcdeck/config.toml`.

use crate::player::{LoopMode, PlaybackSettings};
use serde::{Deserialize, Serialize};
use spc_core::Interpolation;
use spc_tools::Notation;
use std::path::PathBuf;

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(default)]
pub struct Config {
    pub device: String,
    pub buffer: u32,
    pub theme: usize,
    pub levels: [f32; 8],
    pub pans: [f32; 8],
    pub show_list: bool,
    pub show_dsp: bool,
    pub accent: Option<[u8; 3]>,
    /// "latin" (Do Re Mi) or "english" (C D E).
    pub notation: String,
    pub interpolation: String,
    /// 0 = infinite.
    pub loops: u32,
    pub volume: f64,
    pub fade_seconds: Option<f64>,
    pub last_dir: Option<PathBuf>,
    pub export_dir: Option<PathBuf>,
    pub show_note_names: bool,
    /// "off", "all" or "one".
    pub repeat: String,
    pub shuffle: bool,
    /// Analog low-pass like the console (on by default).
    pub lowpass: bool,
    /// Interface language: "es", "en" or "auto" (the system's).
    pub language: String,
}

impl Default for Config {
    fn default() -> Self {
        Config {
            device: String::new(),
            buffer: 1024,
            theme: 0,
            levels: [1.; 8],
            pans: [0.; 8],
            show_list: true,
            show_dsp: true,
            accent: None,
            notation: "latin".into(),
            interpolation: "gaussian".into(),
            loops: 2,
            volume: 1.0,
            fade_seconds: None,
            last_dir: None,
            export_dir: None,
            show_note_names: true,
            repeat: "all".into(),
            shuffle: false,
            lowpass: true,
            language: "es".into(),
        }
    }
}

pub fn interpolation_from_str(s: &str) -> Option<Interpolation> {
    match s.to_ascii_lowercase().as_str() {
        "linear" | "lineal" | "lin" => Some(Interpolation::Linear),
        "cubic" | "cubica" | "cúbica" => Some(Interpolation::Cubic),
        "gaussian" | "gauss" | "gaussiana" => Some(Interpolation::Gaussian),
        "sinc" => Some(Interpolation::Sinc),
        _ => None,
    }
}

pub fn interpolation_key(i: Interpolation) -> &'static str {
    match i {
        Interpolation::Linear => "linear",
        Interpolation::Cubic => "cubic",
        Interpolation::Gaussian => "gaussian",
        Interpolation::Sinc => "sinc",
    }
}

impl Config {
    pub fn path() -> Option<PathBuf> {
        dirs::config_dir().map(|d| d.join("spcdeck").join("config.toml"))
    }

    pub fn load() -> Config {
        Self::path().and_then(|p| std::fs::read_to_string(p).ok()).and_then(|s| toml::from_str(&s).ok()).unwrap_or_default()
    }

    pub fn save(&self) {
        if let Some(p) = Self::path() {
            if let Some(dir) = p.parent() {
                let _ = std::fs::create_dir_all(dir);
            }
            if let Ok(s) = toml::to_string_pretty(self) {
                let _ = std::fs::write(p, s);
            }
        }
    }

    pub fn notation(&self) -> Notation {
        if self.notation.eq_ignore_ascii_case("english") {
            Notation::English
        } else {
            Notation::Latin
        }
    }

    pub fn apply(&self, s: &mut PlaybackSettings) {
        if let Some(i) = interpolation_from_str(&self.interpolation) {
            s.levels = self.levels;
            s.pan = self.pans;
            s.interpolation = i;
        }
        s.loop_mode = if self.loops == 0 { LoopMode::Infinite } else { LoopMode::Count(self.loops) };
        s.volume = self.volume.clamp(0.0, 1.0);
        s.fade_seconds = self.fade_seconds;
        s.lowpass = self.lowpass;
    }

    pub fn capture(&mut self, s: &PlaybackSettings, notation: Notation) {
        self.interpolation = interpolation_key(s.interpolation).into();
        self.loops = match s.loop_mode {
            LoopMode::Infinite => 0,
            LoopMode::Count(n) => n,
            LoopMode::Tags => self.loops,
        };
        self.volume = s.volume;
        self.lowpass = s.lowpass;
        self.levels = s.levels;
        self.pans = s.pan;
        self.notation = match notation {
            Notation::Latin => "latin".into(),
            Notation::English => "english".into(),
        };
    }
}
