//! Analysis and file writers built on `spc-core`.

pub mod analysis;
pub mod arrange;
pub mod edit;
pub mod instrument;
pub mod it;
pub mod midi;
mod music_glyphs;
pub mod notes;
pub mod soundfont;
pub mod wav;

pub use analysis::{analyze, analyze_with_progress, Analysis, AnalysisOptions, LoopInfo, NoteEvent, NoteTracker, SampleInfo};
pub use notes::Notation;
pub mod import;
pub mod score;
