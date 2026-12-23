//! Interactive terminal interface.

use spcdeck_i18n::{tr, trf};
mod draw;
mod learn;

use crossterm::event::{self, Event, KeyCode, KeyEventKind, KeyModifiers};
use ratatui::style::Color;
use spcdeck_engine::export::{export_midi_file, export_samples, export_stems, export_wav};
use spcdeck_engine::spc_core::demo::demo_spc_bytes;
use spcdeck_engine::spc_tools::{analyze, AnalysisOptions, Notation};
use spcdeck_engine::{Config, Engine, LoopMode};
use std::path::PathBuf;
use std::sync::mpsc::{channel, Receiver};
use std::sync::Arc;
use std::time::{Duration, Instant};

pub const CH_COLORS: [Color; 8] = [
    Color::Rgb(255, 93, 93),
    Color::Rgb(255, 165, 61),
    Color::Rgb(181, 229, 59),
    Color::Rgb(61, 220, 132),
    Color::Rgb(51, 209, 240),
    Color::Rgb(76, 141, 255),
    Color::Rgb(155, 123, 255),
    Color::Rgb(255, 106, 213),
];

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum View {
    Channels,
    Roll,
    Learn,
    Registers,
}

impl View {
    fn next(self) -> Self {
        match self {
            View::Channels => View::Roll,
            View::Roll => View::Learn,
            View::Learn => View::Registers,
            View::Registers => View::Channels,
        }
    }
    pub fn title(self) -> &'static str {
        match self {
            View::Channels => tr("Canales"),
            View::Roll => tr("Rollo de piano"),
            View::Learn => tr("Aprender"),
            View::Registers => tr("Registros"),
        }
    }
}

pub struct ExportDialog {
    pub cursor: usize,
    pub wav: bool,
    pub stems: bool,
    pub midi: bool,
    pub it: bool,
    pub samples: bool,
    pub loops: u32,
    pub rate: u32,
    pub dir: PathBuf,
}

pub enum Overlay {
    None,
    Help,
    Export(ExportDialog),
}

pub struct App {
    pub engine: Engine,
    pub cfg: Config,
    pub notation: Notation,
    pub view: View,
    pub cursor: usize,
    /// Learning view: one channel, or all pitched channels.
    pub focus: Option<u8>,
    pub overlay: Overlay,
    /// Seconds visible in the piano roll.
    pub roll_secs: f64,
    pub message: Option<(String, Instant)>,
    export_rx: Option<Receiver<String>>,
    quit: bool,
    pub practice: spcdeck_engine::practice::Practice,
    #[cfg(feature = "midi")]
    pub midi: spcdeck_engine::midi_in::MidiKeyboard,
}

impl App {
    pub fn flash(&mut self, msg: impl Into<String>) {
        self.message = Some((msg.into(), Instant::now()));
    }

    /// Voice practised: the chosen channel or the melody.
    pub fn practice_voices(&self) -> Vec<u8> {
        if let Some(v) = self.focus {
            return vec![v];
        }
        let a = self.engine.analysis.clone().or_else(|| self.engine.timeline.clone());
        a.and_then(|a| learn::melody_voice(&a)).map(|v| vec![v]).unwrap_or_default()
    }

    /// MIDI keyboard and practice, once per loop.
    fn practice_step(&mut self) {
        #[cfg(feature = "midi")]
        if self.view == View::Learn || self.practice.mode != spcdeck_engine::practice::PracticeMode::Off {
            for k in self.midi.poll() {
                if k.down {
                    self.practice.note_on(k.key);
                } else {
                    self.practice.note_off(k.key);
                }
            }
        }
        let voices = self.practice_voices();
        self.practice.drive(&mut self.engine, &voices);
    }

    fn play_cursor(&mut self) {
        if let Err(e) = self.engine.play_index(self.cursor) {
            self.flash(trf!("No se pudo abrir: {e}", e));
        }
    }

    fn export_dir_for_current(&self) -> PathBuf {
        let base = self.cfg.export_dir.clone().or_else(dirs_music).unwrap_or_else(|| PathBuf::from("."));
        let game = self.engine.song.as_ref().map(|s| s.spc.tags.game.clone()).unwrap_or_default();
        let folder = if game.is_empty() { "spcdeck".to_string() } else { sanitize(&game) };
        base.join("spcdeck").join(folder)
    }

    fn start_export(&mut self, d: &ExportDialog) {
        let Some(song) = self.engine.song.clone() else {
            self.flash(tr("No hay canción cargada"));
            return;
        };
        let analysis = self.engine.analysis.clone().filter(|a| a.complete);
        let mut settings = self.engine.settings.clone();
        settings.loop_mode = LoopMode::Count(d.loops.max(1));
        settings.ab = None;
        let (wav, stems, midi, it, samples, rate, dir) = (d.wav, d.stems, d.midi, d.it, d.samples, d.rate, d.dir.clone());
        let (tx, rx) = channel();
        self.export_rx = Some(rx);
        let loops = d.loops;
        std::thread::spawn(move || {
            let a = analysis.unwrap_or_else(|| Arc::new(analyze(&song.spc, &AnalysisOptions::default())));
            let base = sanitize(&song.display_name);
            let mut done = Vec::new();
            let mut fail = None;
            if let Err(e) = std::fs::create_dir_all(&dir) {
                let _ = tx.send(trf!("Error: {e}", e));
                return;
            }
            if wav {
                match export_wav(&dir.join(format!("{base}.wav")), &song, Some(a.clone()), &settings, rate) {
                    Ok(_) => done.push("WAV"),
                    Err(e) => fail = Some(e.to_string()),
                }
            }
            if stems {
                match export_stems(&dir, &base, &song, Some(a.clone()), &settings, rate) {
                    Ok(_) => done.push(tr("pistas")),
                    Err(e) => fail = Some(e.to_string()),
                }
            }
            if midi {
                match export_midi_file(&dir.join(format!("{base}.mid")), &song, &a, loops, settings.pitch_semitones) {
                    Ok(_) => done.push("MIDI"),
                    Err(e) => fail = Some(e.to_string()),
                }
            }
            if it {
                match spcdeck_engine::export::export_it_file(&dir.join(format!("{base}.it")), &song, &a) {
                    Ok(_) => done.push(tr("tracker .it")),
                    Err(e) => fail = Some(e.to_string()),
                }
            }
            if samples {
                match export_samples(&dir.join(format!("{base}_samples")), &song, Some(&a)) {
                    Ok(_) => done.push(tr("samples")),
                    Err(e) => fail = Some(e.to_string()),
                }
            }
            let msg = match fail {
                Some(e) => trf!("Error al exportar: {e}", e),
                None => trf!("Exportado ({}) en {}", done.join(", "), dir.display()),
            };
            let _ = tx.send(msg);
        });
        self.flash(tr("Exportando…"));
    }

    fn handle_export_key(&mut self, code: KeyCode) {
        let Overlay::Export(d) = &mut self.overlay else { return };
        const ROWS: usize = 8;
        match code {
            KeyCode::Esc => self.overlay = Overlay::None,
            KeyCode::Up => d.cursor = (d.cursor + ROWS - 1) % ROWS,
            KeyCode::Down | KeyCode::Tab => d.cursor = (d.cursor + 1) % ROWS,
            KeyCode::Char(' ') => match d.cursor {
                0 => d.wav = !d.wav,
                1 => d.stems = !d.stems,
                2 => d.midi = !d.midi,
                3 => d.it = !d.it,
                4 => d.samples = !d.samples,
                _ => {}
            },
            KeyCode::Left | KeyCode::Right => {
                let up = code == KeyCode::Right;
                match d.cursor {
                    5 => d.loops = if up { (d.loops + 1).min(99) } else { d.loops.saturating_sub(1).max(1) },
                    6 => {
                        const RATES: [u32; 4] = [32000, 44100, 48000, 96000];
                        let i = RATES.iter().position(|&r| r == d.rate).unwrap_or(2);
                        d.rate = RATES[if up { (i + 1) % 4 } else { (i + 3) % 4 }];
                    }
                    _ => {}
                }
            }
            KeyCode::Enter => {
                if let Overlay::Export(d) = std::mem::replace(&mut self.overlay, Overlay::None) {
                    self.start_export(&d);
                }
            }
            _ => {}
        }
    }

    fn handle_key(&mut self, code: KeyCode, mods: KeyModifiers) {
        if matches!(self.overlay, Overlay::Export(_)) {
            self.handle_export_key(code);
            return;
        }
        if matches!(self.overlay, Overlay::Help) {
            self.overlay = Overlay::None;
            return;
        }
        let e = &mut self.engine;
        match code {
            KeyCode::Char('q') | KeyCode::Esc => self.quit = true,
            KeyCode::Char('c') if mods.contains(KeyModifiers::CONTROL) => self.quit = true,
            KeyCode::Char(' ') if self.practice.waiting() => self.practice.skip(),
            KeyCode::Char(' ') => e.toggle_pause(),
            KeyCode::Char('k') => {
                let m = self.practice.mode.next();
                self.practice.set_mode(m);
                if m != spcdeck_engine::practice::PracticeMode::Off {
                    self.view = View::Learn;
                }
                self.flash(trf!("Práctica: {}", m.name()));
            }
            KeyCode::Char('o') => {
                self.practice.ignore_octave = !self.practice.ignore_octave;
                self.flash(if self.practice.ignore_octave { tr("Práctica: vale cualquier octava") } else { tr("Práctica: octava exacta") });
            }
            KeyCode::Char('K') => {
                self.practice.play_myself = !self.practice.play_myself;
                self.flash(if self.practice.play_myself {
                    tr("Práctica: la voz que tocas se silencia")
                } else {
                    tr("Práctica: la voz que tocas también suena")
                });
            }
            KeyCode::Left => e.seek_by_seconds(-5.0),
            KeyCode::Right => e.seek_by_seconds(5.0),
            KeyCode::Up => self.cursor = self.cursor.saturating_sub(1),
            KeyCode::Down => self.cursor = (self.cursor + 1).min(e.playlist.items.len().saturating_sub(1)),
            KeyCode::Enter => self.play_cursor(),
            KeyCode::Char('n') => e.next(),
            KeyCode::Char('p') => e.prev(),
            KeyCode::Char('s') => e.stop(),
            KeyCode::Tab => self.view = self.view.next(),
            KeyCode::Char(c @ '1'..='8') => {
                let v = c as u8 - b'1';
                e.update_settings(|s| {
                    s.solo = None;
                    s.mute_mask ^= 1 << v;
                });
            }
            KeyCode::F(n @ 1..=8) => {
                let v = n - 1;
                e.update_settings(|s| s.solo = if s.solo == Some(v) { None } else { Some(v) });
            }
            KeyCode::Char('0') => e.update_settings(|s| {
                s.solo = None;
                s.mute_mask = 0;
            }),
            KeyCode::Char('i') => e.update_settings(|s| s.interpolation = s.interpolation.next()),
            KeyCode::Char('+') => e.update_settings(|s| s.pitch_semitones = (s.pitch_semitones + 1).min(6)),
            KeyCode::Char('-') => e.update_settings(|s| s.pitch_semitones = (s.pitch_semitones - 1).max(-6)),
            KeyCode::Char(']') => e.update_settings(|s| s.speed = (s.speed + 0.05).min(8.0)),
            KeyCode::Char('[') => e.update_settings(|s| s.speed = (s.speed - 0.05).max(0.05)),
            KeyCode::Char('}') => e.update_settings(|s| s.tempo = (s.tempo + 0.05).min(2.0)),
            KeyCode::Char('{') => e.update_settings(|s| s.tempo = (s.tempo - 0.05).max(0.25)),
            // Volume moves in perceptual 5 % steps (gain = level³, 100 % = normal).
            KeyCode::Char('v') => e.update_settings(|s| s.volume = (s.volume.clamp(0.0, 1.0).cbrt() - 0.05).max(0.0).powi(3)),
            KeyCode::Char('V') => e.update_settings(|s| s.volume = (s.volume.clamp(0.0, 1.0).cbrt() + 0.05).min(1.0).powi(3)),
            KeyCode::Char('l') => e.update_settings(|s| {
                s.loop_mode = match s.loop_mode {
                    LoopMode::Count(n) => LoopMode::Count((n + 1).min(99)),
                    _ => LoopMode::Count(1),
                }
            }),
            KeyCode::Char('L') => e.update_settings(|s| {
                s.loop_mode = match s.loop_mode {
                    LoopMode::Count(n) => LoopMode::Count(n.saturating_sub(1).max(1)),
                    _ => LoopMode::Count(1),
                }
            }),
            KeyCode::Char('b') => e.update_settings(|s| {
                s.loop_mode = if s.loop_mode == LoopMode::Infinite { LoopMode::Count(2) } else { LoopMode::Infinite };
            }),
            KeyCode::Char('a') => {
                let pos = e.vis().song_pos;
                e.update_settings(|s| {
                    s.ab = match s.ab {
                        None => Some((pos, u64::MAX)),
                        Some((a, b)) if b == u64::MAX && pos > a => Some((a, pos)),
                        _ => Some((pos, u64::MAX)),
                    }
                });
            }
            KeyCode::Char('x') => e.update_settings(|s| s.ab = None),
            KeyCode::Char('r') => {
                e.playlist.repeat = e.playlist.repeat.next();
                let m = e.playlist.repeat.name();
                self.flash(trf!("Lista: {m}", m));
            }
            KeyCode::Char('S') => {
                let on = !e.playlist.shuffle;
                e.playlist.set_shuffle(on);
                self.flash(if on { tr("Aleatorio activado") } else { tr("Aleatorio desactivado") });
            }
            KeyCode::Char('N') => self.notation = self.notation.toggle(),
            KeyCode::Char('z') => self.roll_secs = (self.roll_secs / 1.25).max(1.5),
            KeyCode::Char('Z') => self.roll_secs = (self.roll_secs * 1.25).min(40.0),
            KeyCode::Char(',') => {
                self.focus = match self.focus {
                    None => Some(7),
                    Some(0) => None,
                    Some(v) => Some(v - 1),
                }
            }
            KeyCode::Char('.') => {
                self.focus = match self.focus {
                    None => Some(0),
                    Some(7) => None,
                    Some(v) => Some(v + 1),
                }
            }
            KeyCode::Char('H') => {
                e.update_settings(|s| s.reset_to_hardware());
                self.flash(tr("Valores de SNES real"));
            }
            KeyCode::Char('B') => e.update_settings(|s| s.bass_boost = !s.bass_boost),
            KeyCode::Char('P') => e.update_settings(|s| s.lowpass = !s.lowpass),
            KeyCode::Char('R') => e.update_settings(|s| s.reverse_stereo = !s.reverse_stereo),
            KeyCode::Char('E') => e.update_settings(|s| s.dsp_options.disable_echo = !s.dsp_options.disable_echo),
            KeyCode::Char('F') => e.update_settings(|s| s.dsp_options.disable_fir = !s.dsp_options.disable_fir),
            KeyCode::Char('U') => e.update_settings(|s| s.dsp_options.disable_surround = !s.dsp_options.disable_surround),
            KeyCode::Char('M') => e.update_settings(|s| s.dsp_options.disable_pmod = !s.dsp_options.disable_pmod),
            KeyCode::Char('Y') => e.update_settings(|s| s.dsp_options.disable_noise = !s.dsp_options.disable_noise),
            KeyCode::Char('X') => e.update_settings(|s| s.dsp_options.disable_envelope = !s.dsp_options.disable_envelope),
            KeyCode::Char('e') => {
                let dir = self.export_dir_for_current();
                let loops = match self.engine.settings.loop_mode {
                    LoopMode::Count(n) => n,
                    _ => 2,
                };
                self.overlay = Overlay::Export(ExportDialog {
                    cursor: 0,
                    wav: true,
                    stems: false,
                    midi: true,
                    it: false,
                    samples: false,
                    loops,
                    rate: 48000,
                    dir,
                });
            }
            KeyCode::Char('?') | KeyCode::Char('h') => self.overlay = Overlay::Help,
            _ => {}
        }
    }
}

fn sanitize(s: &str) -> String {
    let t: String = s.chars().map(|c| if c.is_alphanumeric() || c == '-' || c == '_' || c == ' ' { c } else { '_' }).collect();
    t.trim().replace(' ', "_")
}

fn dirs_music() -> Option<PathBuf> {
    std::env::var_os("XDG_MUSIC_DIR").map(PathBuf::from).or_else(|| {
        std::env::var_os("HOME").map(|h| {
            let es = PathBuf::from(&h).join("Música");
            if es.exists() {
                es
            } else {
                PathBuf::from(h).join("Music")
            }
        })
    })
}

pub fn build_app(files: Vec<PathBuf>, audio: bool) -> App {
    let cfg = Config::load();
    let mut engine = Engine::new(audio);
    cfg.apply(&mut engine.settings);
    engine.playlist.repeat = spcdeck_engine::Repeat::from_key(&cfg.repeat);
    engine.playlist.shuffle = cfg.shuffle;
    for f in &files {
        engine.add_path(f);
    }
    let snapshot = std::env::var("SPCDECK_SNAPSHOT").is_ok();
    let restored = files.is_empty() && !snapshot && engine.restore_session();
    engine.session_enabled = !snapshot;
    if engine.playlist.items.is_empty() {
        engine.playlist.add_memory(tr("Demo (incluida)"), demo_spc_bytes());
    }
    let mut app = App {
        engine,
        notation: cfg.notation(),
        cfg,
        view: View::Channels,
        cursor: 0,
        focus: None,
        overlay: Overlay::None,
        roll_secs: 12.0,
        message: None,
        export_rx: None,
        quit: false,
        practice: Default::default(),
        #[cfg(feature = "midi")]
        midi: Default::default(),
    };
    if let Some(err) = app.engine.audio_error.clone() {
        app.flash(trf!("Sin audio: {err}", err));
    }
    if restored {
        app.cursor = app.engine.playlist.current.unwrap_or(0);
        app.flash(trf!("Sesión restaurada: {} canciones · espacio para continuar", app.engine.playlist.items.len()));
    } else {
        app.play_cursor();
    }
    app
}

pub fn run(files: Vec<PathBuf>, audio: bool) -> Result<(), String> {
    // Hidden helper for documentation screenshots: render one frame as text.
    if let Ok(spec) = std::env::var("SPCDECK_SNAPSHOT") {
        return snapshot(files, &spec);
    }
    let mut app = build_app(files, audio);
    #[cfg(feature = "mpris")]
    let mut media = spcdeck_engine::media::MediaKeys::new();
    let mut terminal = ratatui::init();
    let res = (|| -> std::io::Result<()> {
        while !app.quit {
            app.engine.tick();
            app.practice_step();
            #[cfg(feature = "mpris")]
            if let Some(m) = &mut media {
                if m.update(&mut app.engine) == Some(spcdeck_engine::media::MediaRequest::Quit) {
                    app.quit = true;
                }
            }
            // Read the tags around the list cursor first.
            app.engine.request_tags(app.cursor.saturating_sub(60)..app.cursor + 60);
            if let Some(rx) = &app.export_rx {
                if let Ok(msg) = rx.try_recv() {
                    app.export_rx = None;
                    app.flash(msg);
                }
            }
            terminal.draw(|f| draw::draw(f, &app))?;
            if event::poll(Duration::from_millis(33))? {
                if let Event::Key(k) = event::read()? {
                    if k.kind == KeyEventKind::Press {
                        app.handle_key(k.code, k.modifiers);
                    }
                }
            }
        }
        Ok(())
    })();
    ratatui::restore();
    app.engine.save_session();
    app.cfg.capture(&app.engine.settings, app.notation);
    app.cfg.repeat = app.engine.playlist.repeat.key().into();
    app.cfg.shuffle = app.engine.playlist.shuffle;
    app.cfg.save();
    res.map_err(|e| e.to_string())
}

/// `SPCDECK_SNAPSHOT="view:seconds:WxH:out.txt"` renders one frame without a terminal.
fn snapshot(files: Vec<PathBuf>, spec: &str) -> Result<(), String> {
    use ratatui::backend::TestBackend;
    let parts: Vec<&str> = spec.split(':').collect();
    let view = match parts.first().copied().unwrap_or("channels") {
        "roll" => View::Roll,
        "learn" => View::Learn,
        "regs" => View::Registers,
        _ => View::Channels,
    };
    let secs: f64 = parts.get(1).and_then(|s| s.parse().ok()).unwrap_or(5.0);
    let (w, h) = parts.get(2).and_then(|s| s.split_once('x')).map(|(a, b)| (a.parse().unwrap_or(140), b.parse().unwrap_or(46))).unwrap_or((140, 46));
    let out = parts.get(3).copied().unwrap_or("snapshot.txt");
    let mut app = build_app(files, false);
    app.view = view;
    if parts.get(4) == Some(&"export") {
        app.handle_key(KeyCode::Char('e'), KeyModifiers::NONE);
    }
    if parts.get(4) == Some(&"focus0") {
        app.focus = Some(0);
    }
    // Let the analysis finish, then advance playback to the requested time.
    let t0 = Instant::now();
    while app.engine.analyzing && t0.elapsed() < Duration::from_secs(60) {
        app.engine.tick();
        std::thread::sleep(Duration::from_millis(20));
    }
    app.engine.seek_to((secs * 32000.0) as u64);
    let rate = app.engine.output_rate;
    let cap = app.engine.with_player(|p| {
        let mut buf = vec![0f32; 2400 * 2];
        p.render(&mut buf, rate);
        p.capture()
    });
    if let (Some(v), Ok(mut g)) = (cap, app.engine.vis.lock()) {
        *g = v;
    }
    // Practice: play on until the song waits for a note.
    if parts.get(4) == Some(&"practice") {
        app.practice.set_mode(spcdeck_engine::practice::PracticeMode::Wait);
        for _ in 0..400 {
            let cap = app.engine.with_player(|p| {
                let mut buf = vec![0f32; 480 * 2];
                p.render(&mut buf, rate);
                p.capture()
            });
            if let (Some(v), Ok(mut g)) = (cap, app.engine.vis.lock()) {
                *g = v;
            }
            app.practice_step();
            if app.practice.waiting() {
                break;
            }
        }
        // A right and a wrong key, to show the colours.
        if let Some(&k) = app.practice.due().first() {
            app.practice.note_on(k + 2);
            app.practice_step();
        }
    }
    let mut term = ratatui::Terminal::new(TestBackend::new(w, h)).map_err(|e| e.to_string())?;
    term.draw(|f| draw::draw(f, &app)).map_err(|e| e.to_string())?;
    let buf = term.backend().buffer().clone();
    std::fs::write(out, draw::buffer_to_html(&buf)).map_err(|e| e.to_string())?;
    Ok(())
}
