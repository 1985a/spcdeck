//! "Paquete para DAW": everything an audio engineer needs to rework a song in
//! any DAW. Dry stems per voice, the echo return and the full mix, all aligned
//! from zero, in 24-bit or float WAV with loop markers; MIDI for the song's own
//! samples and for General MIDI; the samples as a SoundFont bank, SFZ files and
//! looped WAVs; the echo settings; and a guide (LEEME.txt) plus info.json.

use spcdeck_i18n::{tr, trf};
use crate::export::decoded_samples;
use crate::player::{LoopMode, PlaybackSettings, Player, Song};
use crate::resample::resample;
use spc_core::Apu;
use spc_tools::midi::{export_midi, MidiOptions};
use spc_tools::notes::hz_to_midi;
use spc_tools::soundfont::{noise_sample, save_sf2, save_sfz, Envelope, Instrument};
use spc_tools::wav::{save_wav_looped, save_wav_studio, StudioFormat};
use spc_tools::Analysis;
use std::collections::BTreeMap;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

const SR: u32 = spc_core::SAMPLE_RATE;
/// Longest render, as a guard against songs that never end.
const MAX_SECONDS: usize = 30 * 60;

#[derive(Clone, Debug)]
pub struct DawOptions {
    /// Output rate of the audio files (32000 = the chip's own rate, untouched).
    pub rate: u32,
    pub format: StudioFormat,
    /// Passes through the loop.
    pub loops: u32,
}

impl Default for DawOptions {
    fn default() -> Self {
        DawOptions { rate: 48000, format: StudioFormat::Float32, loops: 2 }
    }
}

#[derive(Clone, Debug, Default)]
pub struct DawReport {
    pub dir: PathBuf,
    pub stems: usize,
    pub instruments: usize,
    pub files: usize,
    /// Largest difference, in 16-bit steps, between the sum of the dry stems
    /// plus the echo and the full mix where the chip did not clip (rounding:
    /// at most one step per stem).
    pub sum_error: f32,
    /// Samples of the original mix that the chip clipped (its 16-bit voice
    /// accumulator saturates); the stems carry the full signal there.
    pub clipped: usize,
    pub seconds: f64,
}

/// What one render isolates.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Part {
    Mix,
    Echo,
    Dry(u8),
}

/// Characters that some systems refuse in file names.
fn file_name(s: &str) -> String {
    let t: String = s.chars().map(|c| if "/\\:*?\"<>|".contains(c) || c.is_control() { '-' } else { c }).collect();
    t.trim().trim_matches('.').to_string()
}

/// The sample a voice plays most, for naming its stem.
fn main_sample(a: &Analysis, voice: u8) -> Option<u8> {
    let mut count: BTreeMap<u8, usize> = BTreeMap::new();
    for n in a.notes.iter().filter(|n| n.voice == voice && !n.noise) {
        *count.entry(n.srcn).or_default() += 1;
    }
    count.into_iter().max_by_key(|e| e.1).map(|e| e.0)
}

fn instrument_name(a: &Analysis, srcn: u8) -> String {
    a.instrument_of(srcn).map(|g| g.kind.name().to_string()).unwrap_or_else(|| tr("Muestra").into())
}

fn voice_label(a: &Analysis, voice: u8) -> String {
    let uses_noise = a.notes.iter().any(|n| n.voice == voice && n.noise);
    match main_sample(a, voice) {
        Some(s) => instrument_name(a, s),
        None if uses_noise => tr("Ruido").into(),
        None => tr("Canal").into(),
    }
}

/// Playback settings for a studio render: the console's own sound, with no
/// SPC Deck mixer, effects or analog filter, and no fade when the song loops.
fn studio_settings(a: &Analysis, loops: u32) -> PlaybackSettings {
    PlaybackSettings {
        lowpass: false,
        loop_mode: LoopMode::Count(loops.max(1)),
        fade_seconds: (a.song_loop.is_some() || a.end.is_some()).then_some(0.0),
        ..Default::default()
    }
}

fn render(song: &Arc<Song>, a: &Arc<Analysis>, base: &PlaybackSettings, part: Part) -> Vec<f32> {
    let mut s = base.clone();
    match part {
        Part::Mix => {}
        Part::Echo => s.dsp_options.disable_main = true,
        Part::Dry(v) => {
            s.solo = Some(v);
            s.dsp_options.disable_echo = true;
        }
    }
    let mut p = Player::new(song.clone(), s);
    p.set_analysis(a.clone());
    p.render_native_f32(MAX_SECONDS * SR as usize)
}

/// Loop points as named markers, in 32 kHz song samples.
fn markers(a: &Analysis, loops: u32, end: u64) -> Vec<(u64, String)> {
    let mut m = Vec::new();
    match a.song_loop {
        Some(l) => {
            if l.start > 0 {
                m.push((0, tr("Intro").to_string()));
            }
            for k in 0..loops.max(1) as u64 {
                let at = l.start + k * l.length;
                if at < end {
                    m.push((at, trf!("Vuelta {} del bucle", k + 1)));
                }
            }
            m.push((end, tr("Fin").to_string()));
        }
        None => {
            m.push((0, tr("Inicio").to_string()));
            m.push((end, tr("Fin").to_string()));
        }
    }
    m
}

fn seconds(samples: u64) -> f64 {
    samples as f64 / SR as f64
}

fn peak_db(pcm: &[f32]) -> f64 {
    let p = pcm.iter().fold(0f32, |m, v| m.max(v.abs())) as f64;
    if p <= 0.0 {
        f64::NEG_INFINITY
    } else {
        20.0 * p.log10()
    }
}

/// The echo unit's registers at one point of the song.
#[derive(Clone, Debug, Default)]
struct EchoState {
    at: u64,
    delay_ms: u32,
    feedback: f64,
    fir: [i8; 8],
    volume: (f64, f64),
    main_volume: (f64, f64),
    voices: Vec<u8>,
    writes: bool,
}

fn echo_state(song: &Song, at: u64) -> EchoState {
    let mut apu = Apu::from_spc(&song.spc);
    apu.dsp.record_events = false;
    for _ in 0..at {
        apu.run_sample();
    }
    let r = &apu.dsp.regs;
    let s = |i: usize| r[i] as i8 as f64 / 128.0;
    let mut fir = [0i8; 8];
    for (i, c) in fir.iter_mut().enumerate() {
        *c = r[0x0F + i * 0x10] as i8;
    }
    EchoState {
        at,
        delay_ms: (r[0x7D] as u32 & 0x0F) * 16,
        feedback: s(0x0D),
        fir,
        volume: (s(0x2C), s(0x3C)),
        main_volume: (s(0x0C), s(0x1C)),
        voices: (0..8u8).filter(|v| r[0x4D] & (1 << v) != 0).collect(),
        writes: r[0x6C] & 0x20 == 0,
    }
}

/// The envelope a sample is played with most often.
fn usual_envelope<'a>(notes: impl Iterator<Item = &'a spc_tools::NoteEvent>) -> Envelope {
    let mut count: BTreeMap<(u8, u8, u8), usize> = BTreeMap::new();
    for n in notes.filter(|n| n.keyed) {
        *count.entry((n.adsr1, n.adsr2, n.gain)).or_default() += 1;
    }
    let (a1, a2, g) = count.into_iter().max_by_key(|e| e.1).map(|e| e.0).unwrap_or((0x8F, 0xE0, 0));
    Envelope::from_snes(a1, a2, g)
}

/// The song's samples as sampler instruments, with the program each one gets.
fn instruments(song: &Song, a: &Analysis) -> (Vec<Instrument>, BTreeMap<u8, u8>, Option<u8>, Vec<u8>) {
    let decoded = decoded_samples(song, a);
    let mut list = Vec::new();
    let mut programs = BTreeMap::new();
    let mut srcns = Vec::new();
    for (srcn, dec) in decoded {
        if dec.pcm.len() < 16 || dec.pcm.iter().all(|&s| s == 0) || list.len() >= 127 {
            continue;
        }
        let (root_key, cents) = Instrument::tuning(hz_to_midi(a.base_hz(srcn)));
        programs.insert(srcn, list.len() as u8);
        srcns.push(srcn);
        list.push(Instrument {
            name: format!("{srcn:02X} {}", instrument_name(a, srcn)),
            pcm: dec.pcm,
            rate: SR,
            loop_start: dec.loop_start,
            root_key,
            cents,
            envelope: usual_envelope(a.notes.iter().filter(|n| n.srcn == srcn && !n.noise)),
        });
    }
    let noise = a.notes.iter().any(|n| n.noise).then(|| {
        list.push(Instrument {
            name: tr("Ruido").into(),
            pcm: noise_sample(),
            rate: SR,
            loop_start: Some(0),
            root_key: 60,
            cents: 0,
            envelope: usual_envelope(a.notes.iter().filter(|n| n.noise)),
        });
        (list.len() - 1) as u8
    });
    (list, programs, noise, srcns)
}

/// Write the package into `dir` (created if needed). `cancel` stops between renders.
pub fn export_daw(dir: &Path, song: &Arc<Song>, a: &Arc<Analysis>, opts: &DawOptions, cancel: &AtomicBool) -> io::Result<DawReport> {
    if !(8000..=192000).contains(&opts.rate) {
        return Err(io::Error::other(tr("Frecuencia fuera del rango de exportación")));
    }
    let audio_dir = dir.join("Audio");
    let midi_dir = dir.join("MIDI");
    let ins_dir = dir.join(tr("Instrumentos"));
    let wav_dir = ins_dir.join(tr("Muestras"));
    let sfz_dir = ins_dir.join("SFZ");
    for d in [&audio_dir, &midi_dir, &wav_dir, &sfz_dir, &dir.join("Original")] {
        std::fs::create_dir_all(d)?;
    }
    let title = song.title();
    let base = file_name(&title);
    let settings = studio_settings(a, opts.loops);
    let voices: Vec<u8> = (0..8u8).filter(|v| a.notes.iter().any(|n| n.voice == *v)).collect();
    let mut parts = vec![Part::Mix, Part::Echo];
    parts.extend(voices.iter().map(|&v| Part::Dry(v)));
    let names: Vec<String> = parts
        .iter()
        .map(|p| match p {
            Part::Mix => tr("00 Mezcla completa").to_string(),
            Part::Echo => trf!("{} Eco (retorno)", format!("{:02}", voices.len() + 1)),
            Part::Dry(v) => trf!("{} Canal {} - {} (seco)", format!("{:02}", v + 1), v + 1, file_name(&voice_label(a, *v))),
        })
        .collect();

    // Render every part in parallel; each is written as soon as it is ready.
    // The mix and the sum of the others are kept to check that they add up.
    let mix: Mutex<Vec<f32>> = Mutex::new(Vec::new());
    let sum: Mutex<Vec<f32>> = Mutex::new(Vec::new());
    let peaks: Mutex<Vec<(usize, f64, u64)>> = Mutex::new(Vec::new());
    let next = AtomicUsize::new(0);
    let failed: Mutex<Option<io::Error>> = Mutex::new(None);
    // Each render holds the part twice (native and converted): four at a time
    // keep memory near a gigabyte for a five-minute song.
    let workers = std::thread::available_parallelism().map(|n| n.get().saturating_sub(1)).unwrap_or(1).clamp(1, parts.len().min(4));
    std::thread::scope(|scope| {
        for _ in 0..workers {
            scope.spawn(|| loop {
                let i = next.fetch_add(1, Ordering::Relaxed);
                if i >= parts.len() || cancel.load(Ordering::Relaxed) || failed.lock().unwrap().is_some() {
                    break;
                }
                let pcm = render(song, a, &settings, parts[i]);
                let frames = (pcm.len() / 2) as u64;
                if parts[i] != Part::Mix {
                    let mut s = sum.lock().unwrap();
                    if s.len() < pcm.len() {
                        s.resize(pcm.len(), 0.0);
                    }
                    s.iter_mut().zip(&pcm).for_each(|(a, b)| *a += b);
                }
                peaks.lock().unwrap().push((i, peak_db(&pcm), frames));
                let out = resample(&pcm, 2, SR, opts.rate);
                if parts[i] == Part::Mix {
                    *mix.lock().unwrap() = pcm;
                } else {
                    drop(pcm);
                }
                let marks: Vec<(u64, String)> = markers(a, opts.loops, frames)
                    .into_iter()
                    .map(|(at, name)| (at * opts.rate as u64 / SR as u64, name))
                    .collect();
                let path = audio_dir.join(format!("{}.wav", names[i]));
                if let Err(e) = save_wav_studio(&path, opts.rate, 2, &out, opts.format, &marks) {
                    *failed.lock().unwrap() = Some(e);
                }
            });
        }
    });
    if let Some(e) = failed.into_inner().unwrap() {
        return Err(e);
    }
    if cancel.load(Ordering::Relaxed) {
        return Err(io::Error::other(tr("Exportación detenida")));
    }
    let mix = mix.into_inner().unwrap();
    let sum = sum.into_inner().unwrap();
    let frames = (mix.len() / 2) as u64;
    let rounding = parts.len() as f32;
    let (mut sum_error, mut clipped) = (0f32, 0usize);
    for i in 0..mix.len().max(sum.len()) {
        let d = (mix.get(i).copied().unwrap_or(0.0) - sum.get(i).copied().unwrap_or(0.0)).abs() * 32768.0;
        if d <= rounding {
            sum_error = sum_error.max(d);
        } else {
            clipped += 1;
        }
    }
    let mut peaks = peaks.into_inner().unwrap();
    peaks.sort_by_key(|p| p.0);

    // Instruments: looped WAVs, one SFZ each and a SoundFont with all of them.
    let (ins, programs, noise_program, srcns) = instruments(song, a);
    let mut sample_files = Vec::new();
    for (k, i) in ins.iter().enumerate() {
        let name = file_name(&i.name);
        save_wav_looped(&wav_dir.join(format!("{name}.wav")), i.rate, &i.pcm, i.loop_start, Some(i.root_key))?;
        save_sfz(&sfz_dir.join(format!("{name}.sfz")), i, &format!("../{}/{name}.wav", tr("Muestras")))?;
        sample_files.push((k, name));
    }
    let comment = trf!("{title} · {} · exportado con SPC Deck", title, song.spc.tags.game);
    save_sf2(&ins_dir.join(format!("{base}.sf2")), &title, &comment, &ins)?;

    // MIDI, aligned with the audio from time zero.
    let marks = markers(a, opts.loops, frames);
    let bank = MidiOptions {
        loops: opts.loops,
        bank: Some(programs.clone()),
        noise_program: noise_program.unwrap_or(0),
        markers: marks.clone(),
        end: Some(frames),
        ..Default::default()
    };
    std::fs::write(midi_dir.join(trf!("{base} - instrumentos originales.mid", base)), export_midi(a, &song.spc.tags, &bank))?;
    let gm = MidiOptions { loops: opts.loops, markers: marks.clone(), end: Some(frames), ..Default::default() };
    std::fs::write(midi_dir.join(trf!("{base} - General MIDI.mid", base)), export_midi(a, &song.spc.tags, &gm))?;
    std::fs::write(dir.join("Original").join(format!("{base}.spc")), song.spc.to_bytes())?;

    // Echo settings where the loop starts (drivers often set them after the first notes).
    let echo_at = a.song_loop.map(|l| l.start).unwrap_or(SR as u64 * 2).min(frames);
    let echo = echo_state(song, echo_at.max(SR as u64 / 2));

    let bpm = a.bpm.unwrap_or(120.0);
    let csv: String = std::iter::once(tr("Marcador;Segundos;Muestra a la frecuencia exportada;Compás (4/4)").to_string())
        .chain(marks.iter().map(|(at, name)| {
            let beats = seconds(*at) * bpm / 60.0;
            format!("{name};{:.6};{};{:.2}", seconds(*at), at * opts.rate as u64 / SR as u64, 1.0 + beats / 4.0)
        }))
        .collect::<Vec<_>>()
        .join("\n");
    std::fs::write(dir.join(tr("marcadores.csv")), csv + "\n")?;

    let info = info_json(song, a, opts, &names, &peaks, &echo, &ins, &srcns, noise_program, frames, (sum_error, clipped), &marks);
    std::fs::write(dir.join("info.json"), serde_json::to_string_pretty(&info).unwrap_or_default())?;
    let guide = leeme(song, a, opts, &names, &peaks, &echo, &ins, &sample_files, frames, (sum_error, clipped), &marks, &base);
    std::fs::write(dir.join(tr("LEEME.txt")), guide)?;

    Ok(DawReport {
        dir: dir.to_path_buf(),
        stems: names.len(),
        instruments: ins.len(),
        files: names.len() + ins.len() * 2 + 7,
        sum_error,
        clipped,
        seconds: seconds(frames),
    })
}

#[allow(clippy::too_many_arguments)]
fn info_json(
    song: &Song,
    a: &Analysis,
    opts: &DawOptions,
    names: &[String],
    peaks: &[(usize, f64, u64)],
    echo: &EchoState,
    ins: &[Instrument],
    srcns: &[u8],
    noise_program: Option<u8>,
    frames: u64,
    (sum_error, clipped): (f32, usize),
    marks: &[(u64, String)],
) -> serde_json::Value {
    let t = &song.spc.tags;
    serde_json::json!({
        "programa": trf!("SPC Deck {}", env!("CARGO_PKG_VERSION")),
        "titulo": song.title(),
        "juego": t.game,
        "autor": t.artist,
        "audio": {
            "frecuencia_hz": opts.rate,
            "frecuencia_original_hz": SR,
            "formato": match opts.format { StudioFormat::Float32 => tr("WAV 32 bits coma flotante"), StudioFormat::Pcm24 => tr("WAV 24 bits PCM") },
            "duracion_s": seconds(frames),
            "vueltas_del_bucle": opts.loops,
            "suma_de_pistas_frente_a_mezcla_max_lsb16": sum_error,
            "muestras_recortadas_por_el_chip_en_la_mezcla": clipped,
            "pistas": names.iter().enumerate().map(|(i, n)| serde_json::json!({
                "archivo": trf!("Audio/{n}.wav", n),
                "pico_dbfs": peaks.iter().find(|p| p.0 == i).map(|p| if p.1.is_finite() { (p.1 * 10.0).round() / 10.0 } else { -999.0 }),
            })).collect::<Vec<_>>(),
        },
        "tempo_bpm_estimado": a.bpm,
        "bucle": a.song_loop.map(|l| serde_json::json!({"inicio_s": seconds(l.start), "duracion_s": seconds(l.length)})),
        "marcadores": marks.iter().map(|(at, n)| serde_json::json!({"nombre": n, "segundos": seconds(*at)})).collect::<Vec<_>>(),
        "eco": {
            "medido_en_s": seconds(echo.at),
            "retardo_ms": echo.delay_ms,
            "realimentacion": echo.feedback,
            "volumen_eco": [echo.volume.0, echo.volume.1],
            "volumen_principal": [echo.main_volume.0, echo.main_volume.1],
            "fir": echo.fir,
            "canales_con_eco": echo.voices.iter().map(|v| v + 1).collect::<Vec<_>>(),
            "escritura_activa": echo.writes,
        },
        "instrumentos": ins.iter().enumerate().map(|(k, i)| serde_json::json!({
            "programa_midi": k,
            "muestra_srcn": srcns.get(k).map(|s| format!("{s:02X}")),
            "nombre": i.name,
            "nota_raiz": i.root_key,
            "afinacion_cents": i.cents,
            "bucle_desde": i.loop_start,
            "longitud": i.pcm.len(),
            "envolvente": {"ataque_s": i.envelope.attack_s, "caida_s": i.envelope.decay_s, "sostenido": i.envelope.sustain, "liberacion_s": i.envelope.release_s},
        })).collect::<Vec<_>>(),
        "programa_ruido": noise_program,
    })
}

#[allow(clippy::too_many_arguments)]
fn leeme(
    song: &Song,
    a: &Analysis,
    opts: &DawOptions,
    names: &[String],
    peaks: &[(usize, f64, u64)],
    echo: &EchoState,
    ins: &[Instrument],
    sample_files: &[(usize, String)],
    frames: u64,
    (sum_error, clipped): (f32, usize),
    marks: &[(u64, String)],
    base: &str,
) -> String {
    let t = &song.spc.tags;
    let mut s = String::new();
    let mut line = |x: String| {
        s.push_str(&x);
        s.push('\n');
    };
    line(trf!("PAQUETE PARA DAW · {}", song.title()));
    for (k, v) in [(tr("Juego"), &t.game), (tr("Autor"), &t.artist)] {
        if !v.is_empty() {
            line(format!("{k}: {v}"));
        }
    }
    line(trf!("Exportado con SPC Deck {}", env!("CARGO_PKG_VERSION")));
    line(String::new());
    line(tr("DATOS PARA EL PROYECTO").into());
    let bpm = a.bpm.map(|b| trf!("{b} BPM (estimado; si la rejilla no cuadra, ajústalo a oído)", b = format!("{:.2}", b))).unwrap_or(tr("desconocido (el MIDI usa 120)").into());
    line(trf!("- Tempo: {bpm}. Compás 4/4.", bpm));
    let fmt = match opts.format {
        StudioFormat::Float32 => tr("32 bits en coma flotante"),
        StudioFormat::Pcm24 => tr("24 bits"),
    };
    line(trf!("- Audio: WAV estéreo de {fmt} a {} Hz. Duración {} s.", fmt, opts.rate, format!("{:.3}", seconds(frames))));
    match a.song_loop {
        Some(l) => line(trf!("- Bucle: empieza en {} s y dura {} s. Hay {} vuelta(s). La última vuelta se puede repetir sin cortes: termina exactamente donde empieza.", format!("{:.3}", seconds(l.start)), format!("{:.3}", seconds(l.length)), opts.loops)),
        None if a.end.is_some() => line(tr("- La canción no tiene bucle: termina por sí sola.").into()),
        None => {
            let fade = song.spc.tagged_length().map(|t| t.1).unwrap_or(8.0);
            line(trf!("- No se detectó bucle: dura lo que indican sus etiquetas{}.", if fade > 0.0 { trf!(", con un fundido final de {fade} s en todas las pistas", fade = format!("{:.1}", fade)) } else { String::new() }))
        }
    }
    line(tr("- Marcadores (también dentro de cada WAV, en el MIDI y en marcadores.csv):").into());
    for (at, n) in marks {
        line(format!("    {:>9.3} s  {n}", seconds(*at)));
    }
    line(String::new());
    line(tr("CÓMO EMPEZAR EN CUALQUIER DAW (Reaper, FL Studio, Ableton, Cubase, Logic, Bitwig, Studio One, Ardour, LMMS…)").into());
    line(tr("1. Crea un proyecto a la frecuencia de los WAV y pon el tempo indicado arriba.").into());
    line(tr("2. Arrastra todos los archivos de Audio/ al compás 1 (tiempo 0). Están alineados entre sí y con el MIDI.").into());
    line(tr("3. Silencia «00 Mezcla completa»: es la referencia. Las pistas «(seco)» más «Eco (retorno)» suman esa mezcla (ver la comprobación más abajo).").into());
    line(tr("4. Mezcla cada canal a tu gusto. Sustituye el eco del SNES por tus propios efectos o recréalo con los datos de abajo.").into());
    line(tr("5. Para tocar las partes con otros sonidos, importa los MIDI de MIDI/ (una pista por canal del SNES).").into());
    line(String::new());
    line(tr("PISTAS DE AUDIO").into());
    for (i, n) in names.iter().enumerate() {
        let peak = peaks.iter().find(|p| p.0 == i).map(|p| p.1).unwrap_or(f64::NEG_INFINITY);
        let peak = if peak.is_finite() { trf!("pico {peak} dBFS", peak = format!("{:.1}", peak)) } else { tr("silencio").into() };
        line(trf!("- Audio/{n}.wav  ({peak})", n, peak));
    }
    line(trf!("- Comprobación: las pistas «(seco)» más el eco suman la mezcla con una diferencia máxima de {sum_error} pasos de 16 bits{}.", sum_error = format!("{:.0}", sum_error), if sum_error == 0.0 { tr(" (exacta)").to_string() } else { tr(", por el redondeo del volumen principal en cada pista: inaudible").to_string() }));
    if clipped > 0 {
        line(trf!("- En {clipped} muestras ({} s en total) el propio chip recortó la mezcla original porque la suma de las voces saturó. Las pistas por separado no tienen ese recorte: al mezclarlas en el DAW, con margen, desaparece.", clipped, format!("{:.3}", clipped as f64 / 2.0 / SR as f64)));
    }
    line(tr("- Es la salida del chip tal cual: sin el mezclador, los efectos ni el volumen de SPC Deck, con la panorámica y los volúmenes que fija el propio juego.").into());
    line(tr("- No lleva el filtro analógico de la consola. Para que suene como en una Super Nintendo, pon un paso bajo suave hacia 11,5 kHz en el bus maestro.").into());
    if opts.rate != SR {
        line(trf!("- El chip genera 16 bits a {SR} Hz. Se ha convertido a {} Hz con un filtro sinc de alta calidad: no añade detalle, pero evita conversiones en el DAW.", SR, opts.rate));
    }
    line(String::new());
    line("MIDI".into());
    line(trf!("- MIDI/{base} - instrumentos originales.mid: cada canal del SNES en su canal MIDI (1-8), con cambios de programa que eligen el instrumento del banco Instrumentos/{base}.sf2. Las notas están a la altura real que suena cada muestra.", base));
    line(trf!("- MIDI/{base} - General MIDI.mid: los mismos canales con instrumentos General MIDI estimados y la percusión en el canal 10, para librerías orquestales o sintetizadores.", base));
    line(tr("- El MIDI no recoge vibratos, portamentos ni cambios de volumen dentro de una nota; esos detalles están en el audio.").into());
    line(String::new());
    line(tr("INSTRUMENTOS").into());
    line(trf!("- Instrumentos/{base}.sf2: banco SoundFont con todas las muestras (programa = número de la lista). Ábrelo con cualquier reproductor SF2 (Fruity Soundfont Player, sfizz, Polyphone, el sampler de tu DAW…).", base));
    line(tr("- Instrumentos/SFZ/*.sfz: un instrumento por muestra, para sfizz (gratuito, VST3/AU/LV2), Sforzando, TAL-Sampler, Bitwig o Kontakt.").into());
    line(tr("- Instrumentos/Muestras/*.wav: las muestras a 32 kHz, 16 bits, con punto de bucle y nota raíz en el propio WAV (chunk smpl).").into());
    line(tr("- La envolvente de cada instrumento se aproxima a la ADSR/GAIN que usa el juego con más frecuencia. La afinación sale del análisis; si alguna suena desafinada, corrige su nota raíz en el sampler.").into());
    for (k, name) in sample_files {
        let i = &ins[*k];
        line(trf!("    programa {k}  {name}  (raíz {} {} cents{})", k = format!("{:>3}", k), name, spc_tools::notes::note_name_ascii(i.root_key as i32, spc_tools::Notation::English), format!("{:+}", i.cents), if i.loop_start.is_some() { tr(", con bucle") } else { "" }));
    }
    line(String::new());
    line(trf!("ECO DEL SNES (registros a {} s)", format!("{:.2}", seconds(echo.at))));
    if echo.writes && echo.delay_ms > 0 && !echo.voices.is_empty() {
        line(trf!("- Retardo: {} ms. Realimentación: {} %.", echo.delay_ms, format!("{:.0}", echo.feedback * 100.0)));
        line(trf!("- Volumen del eco: L {} %, R {} %. Volumen principal: L {} %, R {} %.", format!("{:.0}", echo.volume.0 * 100.0), format!("{:.0}", echo.volume.1 * 100.0), format!("{:.0}", echo.main_volume.0 * 100.0), format!("{:.0}", echo.main_volume.1 * 100.0)));
        line(trf!("- Canales que envían al eco: {}.", echo.voices.iter().map(|v| (v + 1).to_string()).collect::<Vec<_>>().join(", ")));
        line(trf!("- Filtro FIR de 8 coeficientes (aplicado a la señal que vuelve, /128): {}.", echo.fir.iter().map(|c| c.to_string()).collect::<Vec<_>>().join(", ")));
        line(tr("- Para recrearlo: un delay con ese tiempo y esa realimentación, en un envío desde esos canales; el FIR equivale a un ecualizador sobre las repeticiones.").into());
    } else {
        line(tr("- En ese punto el eco está apagado o sin canales; la pista de eco puede estar en silencio.").into());
    }
    line(tr("- Los valores pueden cambiar durante la canción: la pista «Eco (retorno)» es la referencia exacta.").into());
    line(String::new());
    line(tr("OTROS ARCHIVOS").into());
    line(trf!("- Original/{base}.spc: la canción tal como se exportó, por si hay que repetir algo.", base));
    line(tr("- info.json: los mismos datos en formato legible por programas.").into());
    s
}

#[cfg(test)]
mod tests {
    use super::*;
    use spc_core::demo::demo_spc;
    use spc_tools::{analyze, AnalysisOptions};

    /// Rate, interleaved samples (1.0 = full scale) and raw bytes of a studio WAV.
    fn read_f32_wav(path: &Path) -> (u32, Vec<f32>, Vec<u8>) {
        let d = std::fs::read(path).unwrap();
        let u32_at = |p: usize| u32::from_le_bytes([d[p], d[p + 1], d[p + 2], d[p + 3]]);
        let (rate, format, bits) = (u32_at(24), u16::from_le_bytes([d[20], d[21]]), u16::from_le_bytes([d[34], d[35]]));
        let mut p = 12;
        let mut out = Vec::new();
        while p + 8 <= d.len() {
            let len = u32_at(p + 4) as usize;
            if &d[p..p + 4] == b"data" {
                let body = &d[p + 8..p + 8 + len];
                out = match (format, bits) {
                    (3, 32) => body.chunks_exact(4).map(|b| f32::from_le_bytes([b[0], b[1], b[2], b[3]])).collect(),
                    (1, 24) => body.chunks_exact(3).map(|b| ((i32::from_le_bytes([0, b[0], b[1], b[2]]) >> 8) as f32) / 8_388_608.0).collect(),
                    other => panic!("{other:?}"),
                };
            }
            p += 8 + len + (len & 1);
        }
        (rate, out, d)
    }

    #[test]
    fn package_has_aligned_stems_that_add_up_to_the_mix() {
        let song = Arc::new(Song { path: None, display_name: "demo".into(), spc: demo_spc() });
        let a = Arc::new(analyze(&song.spc, &AnalysisOptions::default()));
        let dir = std::env::temp_dir().join(format!("spcdeck-daw-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let opts = DawOptions { rate: 32000, format: StudioFormat::Float32, loops: 2 };
        let r = export_daw(&dir, &song, &a, &opts, &AtomicBool::new(false)).unwrap();
        // The chip rounds the main volume once on the mix and once per voice on
        // each stem: at most one 16-bit step per stem.
        assert!(r.sum_error <= 3.0, "{}", r.sum_error);
        assert_eq!(r.clipped, 0);
        assert_eq!(r.stems, 2 + 3);
        let audio: Vec<PathBuf> = {
            let mut v: Vec<_> = std::fs::read_dir(dir.join("Audio")).unwrap().map(|e| e.unwrap().path()).collect();
            v.sort();
            v
        };
        assert_eq!(audio.len(), 5);
        let (rate, mix, raw) = read_f32_wav(&audio[0]);
        assert_eq!(rate, 32000);
        assert!(raw.windows(4).any(|w| w == b"cue ") && raw.ends_with(b"Fin\0"));
        assert!(raw.windows(20).any(|w| w == b"Vuelta 2 del bucle\0\0"));
        // Same length everywhere; the dry voices plus the echo give the mix back.
        let mut sum = vec![0f32; mix.len()];
        for p in &audio[1..] {
            let (_, x, _) = read_f32_wav(p);
            assert_eq!(x.len(), mix.len(), "{}", p.display());
            sum.iter_mut().zip(&x).for_each(|(s, v)| *s += v);
        }
        let err = mix.iter().zip(&sum).map(|(m, s)| (m - s).abs()).fold(0f32, f32::max);
        assert!((err * 32768.0 - r.sum_error).abs() < 0.01, "{err}");
        // Native rate and float: samples are the chip's 16-bit values.
        assert!(mix.iter().all(|v| (v * 32768.0 - (v * 32768.0).round()).abs() < 1e-3));
        // Ends exactly after two passes of the loop, without a fade.
        let l = a.song_loop.unwrap();
        assert_eq!(mix.len() as u64 / 2, l.start + 2 * l.length);
        for f in [
            "LEEME.txt",
            "info.json",
            "marcadores.csv",
            "Instrumentos/Demo.sf2",
            "MIDI/Demo - instrumentos originales.mid",
            "MIDI/Demo - General MIDI.mid",
        ] {
            let p = dir.join(f);
            assert!(p.exists() || dir.join(f.replace("Demo", &file_name(&song.title()))).exists(), "{f}");
        }
        let sfz = std::fs::read_dir(dir.join("Instrumentos/SFZ")).unwrap().count();
        assert_eq!(sfz, r.instruments);
        let info: serde_json::Value = serde_json::from_slice(&std::fs::read(dir.join("info.json")).unwrap()).unwrap();
        assert_eq!(info["audio"]["pistas"].as_array().unwrap().len(), 5);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn resampled_24_bit_package_keeps_length_and_level() {
        let song = Arc::new(Song { path: None, display_name: "demo".into(), spc: demo_spc() });
        let a = Arc::new(analyze(&song.spc, &AnalysisOptions::default()));
        let dir = std::env::temp_dir().join(format!("spcdeck-daw48-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let opts = DawOptions { rate: 48000, format: StudioFormat::Pcm24, loops: 1 };
        export_daw(&dir, &song, &a, &opts, &AtomicBool::new(false)).unwrap();
        let mix = dir.join("Audio/00 Mezcla completa.wav");
        let (rate, x, raw) = read_f32_wav(&mix);
        assert_eq!(rate, 48000);
        assert_eq!(u16::from_le_bytes([raw[34], raw[35]]), 24);
        let l = a.song_loop.unwrap();
        let native = l.start + l.length;
        assert_eq!(x.len() as u64 / 2, (native * 3).div_ceil(2));
        assert!(x.iter().any(|v| v.abs() > 0.05));
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
