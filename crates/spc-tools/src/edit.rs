//! Edits applied to an SPC snapshot itself (the game's own music driver keeps
//! playing): replacing an instrument with a WAV.

use spcdeck_i18n::{tr, trf};
use crate::analysis::{analyze, estimate_pitch, AnalysisOptions};
use crate::arrange::{Globals, RamMap};
use crate::wav::WavData;
use spc_core::brr::encode;
use spc_core::{Apu, SpcFile, SAMPLE_RATE};

/// RAM the song itself uses: everything the program touches while it plays,
/// plus samples, directory and echo buffer.
pub fn used_ram(spc: &SpcFile, seconds: f64) -> RamMap {
    let mut apu = Apu::from_spc(spc);
    apu.dsp.fast = true;
    apu.touched = Some(vec![false; 0x10000].into_boxed_slice());
    // The program itself (its code is read as it runs).
    for _ in 0..(seconds * SAMPLE_RATE as f64) as u64 {
        apu.run_sample();
    }
    let a = analyze(spc, &AnalysisOptions { max_seconds: seconds, stop_when_loop_found: false });
    let srcns: Vec<u8> = a.samples.keys().copied().collect();
    let g = Globals::from_regs(&apu.dsp.regs);
    let mut map = RamMap::new(&spc.ram, &g, &srcns);
    let initial = Globals::from_regs(&spc.dsp);
    map.reserve(initial.esa as usize * 0x100, if initial.edl == 0 { 4 } else { initial.edl as usize * 2048 });
    if let Some(t) = &apu.touched {
        for (i, &u) in t.iter().enumerate() {
            if u {
                map.reserve(i, 1);
            }
        }
    }
    map
}

/// Linear-interpolation resampling of `x` by `ratio` (output length = len / ratio).
fn resample(x: &[f32], ratio: f64) -> Vec<f32> {
    let n = (x.len() as f64 / ratio).floor() as usize;
    (0..n)
        .map(|i| {
            let p = i as f64 * ratio;
            let k = p.floor() as usize;
            let f = (p - k as f64) as f32;
            let a = x[k.min(x.len() - 1)];
            let b = x[(k + 1).min(x.len() - 1)];
            a + (b - a) * f
        })
        .collect()
}

pub struct Replaced {
    pub spc: SpcFile,
    /// Note detected in the WAV, as Hz (None = unpitched, kept at 32 kHz).
    pub wav_hz: Option<f64>,
    pub bytes: usize,
    pub trimmed: bool,
}

/// Replace instrument `srcn` with a WAV, tuned so that the song plays it at the
/// same notes as the original instrument. `base_hz` = the original's tuning.
pub fn replace_sample(spc: &SpcFile, srcn: u8, wav: &WavData, base_hz: Option<f64>) -> Result<Replaced, String> {
    if wav.rate == 0 || wav.samples.is_empty() {
        return Err(tr("El WAV está vacío o no tiene frecuencia válida").into());
    }
    let dir = spc.dsp[0x5D] as usize * 0x100;
    let entry = (dir + srcn as usize * 4) & 0xFFFF;

    // Normalize to 90 % so the instrument level matches typical samples.
    let peak = wav.samples.iter().fold(0f32, |m, v| m.max(v.abs())).max(1.0);
    let norm: Vec<f32> = wav.samples.iter().map(|v| v * (29000.0 / peak)).collect();
    let probe_from = norm.len() / 8;
    let probe: Vec<f32> = norm[probe_from..].iter().take(4096).copied().collect();
    let (wav_hz, _) = estimate_pitch(&probe, wav.rate as f64);
    // Rate the WAV must be resampled to so its note matches the instrument.
    let target_rate = match (wav_hz, base_hz) {
        (Some(w), Some(b)) => w * SAMPLE_RATE as f64 / b,
        _ => SAMPLE_RATE as f64,
    };
    let ratio = wav.rate as f64 / target_rate;
    let mut pcm: Vec<f32> = resample(&norm, ratio);
    let mut loop_start = wav.loop_start.map(|l| ((l as f64) / ratio) as usize).filter(|&l| l < pcm.len());

    // Never fall back to overwriting a sample that may also be referenced by a neighbour.
    let mut map = used_ram(spc, 60.0);
    map.reserve(dir, (srcn as usize + 1) * 4);
    map.reserve_nonzero(&spc.ram);
    let (free_at, free_len) = map.largest_free();
    let max_samples = free_len / 9 * 16;
    let mut trimmed = false;
    let pad = loop_start.map_or(0, |l| (16 - l % 16) % 16);
    if pcm.is_empty() || max_samples == 0 {
        return Err(tr("No hay suficientes muestras o espacio libre para este WAV").into());
    }
    if pcm.len() + pad > max_samples {
        if loop_start.is_some() {
            return Err(trf!("El WAV con bucle es demasiado largo para la memoria libre ({free_len} bytes)", free_len));
        }
        pcm.truncate(max_samples);
        // Short fade so the cut doesn't click.
        let n = pcm.len();
        for (i, v) in pcm.iter_mut().enumerate().skip(n.saturating_sub(256)) {
            *v *= (n - i) as f32 / 256.0;
        }
        trimmed = true;
        loop_start = None;
    }
    let pcm16: Vec<i16> = pcm.iter().map(|v| v.round().clamp(-32768.0, 32767.0) as i16).collect();
    let (brr, loop_off) = encode(&pcm16, loop_start);
    if brr.len() > free_len {
        return Err(tr("No hay memoria libre suficiente para este WAV").into());
    }
    let mut out = spc.clone();
    out.ram[free_at..free_at + brr.len()].copy_from_slice(&brr);
    let start = free_at as u16;
    let lp = start + loop_off as u16;
    out.ram[entry..entry + 2].copy_from_slice(&start.to_le_bytes());
    out.ram[(entry + 2) & 0xFFFF..((entry + 2) & 0xFFFF) + 2].copy_from_slice(&lp.to_le_bytes());
    Ok(Replaced { spc: out, wav_hz, bytes: brr.len(), trimmed })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::analysis::analyze;
    use spc_core::demo::*;

    /// A 440 Hz sine recorded at 44.1 kHz replaces the demo's square lead; the
    /// melody must keep its notes.
    #[test]
    fn replaced_instrument_keeps_the_melody_in_tune() {
        let spc = demo_spc();
        let rate = 44100;
        let samples: Vec<f32> =
            (0..rate / 2).map(|i| (20000.0 * (2.0 * std::f64::consts::PI * 440.0 * i as f64 / rate as f64).sin()) as f32).collect();
        let loop_start = Some(rate as usize / 4);
        let wav = WavData { rate: rate as u32, samples, loop_start };
        let r = replace_sample(&spc, 0, &wav, Some(DEMO_BASE_HZ)).unwrap();
        assert!((r.wav_hz.unwrap() - 440.0).abs() < 2.0, "{:?}", r.wav_hz);
        let a = analyze(&r.spc, &AnalysisOptions::default());
        let s0 = &a.samples[&0];
        assert!((s0.base_hz.unwrap() - DEMO_BASE_HZ).abs() < 15.0, "{:?}", s0.base_hz);
        let mel: Vec<i32> = a.notes.iter().filter(|n| n.voice == 0).take(8).map(|n| a.note_number(n)).collect();
        assert_eq!(mel, DEMO_MELODY[0].iter().map(|&n| n as i32).collect::<Vec<_>>());
    }
}
