//! Minimal 16-bit PCM WAV writer.

use spcdeck_i18n::{tr, trf};
use std::io::{self, Write};

pub fn write_wav<W: Write>(mut w: W, sample_rate: u32, channels: u16, samples: &[i16]) -> io::Result<()> {
    let data_len = (samples.len() * 2) as u32;
    w.write_all(b"RIFF")?;
    w.write_all(&(36 + data_len).to_le_bytes())?;
    w.write_all(b"WAVEfmt ")?;
    w.write_all(&16u32.to_le_bytes())?;
    w.write_all(&1u16.to_le_bytes())?;
    w.write_all(&channels.to_le_bytes())?;
    w.write_all(&sample_rate.to_le_bytes())?;
    w.write_all(&(sample_rate * channels as u32 * 2).to_le_bytes())?;
    w.write_all(&(channels * 2).to_le_bytes())?;
    w.write_all(&16u16.to_le_bytes())?;
    w.write_all(b"data")?;
    w.write_all(&data_len.to_le_bytes())?;
    let mut bytes = Vec::with_capacity(samples.len() * 2);
    for s in samples {
        bytes.extend_from_slice(&s.to_le_bytes());
    }
    w.write_all(&bytes)
}

/// Mono WAV with an optional `smpl` loop chunk (read by samplers and trackers).
pub fn save_wav_looped(path: &std::path::Path, sample_rate: u32, samples: &[i16], loop_start: Option<usize>, root_note: Option<u8>) -> io::Result<()> {
    let mut f = io::BufWriter::new(std::fs::File::create(path)?);
    let data_len = (samples.len() * 2) as u32;
    let smpl_len: u32 = if loop_start.is_some() { 36 + 24 } else { 36 };
    f.write_all(b"RIFF")?;
    f.write_all(&(4 + 24 + 8 + data_len + 8 + smpl_len).to_le_bytes())?;
    f.write_all(b"WAVEfmt ")?;
    f.write_all(&16u32.to_le_bytes())?;
    f.write_all(&1u16.to_le_bytes())?;
    f.write_all(&1u16.to_le_bytes())?;
    f.write_all(&sample_rate.to_le_bytes())?;
    f.write_all(&(sample_rate * 2).to_le_bytes())?;
    f.write_all(&2u16.to_le_bytes())?;
    f.write_all(&16u16.to_le_bytes())?;
    f.write_all(b"data")?;
    f.write_all(&data_len.to_le_bytes())?;
    for s in samples {
        f.write_all(&s.to_le_bytes())?;
    }
    f.write_all(b"smpl")?;
    f.write_all(&smpl_len.to_le_bytes())?;
    let period_ns = 1_000_000_000u32 / sample_rate;
    let fields = [0u32, 0, period_ns, root_note.unwrap_or(60) as u32, 0, 0, 0, loop_start.is_some() as u32, 0];
    for v in fields {
        f.write_all(&v.to_le_bytes())?;
    }
    if let Some(ls) = loop_start {
        for v in [0u32, 0, ls as u32, samples.len().saturating_sub(1) as u32, 0, 0] {
            f.write_all(&v.to_le_bytes())?;
        }
    }
    f.flush()
}

pub fn save_wav(path: &std::path::Path, sample_rate: u32, channels: u16, samples: &[i16]) -> io::Result<()> {
    let f = std::fs::File::create(path)?;
    write_wav(io::BufWriter::new(f), sample_rate, channels, samples)
}

/// Sample format of a studio WAV.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum StudioFormat {
    /// 32-bit IEEE float: never clips, read by every current DAW.
    #[default]
    Float32,
    /// 24-bit integer PCM.
    Pcm24,
}

impl StudioFormat {
    pub fn bits(self) -> u16 {
        match self {
            StudioFormat::Float32 => 32,
            StudioFormat::Pcm24 => 24,
        }
    }
}

/// WAV for a studio: float or 24-bit samples (1.0 = full scale) and named
/// markers (`cue ` + `LIST/adtl` labels, at frame positions) that DAWs and
/// editors show on the clip.
pub fn save_wav_studio(
    path: &std::path::Path,
    sample_rate: u32,
    channels: u16,
    samples: &[f32],
    format: StudioFormat,
    markers: &[(u64, String)],
) -> io::Result<()> {
    let bytes_per = (format.bits() / 8) as u32;
    let data_len = samples.len() as u32 * bytes_per;
    let float = format == StudioFormat::Float32;
    let fmt_len: u32 = if float { 18 } else { 16 };
    let fact_len: u32 = if float { 12 } else { 0 };
    let cue_len: u32 = if markers.is_empty() { 0 } else { 8 + 4 + 24 * markers.len() as u32 };
    let labels: Vec<Vec<u8>> = markers
        .iter()
        .enumerate()
        .map(|(i, (_, name))| {
            let mut b = ((i + 1) as u32).to_le_bytes().to_vec();
            b.extend_from_slice(name.as_bytes());
            b.push(0);
            b
        })
        .collect();
    let list_body: u32 = labels.iter().map(|l| 8 + l.len() as u32 + (l.len() as u32 & 1)).sum();
    let list_len: u32 = if markers.is_empty() { 0 } else { 8 + 4 + list_body };
    let mut f = io::BufWriter::new(std::fs::File::create(path)?);
    f.write_all(b"RIFF")?;
    f.write_all(&(4 + 8 + fmt_len + fact_len + 8 + data_len + (data_len & 1) + cue_len + list_len).to_le_bytes())?;
    f.write_all(b"WAVEfmt ")?;
    f.write_all(&fmt_len.to_le_bytes())?;
    f.write_all(&(if float { 3u16 } else { 1 }).to_le_bytes())?;
    f.write_all(&channels.to_le_bytes())?;
    f.write_all(&sample_rate.to_le_bytes())?;
    f.write_all(&(sample_rate * channels as u32 * bytes_per).to_le_bytes())?;
    f.write_all(&(channels * bytes_per as u16).to_le_bytes())?;
    f.write_all(&format.bits().to_le_bytes())?;
    if float {
        f.write_all(&0u16.to_le_bytes())?;
        f.write_all(b"fact")?;
        f.write_all(&4u32.to_le_bytes())?;
        f.write_all(&((samples.len() / channels.max(1) as usize) as u32).to_le_bytes())?;
    }
    f.write_all(b"data")?;
    f.write_all(&data_len.to_le_bytes())?;
    let mut buf = Vec::with_capacity(samples.len().min(1 << 20) * bytes_per as usize);
    for chunk in samples.chunks(1 << 16) {
        buf.clear();
        for &x in chunk {
            match format {
                StudioFormat::Float32 => buf.extend_from_slice(&x.to_le_bytes()),
                StudioFormat::Pcm24 => {
                    let v = (x as f64 * 8_388_608.0).round().clamp(-8_388_608.0, 8_388_607.0) as i32;
                    buf.extend_from_slice(&v.to_le_bytes()[..3]);
                }
            }
        }
        f.write_all(&buf)?;
    }
    if data_len & 1 == 1 {
        f.write_all(&[0])?;
    }
    if !markers.is_empty() {
        f.write_all(b"cue ")?;
        f.write_all(&(cue_len - 8).to_le_bytes())?;
        f.write_all(&(markers.len() as u32).to_le_bytes())?;
        for (i, (pos, _)) in markers.iter().enumerate() {
            let pos = (*pos).min(u32::MAX as u64) as u32;
            for v in [(i + 1) as u32, pos] {
                f.write_all(&v.to_le_bytes())?;
            }
            f.write_all(b"data")?;
            for v in [0u32, 0, pos] {
                f.write_all(&v.to_le_bytes())?;
            }
        }
        f.write_all(b"LIST")?;
        f.write_all(&(list_len - 8).to_le_bytes())?;
        f.write_all(b"adtl")?;
        for l in &labels {
            f.write_all(b"labl")?;
            f.write_all(&(l.len() as u32).to_le_bytes())?;
            f.write_all(l)?;
            if l.len() & 1 == 1 {
                f.write_all(&[0])?;
            }
        }
    }
    f.flush()
}

/// A WAV file mixed down to mono.
pub struct WavData {
    pub rate: u32,
    /// Samples in 16-bit scale.
    pub samples: Vec<f32>,
    /// Loop start from a `smpl` chunk, in samples.
    pub loop_start: Option<usize>,
}

/// Read PCM (8/16/24/32-bit) or 32-bit float WAV files.
pub fn read_wav(d: &[u8]) -> Result<WavData, String> {
    if d.len() < 12 || &d[0..4] != b"RIFF" || &d[8..12] != b"WAVE" {
        return Err(tr("no es un archivo WAV").into());
    }
    let u16_at = |p: usize| u16::from_le_bytes([d[p], d[p + 1]]);
    let u32_at = |p: usize| u32::from_le_bytes([d[p], d[p + 1], d[p + 2], d[p + 3]]);
    let mut p = 12;
    let (mut format, mut channels, mut rate, mut bits) = (0u16, 0u16, 0u32, 0u16);
    let mut data: Option<&[u8]> = None;
    let mut loop_start = None;
    while p + 8 <= d.len() {
        let id = &d[p..p + 4];
        let len = u32_at(p + 4) as usize;
        let body = &d[p + 8..(p + 8 + len).min(d.len())];
        match id {
            b"fmt " if body.len() >= 16 => {
                format = u16_at(p + 8);
                channels = u16_at(p + 10);
                rate = u32_at(p + 12);
                bits = u16_at(p + 22);
                if format == 0xFFFE && body.len() >= 26 {
                    format = u16_at(p + 32);
                }
            }
            b"data" => data = Some(body),
            b"smpl" if body.len() >= 36 + 24 => {
                if u32_at(p + 8 + 28) > 0 {
                    loop_start = Some(u32_at(p + 8 + 36 + 8) as usize);
                }
            }
            _ => {}
        }
        p += 8 + len + (len & 1);
    }
    let data = data.ok_or(tr("el WAV no tiene datos"))?;
    if channels == 0 || rate == 0 {
        return Err(tr("formato WAV no válido").into());
    }
    let bps = (bits / 8) as usize;
    let frame = bps * channels as usize;
    if frame == 0 {
        return Err(tr("formato WAV no válido").into());
    }
    let sample = |b: &[u8]| -> f32 {
        match (format, bits) {
            (1, 8) => (b[0] as f32 - 128.0) * 256.0,
            (1, 16) => i16::from_le_bytes([b[0], b[1]]) as f32,
            (1, 24) => (((b[0] as i32) << 8 | (b[1] as i32) << 16 | (b[2] as i32) << 24) >> 16) as f32,
            (1, 32) => (i32::from_le_bytes([b[0], b[1], b[2], b[3]]) >> 16) as f32,
            (3, 32) => f32::from_le_bytes([b[0], b[1], b[2], b[3]]) * 32767.0,
            _ => 0.0,
        }
    };
    if !matches!((format, bits), (1, 8) | (1, 16) | (1, 24) | (1, 32) | (3, 32)) {
        return Err(trf!("formato WAV no soportado ({bits} bits, tipo {format})", bits, format));
    }
    let samples = data
        .chunks_exact(frame)
        .map(|f| f.chunks_exact(bps).map(sample).sum::<f32>() / channels as f32)
        .collect();
    Ok(WavData { rate, samples, loop_start })
}
