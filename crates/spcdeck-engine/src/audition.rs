//! Hear one instrument on its own: a note played through the S-DSP with the
//! song's sample, envelope and pitch, without running the song's program.
//! Used by the note editor when a note or an instrument is clicked.

use spc_core::dsp::{self, Dsp};
use spc_core::SpcFile;
use spc_tools::NoteEvent;

const SR: usize = 32000;

/// Stereo 32 kHz PCM of `note` at DSP pitch `pitch`: held for its length
/// (between a quarter of a second and two seconds), then released.
pub fn render_note(spc: &SpcFile, note: &NoteEvent, pitch: u16) -> Vec<i16> {
    let mut ram = spc.ram.clone();
    let mut regs = spc.dsp;
    // Only voice 0 sounds: no echo, no other voices, no reset or mute.
    for v in 0..8 {
        regs[v * 16 + dsp::V_ENVX] = 0;
        regs[v * 16 + dsp::V_OUTX] = 0;
    }
    regs[dsp::R_KON] = 0;
    regs[dsp::R_KOFF] = 0;
    regs[dsp::R_FLG] = 0x20 | (regs[dsp::R_FLG] & 0x1F);
    regs[dsp::R_EON] = 0;
    regs[dsp::R_PMON] = 0;
    regs[dsp::R_NON] = note.noise as u8;
    regs[dsp::R_EVOLL] = 0;
    regs[dsp::R_EVOLR] = 0;
    regs[dsp::R_MVOLL] = 0x7F;
    regs[dsp::R_MVOLR] = 0x7F;
    // The voice as it was keyed on, centred if the song had it silent or one-sided.
    let (mut l, mut r) = (note.vol_l, note.vol_r);
    if l == 0 && r == 0 {
        (l, r) = (0x50, 0x50);
    }
    let level = (l as i32).abs().max((r as i32).abs()) as i8;
    regs[dsp::V_VOLL] = level as u8;
    regs[dsp::V_VOLR] = level as u8;
    regs[dsp::V_PITCHL] = pitch as u8;
    regs[dsp::V_PITCHH] = (pitch >> 8) as u8 & 0x3F;
    regs[dsp::V_SRCN] = note.srcn;
    regs[dsp::V_ADSR1] = note.adsr1;
    regs[dsp::V_ADSR2] = note.adsr2;
    regs[dsp::V_GAIN] = note.gain;
    // Notes that relied on GAIN 0 would start silent: give them full level.
    if note.adsr1 & 0x80 == 0 && note.gain == 0 {
        regs[dsp::V_GAIN] = 0x7F;
    }
    let mut d = Dsp::new();
    d.load(&regs);
    d.write(dsp::R_KON as u8, 0x01);

    let held = ((note.end.saturating_sub(note.start)) as usize).clamp(SR / 4, 2 * SR);
    let release = SR * 2 / 5;
    let mut out = Vec::with_capacity((held + release) * 2);
    for i in 0..held + release {
        if i == held {
            d.write(dsp::R_KOFF as u8, 0x01);
        }
        let (a, b) = d.run_sample(&mut ram);
        out.push(a);
        out.push(b);
    }
    // Fade the very end so a long release does not click when cut.
    let fade = 640.min(out.len() / 2);
    let n = out.len() / 2;
    for i in 0..fade {
        let g = i as f32 / fade as f32;
        for c in 0..2 {
            let s = &mut out[(n - 1 - i) * 2 + c];
            *s = (*s as f32 * g) as i16;
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_demo_note_sounds_and_stops() {
        let spc = spc_core::demo::demo_spc();
        let a = spc_tools::analyze(&spc, &spc_tools::AnalysisOptions::default());
        let note = a.notes.iter().find(|n| n.keyed && !n.noise).expect("a melodic note").clone();
        let pcm = render_note(&spc, &note, note.pitch);
        let peak = pcm.iter().map(|s| s.unsigned_abs()).max().unwrap();
        assert!(peak > 500, "peak {peak}");
        assert_eq!(*pcm.last().unwrap(), 0);
        // An octave up is a different sound.
        let up = render_note(&spc, &note, (note.pitch * 2).min(0x3FFF));
        assert_ne!(pcm, up);
    }
}
