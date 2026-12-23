//! Non-interactive commands.

use spcdeck_i18n::{tr, trf};
use crate::SoundArgs;
use spcdeck_engine::config::interpolation_from_str;
use spcdeck_engine::export::{export_midi_file, export_samples, export_stems, export_wav};
use spcdeck_engine::spc_core::{Apu, SpcFile};
use spcdeck_engine::spc_tools::notes::{hz_to_midi, note_name};
use spcdeck_engine::spc_tools::{analyze, Analysis, AnalysisOptions, Notation};
use spcdeck_engine::{format_time, Engine, LoopMode, PlaybackSettings, Song};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

pub type Res = Result<(), String>;

pub fn settings_from(a: &SoundArgs) -> Result<PlaybackSettings, String> {
    let mut s = PlaybackSettings {
        interpolation: interpolation_from_str(&a.interp).ok_or_else(|| trf!("interpolación desconocida: {}", a.interp))?,
        pitch_semitones: a.pitch.clamp(-6, 6),
        speed: (a.speed / 100.0).clamp(0.01, 8.0),
        tempo: (a.tempo / 100.0).clamp(0.25, 2.0),
        volume: (a.volume / 100.0).clamp(0.0, 1.0).powi(3),
        bass_boost: a.bass,
        lowpass: !a.no_lowpass,
        fade_seconds: a.fade,
        ..Default::default()
    };
    s.loop_mode = if a.infinite {
        LoopMode::Infinite
    } else if a.tag_length {
        LoopMode::Tags
    } else {
        LoopMode::Count(a.loops.max(1))
    };
    for &m in &a.mute {
        if (1..=8).contains(&m) {
            s.mute_mask |= 1 << (m - 1);
        }
    }
    if let Some(v) = a.solo {
        if (1..=8).contains(&v) {
            s.solo = Some(v - 1);
        }
    }
    Ok(s)
}

pub fn load_song(path: &Path) -> Result<Arc<Song>, String> {
    spcdeck_engine::playlist::load_source(&spcdeck_engine::playlist::Source::File(path.to_owned())).map(Arc::new)
}

fn analyze_with_progress(song: &Song) -> Analysis {
    eprint!("{}", tr("Analizando la canción (bucle, notas, tempo)… "));
    let _ = std::io::stderr().flush();
    let a = analyze(&song.spc, &AnalysisOptions::default());
    eprintln!("{}", tr("listo."));
    a
}

pub fn play(file: &Path, sound: &SoundArgs) -> Res {
    let song = load_song(file)?;
    let mut engine = Engine::new(true);
    if let Some(e) = &engine.audio_error {
        return Err(e.clone());
    }
    engine.settings = settings_from(sound)?;
    engine.start_song(song.clone());
    eprintln!("{}", trf!("{} — {}  (Ctrl+C para salir)", song.title(), song.spc.tags.game));
    loop {
        engine.tick();
        let v = engine.vis();
        let plan = engine.plan();
        let total = match plan.and_then(|p| p.total()) {
            Some(t) => format_time(t),
            None => "∞".into(),
        };
        let bpm = engine.analysis.as_ref().and_then(|a| a.bpm).map(|b| format!(" ♩{b:.0}")).unwrap_or_default();
        eprint!("\r▶ {} / {}{}   ", format_time(v.song_pos), total, bpm);
        let _ = std::io::stderr().flush();
        if v.finished {
            eprintln!();
            return Ok(());
        }
        std::thread::sleep(Duration::from_millis(100));
    }
}

fn base_name(song: &Song) -> String {
    let raw = song.display_name.clone();
    raw.chars().map(|c| if c.is_alphanumeric() || c == '-' || c == '_' { c } else { '_' }).collect()
}

pub fn render(files: &[PathBuf], output: Option<&Path>, rate: u32, stems: bool, sound: &SoundArgs) -> Res {
    if files.is_empty() {
        return Err(tr("indica al menos un archivo .spc").into());
    }
    let settings = settings_from(sound)?;
    if settings.loop_mode == LoopMode::Infinite {
        return Err(tr("--infinite no tiene sentido al grabar; usa --loops N").into());
    }
    for f in files {
        let song = load_song(f)?;
        let a = Arc::new(analyze_with_progress(&song));
        let base = base_name(&song);
        let (dir, wav) = match output {
            Some(o) if files.len() == 1 && o.extension().is_some_and(|e| ["wav", "flac", "ogg"].iter().any(|ext| e.eq_ignore_ascii_case(ext))) => {
                (o.parent().map(|p| p.to_path_buf()).unwrap_or_else(|| PathBuf::from(".")), o.to_path_buf())
            }
            Some(o) => (o.to_path_buf(), o.join(format!("{base}.wav"))),
            None => (PathBuf::from("."), PathBuf::from(format!("{base}.wav"))),
        };
        std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
        if wav.extension().is_some_and(|e| !e.eq_ignore_ascii_case("wav")) {
            spcdeck_engine::export::compressed(&wav, &song, a.clone(), &settings, rate).map_err(|e| e.to_string())?;
        } else {
            export_wav(&wav, &song, Some(a.clone()), &settings, rate).map_err(|e| e.to_string())?;
        }
        println!("✓ {}", wav.display());
        if stems {
            for p in export_stems(&dir, &base, &song, Some(a.clone()), &settings, rate).map_err(|e| e.to_string())? {
                println!("✓ {}", p.display());
            }
        }
    }
    Ok(())
}

pub fn export(file: &Path, output: Option<&Path>, midi: bool, it: bool, samples: bool, loops: u32, transpose: i32, scores: (bool, bool)) -> Res {
    if !midi && !it && !samples && !scores.0 && !scores.1 {
        return Err(tr("elige --midi, --it, --samples, --musicxml o --pdf").into());
    }
    let song = load_song(file)?;
    let a = analyze_with_progress(&song);
    let dir = output.map(|p| p.to_path_buf()).unwrap_or_else(|| PathBuf::from("."));
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    let base = base_name(&song);
    for (on, ext) in [(scores.0, "musicxml"), (scores.1, "pdf")] {
        if on {
            let p = dir.join(format!("{base}.{ext}"));
            spcdeck_engine::spc_tools::score::save(&p, &song.title(), &a, transpose.clamp(-127, 127)).map_err(|e| e.to_string())?;
            println!("✓ {}", p.display());
        }
    }
    if midi {
        let p = dir.join(format!("{base}.mid"));
        export_midi_file(&p, &song, &a, loops, transpose).map_err(|e| e.to_string())?;
        let voices = (0..8u8).filter(|v| a.notes.iter().any(|n| n.voice == *v)).count();
        let count = spcdeck_engine::spc_tools::midi::unrolled_notes(&a, loops).len();
        println!("{}", trf!("✓ {}  ({voices} pistas, tempo {}, {count} notas)", p.display(), voices, format!("{:.0}", a.bpm.unwrap_or(120.0)), count));
    }
    if it {
        let p = dir.join(format!("{base}.it"));
        let info = spcdeck_engine::export::export_it_file(&p, &song, &a).map_err(|e| e.to_string())?;
        let jump = match info.loop_order {
            Some(o) => trf!(", vuelve al orden {o} para el bucle", o),
            None => String::new(),
        };
        println!("{}", trf!("✓ {}  ({} instrumentos, {} patrones, {} notas, tempo {}{jump})", p.display(), info.instruments, info.patterns, info.notes, info.tempo, jump));
    }
    if samples {
        let sdir = dir.join(format!("{base}_samples"));
        let list = export_samples(&sdir, &song, Some(&a)).map_err(|e| e.to_string())?;
        println!("{}", trf!("✓ {}  ({} samples)", sdir.display(), list.len()));
    }
    Ok(())
}

pub fn info(file: &Path, show_notes: bool) -> Res {
    let song = load_song(file)?;
    let t = &song.spc.tags;
    let field = |k: &str, v: &str| {
        if !v.is_empty() {
            println!("{k:<14} {v}");
        }
    };
    field(tr("Título"), &t.title);
    field(tr("Juego"), &t.game);
    field(tr("Artista"), &t.artist);
    field(tr("Dump"), &t.dumper);
    field(tr("Fecha"), &t.date);
    field(tr("Comentario"), &t.comments);
    field(tr("Título OST"), &t.official_title);
    field(tr("Editora"), &t.publisher);
    if let Some((play, fade)) = song.spc.tagged_length() {
        println!("{}", trf!("{} {play} s + fundido {fade} s", format!("{:<14}", tr("Duración ID666")), play = format!("{:.0}", play), fade = format!("{:.1}", fade)));
    }
    let a = analyze_with_progress(&song);
    match a.song_loop {
        Some(l) => println!("{}", trf!("{} intro {}  ·  bucle {}", format!("{:<14}", tr("Bucle")), format_time(l.start), format_time(l.length))),
        None => match a.end {
            Some(e) => println!("{}", trf!("{} sin bucle, termina en {}", format!("{:<14}", tr("Bucle")), format_time(e))),
            None => println!("{}", trf!("{} no detectado en {}", format!("{:<14}", tr("Bucle")), format_time(a.analyzed))),
        },
    }
    if let Some(b) = a.bpm {
        println!("{:<14} ~{b:.0} BPM", tr("Tempo"));
    }
    let voices: Vec<String> = (0..8u8).filter(|v| a.notes.iter().any(|n| n.voice == *v)).map(|v| (v + 1).to_string()).collect();
    println!("{:<14} {}", tr("Canales usados"), voices.join(" "));
    println!("{}", tr("\nSamples:"));
    println!("{}", tr("  SRC  nota raíz ($1000)  Hz        bucle  tipo        instrumento (estimado)"));
    for s in a.samples.values() {
        let (root, hz) = match s.base_hz {
            Some(hz) => (note_name(hz_to_midi(hz).round() as i32, Notation::English), format!("{hz:8.1}")),
            None => ("—".into(), "       —".into()),
        };
        println!(
            "  {:02X}   {:<18} {}  {:<5}  {:<10}  {}",
            s.srcn,
            root,
            hz,
            if s.looped { tr("sí") } else { tr("no") },
            if s.percussive { tr("percusión") } else { tr("melódico") },
            s.instrument.map(|g| format!("{} ({:.0}%)", g.label(), g.confidence * 100.0)).unwrap_or_else(|| "—".into())
        );
    }
    if show_notes {
        println!();
        for v in 0..8u8 {
            let names: Vec<String> = a
                .notes
                .iter()
                .filter(|n| n.voice == v)
                .take(16)
                .map(|n| if a.is_percussive(n) { "✕".to_string() } else { note_name(a.note_number(n), Notation::Latin) })
                .collect();
            if !names.is_empty() {
                println!("{}", trf!("Canal {}: {}", v + 1, names.join(" ")));
            }
        }
    }
    Ok(())
}

fn parse_hex(s: &str) -> Result<u32, String> {
    u32::from_str_radix(s.trim_start_matches("0x").trim_start_matches('$'), 16).map_err(|_| trf!("valor hexadecimal inválido: {s}", s))
}

fn print_state(apu: &Apu) {
    let c = apu.cpu;
    let flags: String = "NVPBHIZC".chars().enumerate().map(|(i, f)| if c.psw & (0x80 >> i) != 0 { f } else { '.' }).collect();
    let bytes: Vec<String> = (0..4).map(|i| format!("{:02X}", apu.peek(c.pc.wrapping_add(i)))).collect();
    println!("{}", trf!("PC={}  A={} X={} Y={} SP={}  {flags}   [{}]  ciclos {}", format!("{:04X}", c.pc), format!("{:02X}", c.a), format!("{:02X}", c.x), format!("{:02X}", c.y), format!("{:02X}", c.sp), flags, bytes.join(" "), apu.cycles));
}

pub fn debug(file: &Path, breakpoint: Option<String>, cheats: &[String], ports: &[String], trace: usize, seconds: f64) -> Res {
    let song = load_song(file)?;
    let mut apu = Apu::from_spc(&song.spc);
    if let Some(b) = breakpoint {
        apu.breakpoint = Some(parse_hex(&b)? as u16);
    }
    for c in cheats {
        let (r, v) = c.split_once('=').ok_or(tr("formato del truco: REG=VAL"))?;
        apu.dsp_cheats.push((parse_hex(r)? as u8, parse_hex(v)? as u8));
        apu.dsp.write(parse_hex(r)? as u8, parse_hex(v)? as u8);
    }
    for p in ports {
        let (n, v) = p.split_once('=').ok_or(tr("formato del puerto: N=VAL"))?;
        let n = parse_hex(n)? as usize;
        if n > 3 {
            return Err(tr("los puertos van de 0 a 3").into());
        }
        apu.port_in[n] = parse_hex(v)? as u8;
    }
    print_state(&apu);
    for _ in 0..trace {
        let pc = apu.cpu.pc;
        let op = apu.peek(pc);
        apu.step();
        println!("  {pc:04X}: {op:02X}");
    }
    let total = (seconds * 32000.0) as u64;
    let mut n = 0;
    let stdin = std::io::stdin();
    while n < total {
        apu.run_sample();
        n += 1;
        if apu.break_hit {
            println!("{}", trf!("⏸ punto de ruptura en {}", format!("{:04X}", apu.cpu.pc)));
            print_state(&apu);
            loop {
                print!("{}", tr("(c)ontinuar  (s)iguiente  (r)egistros DSP  (q)salir > "));
                let _ = std::io::stdout().flush();
                let mut line = String::new();
                if stdin.read_line(&mut line).unwrap_or(0) == 0 {
                    return Ok(());
                }
                match line.trim() {
                    "s" => {
                        apu.step();
                        print_state(&apu);
                    }
                    "r" => {
                        for row in 0..8 {
                            let r: Vec<String> = (0..16).map(|c| format!("{:02X}", apu.dsp.regs[row * 16 + c])).collect();
                            println!("  {:X}0: {}", row, r.join(" "));
                        }
                    }
                    "q" => return Ok(()),
                    _ => {
                        // Step past the breakpoint before resuming.
                        apu.step();
                        apu.break_hit = false;
                        break;
                    }
                }
            }
        }
    }
    println!("{}", trf!("Fin tras {} s emulados.", format!("{:.1}", n as f64 / 32000.0)));
    print_state(&apu);
    let p = apu.port_out;
    println!("{}", trf!("Puertos de salida: {} {} {} {}", format!("{:02X}", p[0]), format!("{:02X}", p[1]), format!("{:02X}", p[2]), format!("{:02X}", p[3])));
    Ok(())
}

pub fn demo(output: &Path) -> Res {
    std::fs::write(output, spcdeck_engine::spc_core::demo::demo_spc_bytes()).map_err(|e| e.to_string())?;
    println!("✓ {}", output.display());
    Ok(())
}

pub struct TagChanges {
    pub title: Option<String>,
    pub game: Option<String>,
    pub artist: Option<String>,
    pub dumper: Option<String>,
    pub comment: Option<String>,
    pub date: Option<String>,
    pub seconds: Option<u32>,
    pub fade: Option<u32>,
    pub detect_loop: bool,
}

pub fn tags(file: &Path, output: Option<&Path>, c: TagChanges) -> Res {
    let data = std::fs::read(file).map_err(|e| format!("{}: {e}", file.display()))?;
    let spc = SpcFile::parse(&data).map_err(|e| e.to_string())?;
    let mut t = spc.tags.clone();
    let mut changed = false;
    for (field, v) in [
        (&mut t.title, c.title),
        (&mut t.game, c.game),
        (&mut t.artist, c.artist),
        (&mut t.dumper, c.dumper),
        (&mut t.comments, c.comment),
        (&mut t.date, c.date),
    ] {
        if let Some(v) = v {
            *field = v;
            changed = true;
        }
    }
    if let Some(s) = c.seconds {
        t.play_seconds = Some(s);
        changed = true;
    }
    if let Some(f) = c.fade {
        t.fade_ms = Some(f);
        changed = true;
    }
    if c.detect_loop {
        let a = analyze(&spc, &AnalysisOptions::default());
        match a.song_loop {
            Some(l) => {
                let tps = spcdeck_engine::spc_core::spc_file::XID6_TICKS_PER_SECOND as u64;
                t.intro_ticks = Some((l.start * tps / 32000) as u32);
                t.loop_ticks = Some((l.length * tps / 32000) as u32);
                t.loop_count = Some(2);
                t.play_seconds = Some(((l.start + 2 * l.length) as f64 / 32000.0).ceil() as u32);
                t.fade_ms.get_or_insert(10_000);
                changed = true;
            }
            None => return Err(tr("no se detectó un bucle en esta canción").into()),
        }
    }
    if !changed {
        let show = |k: &str, v: String| println!("{k:<12} {v}");
        show(tr("Título"), t.title.clone());
        show(tr("Juego"), t.game.clone());
        show(tr("Artista"), t.artist.clone());
        show(tr("Dump"), t.dumper.clone());
        show(tr("Comentario"), t.comments.clone());
        show(tr("Fecha"), t.date.clone());
        show(tr("Segundos"), t.play_seconds.map(|v| v.to_string()).unwrap_or_default());
        show(tr("Fundido ms"), t.fade_ms.map(|v| v.to_string()).unwrap_or_default());
        return Ok(());
    }
    let out = SpcFile::rewrite_tags(&data, &t).map_err(|e| e.to_string())?;
    let target = output.unwrap_or(file);
    let tmp = target.with_extension("spc.tmp");
    std::fs::write(&tmp, out).map_err(|e| e.to_string())?;
    std::fs::rename(&tmp, target).map_err(|e| e.to_string())?;
    println!("✓ {}", target.display());
    Ok(())
}

pub fn edit(cmd: crate::EditCmd) -> Res {
    use crate::EditCmd;
    use spcdeck_engine::spc_tools::{arrange, edit, wav};
    let load = |f: &Path| -> Result<SpcFile, String> { load_song(f).map(|s| s.spc.clone()) };
    let save = |o: &Path, spc: &SpcFile| -> Res {
        std::fs::write(o, spc.to_bytes()).map_err(|e| e.to_string())?;
        println!("✓ {}", o.display());
        Ok(())
    };
    match cmd {
        EditCmd::ReplaceSample { file, srcn, wav: w, output } => {
            let spc = load(&file)?;
            let srcn = u8::from_str_radix(srcn.trim_start_matches("0x").trim_start_matches('$'), 16).map_err(|_| tr("SRC inválido (hex, p. ej. 03)"))?;
            let data = std::fs::read(&w).map_err(|e| format!("{}: {e}", w.display()))?;
            let wd = wav::read_wav(&data)?;
            let a = analyze_with_progress(&Song { path: None, display_name: String::new(), spc: spc.clone() });
            let base = a.samples.get(&srcn).filter(|s| !s.percussive).and_then(|s| s.base_hz);
            let r = edit::replace_sample(&spc, srcn, &wd, base)?;
            if let Some(hz) = r.wav_hz {
                println!("{}", trf!("Nota del WAV: {} ({hz} Hz)", note_name((hz_to_midi(hz)).round() as i32, Notation::Latin), hz = format!("{:.1}", hz)));
            }
            if r.trimmed {
                println!("{}", tr("Aviso: el WAV se recortó para que quepa en la memoria"));
            }
            save(&output, &r.spc)
        }
        EditCmd::Trim { file, from, output } => {
            let spc = load(&file)?;
            let mut apu = Apu::from_spc(&spc);
            apu.dsp.fast = true;
            for _ in 0..(from * 32000.0) as u64 {
                apu.run_sample();
            }
            let mut tags = spc.tags.clone();
            tags.play_seconds = tags.play_seconds.map(|s| s.saturating_sub(from as u32).max(1));
            tags.intro_ticks = None;
            tags.loop_ticks = None;
            save(&output, &apu.to_spc(tags))
        }
        EditCmd::Rebuild { file, drop, transpose, output } => {
            let spc = load(&file)?;
            let a = analyze_with_progress(&Song { path: None, display_name: String::new(), spc: spc.clone() });
            let mut arr = arrange::Arrangement::from_analysis(&spc, &a);
            arr.notes.retain(|n| !drop.contains(&(n.voice + 1)));
            if transpose != 0 {
                let r = 2f64.powf(transpose as f64 / 12.0);
                for n in arr.notes.iter_mut().filter(|n| !n.noise) {
                    n.pitch = ((n.pitch as f64 * r).round() as u16).clamp(1, 0x3FFF);
                }
            }
            let out = arrange::build_spc(&spc, &arr)?;
            println!("{}", trf!("{} notas", arr.notes.len()));
            save(&output, &out)
        }
    }
}

pub fn daw(file: &Path, output: Option<&Path>, rate: u32, pcm24: bool, loops: u32) -> Res {
    use spcdeck_engine::daw::{export_daw, DawOptions};
    use spcdeck_engine::spc_tools::wav::StudioFormat;
    let song = load_song(file)?;
    let a = Arc::new(analyze_with_progress(&song));
    let root = output.map(|p| p.to_path_buf()).unwrap_or_else(|| PathBuf::from("."));
    let dir = root.join(format!("{} (DAW)", base_name(&song)));
    let format = if pcm24 { StudioFormat::Pcm24 } else { StudioFormat::Float32 };
    eprint!("{}", tr("Generando pistas, MIDI e instrumentos… "));
    let _ = std::io::stderr().flush();
    let t = std::time::Instant::now();
    let r = export_daw(&dir, &song, &a, &DawOptions { rate, format, loops }, &std::sync::atomic::AtomicBool::new(false))
        .map_err(|e| e.to_string())?;
    eprintln!("{}", trf!("listo en {} s.", format!("{:.1}", t.elapsed().as_secs_f64())));
    println!("{}", trf!("✓ {}  ({} pistas de audio, {} instrumentos, {} s; redondeo máximo {} pasos de 16 bits; {} muestras recortadas por el chip en la mezcla original)", r.dir.display(), r.stems, r.instruments, format!("{:.1}", r.seconds), format!("{:.0}", r.sum_error), r.clipped));
    Ok(())
}
