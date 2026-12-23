//! Offline export: WAV (whole mix or one file per channel), MIDI, and the BRR samples.

use spcdeck_i18n::{tr, trf};
use crate::player::{LoopMode, PlaybackSettings, Player, Song};
use spc_core::brr::decode_sample;
use spc_core::{Apu, SAMPLE_RATE};
use spc_tools::midi::{export_midi, MidiOptions};
use spc_tools::notes::hz_to_midi;
use spc_tools::wav::{save_wav, save_wav_looped};
use spc_tools::Analysis;
use std::path::{Path, PathBuf};
use std::sync::Arc;

/// Longest export, as a guard against songs that never end.
const MAX_EXPORT_SECONDS: u64 = 30 * 60;

/// Render a song as interleaved 16-bit stereo at `rate` Hz.
pub fn render_song(song: &Arc<Song>, analysis: Option<Arc<Analysis>>, settings: &PlaybackSettings, rate: u32) -> Vec<i16> {
    let mut s = settings.clone();
    if s.loop_mode == LoopMode::Infinite {
        s.loop_mode = LoopMode::Count(2);
    }
    s.ab = None;
    s.click = false;
    let mut p = Player::new(song.clone(), s);
    if let Some(a) = analysis {
        p.set_analysis(a);
    }
    let max_frames = (MAX_EXPORT_SECONDS * rate as u64) as usize;
    if rate == SAMPLE_RATE && (p.settings.speed - 1.0).abs() < 1e-9 {
        return p.render_native_i16(max_frames);
    }
    let mut out = Vec::new();
    let mut buf = vec![0f32; 4096 * 2];
    while !p.finished && out.len() / 2 < max_frames {
        p.render(&mut buf, rate);
        out.extend(buf.iter().map(|x| (x * 32767.0).clamp(-32768.0, 32767.0) as i16));
    }
    out
}

pub fn export_wav(path: &Path, song: &Arc<Song>, analysis: Option<Arc<Analysis>>, settings: &PlaybackSettings, rate: u32) -> std::io::Result<()> {
    let pcm = render_song(song, analysis, settings, rate);
    save_wav(path, rate, 2, &pcm)
}

/// Compressed export uses a pipe rather than a temporary PCM file.
pub fn compressed(path: &Path, song: &Arc<Song>, analysis: Arc<Analysis>, settings: &PlaybackSettings, rate: u32) -> std::io::Result<()> {
    use std::io::{Error, Write};
    use std::process::{Command, Stdio};
    if !(8000..=192000).contains(&rate) {
        return Err(Error::other(tr("Frecuencia fuera del rango de exportación")));
    }
    let codec = match path.extension().and_then(|s| s.to_str()).unwrap_or("").to_ascii_lowercase().as_str() {
        "flac" => "flac",
        "ogg" => "libvorbis",
        _ => return Err(Error::other(tr("Formato de audio desconocido"))),
    };
    let mut cmd = Command::new("ffmpeg");
    cmd.args(["-loglevel", "error", "-nostdin", "-n", "-f", "s16le", "-ar", &rate.to_string(), "-ac", "2", "-i", "pipe:0", "-c:a", codec]);
    if codec == "libvorbis" {
        cmd.args(["-q:a", "7"]);
    }
    let mut child =
        cmd.arg(std::path::absolute(path)?).stdin(Stdio::piped()).spawn().map_err(|e| Error::other(trf!("Se necesita FFmpeg: {e}", e)))?;
    let mut input = child.stdin.take().unwrap();
    let mut cfg = settings.clone();
    if cfg.loop_mode == LoopMode::Infinite {
        cfg.loop_mode = LoopMode::Count(2);
    }
    cfg.ab = None;
    cfg.click = false;
    let mut player = Player::new(song.clone(), cfg);
    player.set_analysis(analysis);
    let mut buf = [0f32; 8192];
    let mut bytes = [0u8; 16384];
    let mut frames = 0;
    let mut result = Ok(());
    while !player.finished && frames < MAX_EXPORT_SECONDS * rate as u64 {
        player.render(&mut buf, rate);
        for (s, b) in buf.iter().zip(bytes.chunks_exact_mut(2)) {
            b.copy_from_slice(&((*s * 32767.) as i16).to_le_bytes());
        }
        result = input.write_all(&bytes);
        if result.is_err() {
            break;
        }
        frames += 4096;
    }
    drop(input);
    if !child.wait()?.success() {
        return Err(Error::other(tr("FFmpeg no guardó el archivo. Comprueba que el destino esté libre y el códec disponible.")));
    }
    result
}

/// One WAV per voice that plays something (`<base>_canalN.wav`).
pub fn export_stems(
    dir: &Path,
    base: &str,
    song: &Arc<Song>,
    analysis: Option<Arc<Analysis>>,
    settings: &PlaybackSettings,
    rate: u32,
) -> std::io::Result<Vec<PathBuf>> {
    std::fs::create_dir_all(dir)?;
    let used: Vec<u8> = match &analysis {
        Some(a) => (0..8u8).filter(|v| a.notes.iter().any(|n| n.voice == *v)).collect(),
        None => (0..8).collect(),
    };
    let mut paths = Vec::new();
    for v in used {
        let mut s = settings.clone();
        s.solo = Some(v);
        let pcm = render_song(song, analysis.clone(), &s, rate);
        let p = dir.join(format!("{base}_canal{}.wav", v + 1));
        save_wav(&p, rate, 2, &pcm)?;
        paths.push(p);
    }
    Ok(paths)
}

pub fn export_midi_file(path: &Path, song: &Song, analysis: &Analysis, loops: u32, transpose: i32) -> std::io::Result<()> {
    let data = export_midi(analysis, &song.spc.tags, &MidiOptions { loops, transpose, ..Default::default() });
    std::fs::write(path, data)
}

/// The song's samples, decoded from the SPC's initial state.
pub fn decoded_samples(song: &Song, analysis: &Analysis) -> std::collections::BTreeMap<u8, spc_core::brr::DecodedSample> {
    let apu = Apu::from_spc(&song.spc);
    analysis
        .samples
        .keys()
        .map(|&s| {
            let (start, lp) = apu.dsp.sample_addresses(&apu.ram, s);
            (s, decode_sample(&apu.ram, start, lp, 4096))
        })
        .collect()
}

/// Impulse Tracker module with the song's samples, envelopes and notes.
pub fn export_it_file(path: &Path, song: &Song, analysis: &Analysis) -> std::io::Result<spc_tools::it::ItInfo> {
    let decoded = decoded_samples(song, analysis);
    let (data, info) = spc_tools::it::export_it(analysis, &decoded, &song.spc.tags, &Default::default());
    std::fs::write(path, data)?;
    Ok(info)
}

/// Decode the instruments the song uses to WAV files (with loop points and root note).
pub fn export_samples(dir: &Path, song: &Song, analysis: Option<&Analysis>) -> std::io::Result<Vec<PathBuf>> {
    std::fs::create_dir_all(dir)?;
    let apu = Apu::from_spc(&song.spc);
    let srcns: Vec<u8> = match analysis {
        Some(a) => a.samples.keys().copied().collect(),
        None => (0..=255).collect(),
    };
    let mut out = Vec::new();
    for srcn in srcns {
        let (start, lp) = apu.dsp.sample_addresses(&apu.ram, srcn);
        let dec = decode_sample(&apu.ram, start, lp, 4096);
        if dec.pcm.len() < 16 || dec.pcm.iter().all(|&s| s == 0) {
            continue;
        }
        let root = analysis.and_then(|a| a.samples.get(&srcn)).and_then(|s| s.base_hz).map(|hz| hz_to_midi(hz).round().clamp(0.0, 127.0) as u8);
        let p = dir.join(format!("sample_{srcn:02X}.wav"));
        save_wav_looped(&p, SAMPLE_RATE, &dec.pcm, dec.loop_start, root)?;
        out.push(p);
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use spc_core::demo::demo_spc;
    use spc_tools::{analyze, AnalysisOptions};

    #[test]
    fn export_everything_for_the_demo() {
        let song = Arc::new(Song { path: None, display_name: "demo".into(), spc: demo_spc() });
        let a = Arc::new(analyze(&song.spc, &AnalysisOptions::default()));
        let dir = std::env::temp_dir().join("spcdeck_export_test");
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let settings = PlaybackSettings { loop_mode: LoopMode::Count(1), fade_seconds: Some(2.0), ..Default::default() };
        export_wav(&dir.join("demo.wav"), &song, Some(a.clone()), &settings, 48000).unwrap();
        let len = std::fs::metadata(dir.join("demo.wav")).unwrap().len();
        let secs = (len - 44) as f64 / (48000.0 * 4.0);
        assert!((secs - 11.0).abs() < 0.2, "{secs} s");
        let stems = export_stems(&dir, "demo", &song, Some(a.clone()), &settings, 32000).unwrap();
        assert_eq!(stems.len(), 3);
        export_midi_file(&dir.join("demo.mid"), &song, &a, 2, 0).unwrap();
        let info = export_it_file(&dir.join("demo.it"), &song, &a).unwrap();
        assert_eq!(info.instruments, 2);
        let samples = export_samples(&dir.join("samples"), &song, Some(&a)).unwrap();
        assert_eq!(samples.len(), 2);
    }
}
