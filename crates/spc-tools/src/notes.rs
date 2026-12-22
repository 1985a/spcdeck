//! Note names and pitch conversions.

/// How note names are written.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default, Hash)]
pub enum Notation {
    /// Do, Re, Mi… (solfeo, usual in Spanish-speaking countries)
    #[default]
    Latin,
    /// C, D, E…
    English,
}

impl Notation {
    pub fn toggle(self) -> Self {
        match self {
            Notation::Latin => Notation::English,
            Notation::English => Notation::Latin,
        }
    }
}

const LATIN: [&str; 12] = ["Do", "Do♯", "Re", "Re♯", "Mi", "Fa", "Fa♯", "Sol", "Sol♯", "La", "La♯", "Si"];
const ENGLISH: [&str; 12] = ["C", "C♯", "D", "D♯", "E", "F", "F♯", "G", "G♯", "A", "A♯", "B"];
const ENGLISH_ASCII: [&str; 12] = ["C", "C#", "D", "D#", "E", "F", "F#", "G", "G#", "A", "A#", "B"];
const LATIN_ASCII: [&str; 12] = ["Do", "Do#", "Re", "Re#", "Mi", "Fa", "Fa#", "Sol", "Sol#", "La", "La#", "Si"];

/// MIDI note 60 = C4 (middle C).
pub fn octave(note: i32) -> i32 {
    note.div_euclid(12) - 1
}

pub fn is_black_key(note: i32) -> bool {
    matches!(note.rem_euclid(12), 1 | 3 | 6 | 8 | 10)
}

/// Pitch-class name without octave.
pub fn pitch_class_name(note: i32, notation: Notation, ascii: bool) -> &'static str {
    let pc = note.rem_euclid(12) as usize;
    match (notation, ascii) {
        (Notation::Latin, false) => LATIN[pc],
        (Notation::Latin, true) => LATIN_ASCII[pc],
        (Notation::English, false) => ENGLISH[pc],
        (Notation::English, true) => ENGLISH_ASCII[pc],
    }
}

/// Full name with octave, e.g. "Do4" / "C4".
pub fn note_name(note: i32, notation: Notation) -> String {
    format!("{}{}", pitch_class_name(note, notation, false), octave(note))
}

pub fn note_name_ascii(note: i32, notation: Notation) -> String {
    format!("{}{}", pitch_class_name(note, notation, true), octave(note))
}

pub fn hz_to_midi(hz: f64) -> f64 {
    69.0 + 12.0 * (hz / 440.0).log2()
}

pub fn midi_to_hz(note: f64) -> f64 {
    440.0 * 2f64.powf((note - 69.0) / 12.0)
}

/// Fractional MIDI note produced by a voice playing a sample whose base frequency
/// (at pitch $1000) is `base_hz`.
pub fn pitch_to_midi(pitch: u16, base_hz: f64) -> f64 {
    if pitch == 0 {
        return f64::NAN;
    }
    hz_to_midi(base_hz * pitch as f64 / 4096.0)
}

/// Position of a note on the treble/bass grand staff: diatonic steps above C4
/// and whether it needs a sharp sign.
pub fn staff_position(note: i32) -> (i32, bool) {
    // Diatonic index within the octave for each pitch class (sharps share the lower step).
    const STEP: [i32; 12] = [0, 0, 1, 1, 2, 3, 3, 4, 4, 5, 5, 6];
    let oct = note.div_euclid(12) - 5; // octave relative to C4
    let pc = note.rem_euclid(12) as usize;
    (oct * 7 + STEP[pc], is_black_key(note))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn names() {
        assert_eq!(note_name(60, Notation::Latin), "Do4");
        assert_eq!(note_name(69, Notation::English), "A4");
        assert_eq!(note_name(61, Notation::English), "C♯4");
        assert_eq!(note_name_ascii(70, Notation::Latin), "La#4");
        assert!((pitch_to_midi(0x1000, 440.0) - 69.0).abs() < 1e-9);
        assert_eq!(staff_position(60), (0, false));
        assert_eq!(staff_position(64), (2, false));
        assert_eq!(staff_position(72), (7, false));
        assert_eq!(staff_position(59), (-1, false));
    }
}
