//! Application state, layout and input handling.

use spcdeck_i18n::{tr, trf};
use crate::theme::*;
use crate::views;
use crate::widgets::{caption, chip, chip_tip, seek_bar};
use eframe::egui::{self, pos2, vec2, Align2, Color32, FontId, Key, RichText, Sense, Stroke};
use spcdeck_engine::export::{export_midi_file, export_samples, export_stems, export_wav};
use spcdeck_engine::spc_core::demo::demo_spc_bytes;
use spcdeck_engine::spc_core::Interpolation;
use spcdeck_engine::spc_tools::{analyze, AnalysisOptions, Notation};
use spcdeck_engine::{format_time, Config, Engine, LoopMode, Repeat};
use std::path::PathBuf;
use std::sync::mpsc::{channel, Receiver};
use std::sync::Arc;
use std::time::{Duration, Instant};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Tab {
    Keys,
    Roll,
    Learn,
    Registers,
    Mixer,
    Editor,
}

pub struct ExportChoice {
    pub wav: bool,
    pub flac: bool,
    pub ogg: bool,
    pub xml: bool,
    pub pdf: bool,
    pub stems: bool,
    pub midi: bool,
    pub it: bool,
    pub samples: bool,
    pub rate: u32,
    /// "Paquete para DAW": stems, echo, MIDI, SoundFont/SFZ and a guide.
    pub daw: bool,
    pub daw_pcm24: bool,
}

pub struct DeckApp {
    pub work: crate::workbench::Workbench,
    /// Held while a frame is drawn; ticked by a helper thread in between.
    pub engine: crate::engine_slot::EngineSlot,
    pub cfg: Config,
    pub notation: Notation,
    pub tab: Tab,
    pub search: String,
    /// Learning view: one channel or all.
    pub focus: Option<u8>,
    pub export: ExportChoice,
    export_rx: Option<Receiver<String>>,
    pub toast: Option<(String, Instant)>,
    /// Piano roll zoom: seconds visible, rows visible (None = fit), centre note.
    pub tag_form: Option<crate::tags::TagForm>,
    /// (search text, list length, tags pending, generation) → matching rows.
    search_cache: ((String, usize, usize, u64), Arc<Vec<usize>>),
    /// "\u{f2ed}  Vaciar" was pressed: ask before emptying the list.
    confirm_clear: bool,
    /// "Corregir": the tag repair window, while open.
    pub repair: Option<crate::repair_ui::Stage>,
    pub editor: Option<crate::editor::Editor>,
    pub roll_secs: f32,
    pub roll_rows: Option<i32>,
    pub roll_center: Option<f32>,
    screenshot: Option<(String, u32)>,
    /// Volume to restore when un-muting.
    muted_volume: Option<f64>,
    #[cfg(feature = "mpris")]
    media: crate::engine_slot::SharedMedia,
    shot: Arc<std::sync::Mutex<Option<Arc<egui::ColorImage>>>>,
    frames: u64,
    pub practice: crate::practice_ui::PracticeUi,
    shot_requested: bool,
}

#[derive(Clone, Copy)]
enum Icon {
    Prev,
    Play,
    Pause,
    Next,
    Stop,
}

fn icon_button(ui: &mut egui::Ui, icon: Icon, big: bool, tip: &str) -> bool {
    let d = if big { 50.0 } else { 38.0 };
    let (rect, resp) = ui.allocate_exact_size(vec2(d, d), Sense::click());
    let p = ui.painter();
    let (bg, fg) = if big { (TEXT, BG) } else { (Color32::from_rgb(28, 30, 38), TEXT) };
    let bg = if resp.hovered() {
        if big {
            Color32::WHITE
        } else {
            Color32::from_rgb(40, 43, 54)
        }
    } else {
        bg
    };
    p.circle_filled(rect.center(), d / 2.0, bg);
    if !big {
        p.circle_stroke(rect.center(), d / 2.0 - 0.5, Stroke::new(1.0, Color32::from_rgb(44, 47, 58)));
    }
    let c = rect.center();
    let s = d * 0.16;
    match icon {
        Icon::Play => p.add(egui::Shape::convex_polygon(
            vec![pos2(c.x - s * 0.8, c.y - s * 1.3), pos2(c.x + s * 1.4, c.y), pos2(c.x - s * 0.8, c.y + s * 1.3)],
            fg,
            Stroke::NONE,
        )),
        Icon::Pause => {
            p.rect_filled(egui::Rect::from_center_size(pos2(c.x - s * 0.7, c.y), vec2(s * 0.8, s * 2.6)), 1.0, fg);
            p.rect_filled(egui::Rect::from_center_size(pos2(c.x + s * 0.7, c.y), vec2(s * 0.8, s * 2.6)), 1.0, fg)
        }
        Icon::Stop => p.rect_filled(egui::Rect::from_center_size(c, vec2(s * 2.0, s * 2.0)), 2.0, fg),
        Icon::Prev => {
            p.rect_filled(egui::Rect::from_center_size(pos2(c.x - s * 1.2, c.y), vec2(s * 0.45, s * 2.2)), 1.0, fg);
            p.add(egui::Shape::convex_polygon(
                vec![pos2(c.x + s * 1.1, c.y - s * 1.1), pos2(c.x + s * 1.1, c.y + s * 1.1), pos2(c.x - s * 0.9, c.y)],
                fg,
                Stroke::NONE,
            ))
        }
        Icon::Next => {
            p.rect_filled(egui::Rect::from_center_size(pos2(c.x + s * 1.2, c.y), vec2(s * 0.45, s * 2.2)), 1.0, fg);
            p.add(egui::Shape::convex_polygon(
                vec![pos2(c.x - s * 1.1, c.y - s * 1.1), pos2(c.x - s * 1.1, c.y + s * 1.1), pos2(c.x + s * 0.9, c.y)],
                fg,
                Stroke::NONE,
            ))
        }
    };
    resp.on_hover_text(tip).clicked()
}

/// Shuffle (`shuffle = true`) or repeat toggle, drawn like the usual player icons.
/// Active modes are blue with a dot underneath; repeat-one shows a small "1".
fn mode_button(ui: &mut egui::Ui, shuffle: bool, active: bool, one: bool, tip: &str) -> bool {
    let (rect, resp) = ui.allocate_exact_size(vec2(34.0, 38.0), Sense::click());
    let p = ui.painter();
    let col = if active {
        ACCENT
    } else if resp.hovered() {
        TEXT
    } else {
        MUTED
    };
    let c = rect.center() - vec2(0.0, 2.0);
    let st = Stroke::new(1.8, col);
    let arrow = |tip: egui::Pos2, dir: f32| {
        p.add(egui::Shape::convex_polygon(vec![tip, pos2(tip.x - 4.5 * dir, tip.y - 3.5), pos2(tip.x - 4.5 * dir, tip.y + 3.5)], col, Stroke::NONE));
    };
    if shuffle {
        p.line_segment([pos2(c.x - 9.0, c.y - 5.0), pos2(c.x + 6.0, c.y + 5.0)], st);
        p.line_segment([pos2(c.x - 9.0, c.y + 5.0), pos2(c.x + 6.0, c.y - 5.0)], st);
        arrow(pos2(c.x + 10.0, c.y - 5.0), 1.0);
        arrow(pos2(c.x + 10.0, c.y + 5.0), 1.0);
    } else {
        let r = egui::Rect::from_center_size(c, vec2(18.0, 11.0));
        p.line_segment([pos2(r.left() + 3.0, r.top()), pos2(r.right(), r.top())], st);
        p.line_segment([pos2(r.right(), r.top()), pos2(r.right(), r.bottom() - 2.0)], st);
        p.line_segment([pos2(r.right() - 3.0, r.bottom()), pos2(r.left(), r.bottom())], st);
        p.line_segment([pos2(r.left(), r.bottom()), pos2(r.left(), r.top() + 2.0)], st);
        arrow(pos2(r.left() + 7.0, r.top()), 1.0);
        arrow(pos2(r.right() - 7.0, r.bottom()), -1.0);
        if one {
            p.circle_filled(pos2(c.x + 9.0, c.y - 7.0), 5.5, ACCENT);
            p.text(pos2(c.x + 9.0, c.y - 7.0), Align2::CENTER_CENTER, "1", FontId::proportional(9.0), BG);
        }
    }
    if active {
        p.circle_filled(pos2(rect.center().x, rect.bottom() - 4.0), 2.0, ACCENT);
    }
    resp.on_hover_text(tip).clicked()
}

fn sanitize(s: &str) -> String {
    let t: String = s.chars().map(|c| if c.is_alphanumeric() || c == '-' || c == '_' || c == ' ' { c } else { '_' }).collect();
    t.trim().replace(' ', "_")
}

impl DeckApp {
    pub fn new(cc: &eframe::CreationContext<'_>, files: Vec<PathBuf>, audio: bool, screenshot: Option<String>) -> Self {
        Self::create(&cc.egui_ctx, files, audio, screenshot)
    }

    pub fn create(ctx: &egui::Context, mut files: Vec<PathBuf>, audio: bool, screenshot: Option<String>) -> Self {
        apply(ctx);
        let mut work = crate::workbench::Workbench::default();
        if screenshot.is_none() {
            work.projects.find_drafts();
            work.projects.loaded = files.iter().find(|p| p.extension().is_some_and(|e| e.eq_ignore_ascii_case("spcdeck"))).cloned();
            files.retain(|p| !p.extension().is_some_and(|e| e.eq_ignore_ascii_case("spcdeck")));
        }
        let cfg = Config::load();
        let mut engine = Engine::new(audio);
        cfg.apply(&mut engine.settings);
        if audio && (!cfg.device.is_empty() || cfg.buffer != 1024) {
            if let Err(e) = engine.choose_audio(&cfg.device, cfg.buffer) {
                engine.audio_error = Some(e);
            }
        }
        engine.playlist.repeat = Repeat::from_key(&cfg.repeat);
        engine.playlist.shuffle = cfg.shuffle;
        for f in &files {
            engine.add_path(f);
        }
        // No files given: pick up the list and position from last time.
        let restored = files.is_empty() && screenshot.is_none() && engine.restore_session();
        if screenshot.is_none() {
            engine.session_enabled = true;
        }
        if engine.playlist.items.is_empty() {
            engine.playlist.add_memory(tr("Demo (incluida)"), demo_spc_bytes());
        }
        let mut app = DeckApp {
            work,
            notation: cfg.notation(),
            engine: crate::engine_slot::EngineSlot::new(engine),
            cfg,
            tab: Tab::Keys,
            search: String::new(),
            focus: None,
            export: ExportChoice {
                wav: true,
                flac: false,
                ogg: false,
                xml: false,
                pdf: false,
                stems: false,
                midi: true,
                it: false,
                samples: false,
                rate: 48000,
                daw: false,
                daw_pcm24: false,
            },
            export_rx: None,
            toast: None,
            tag_form: None,
            confirm_clear: false,
            repair: None,
            search_cache: ((String::from("\u{0}"), 0, 0, 0), Arc::new(Vec::new())),
            editor: None,
            roll_secs: 12.0,
            roll_rows: None,
            roll_center: None,
            screenshot: None,
            muted_volume: None,
            #[cfg(feature = "mpris")]
            media: Arc::new(parking_lot::Mutex::new(if screenshot.is_some() { None } else { spcdeck_engine::media::MediaKeys::new() })),
            shot: Arc::new(std::sync::Mutex::new(None)),
            frames: 0,
            practice: Default::default(),
            shot_requested: false,
        };
        if let Some(err) = app.engine.audio_error.clone() {
            let status = if app.engine.has_audio() { tr("Se mantiene la salida predeterminada") } else { tr("Sin audio") };
            app.flash(format!("{status} · {err}"));
        }
        if let Some(spec) = screenshot {
            // tab:seconds:file
            let parts: Vec<&str> = spec.split(':').collect();
            app.tab = match parts.first().copied() {
                Some("mixer") => Tab::Mixer,
                Some("roll") => Tab::Roll,
                Some("learn") => Tab::Learn,
                Some("regs") => Tab::Registers,
                Some("editor") => Tab::Editor,
                _ => Tab::Keys,
            };
            let secs: f64 = parts.get(1).and_then(|s| s.parse().ok()).unwrap_or(10.0);
            app.screenshot = Some((parts.get(2).unwrap_or(&"screenshot.ppm").to_string(), (secs * 1000.0) as u32));
        }
        if !restored {
            if let Err(e) = app.engine.play_index(0) {
                app.flash(e);
            }
            if app.screenshot.as_ref().map(|s| s.0.contains("clear")).unwrap_or(false) {
                app.confirm_clear = true;
            }
            if app.screenshot.as_ref().map(|s| s.0.contains("practice")).unwrap_or(false) {
                app.practice.practice.set_mode(spcdeck_engine::practice::PracticeMode::Wait);
                app.practice.pc_keys = true;
                app.practice.pc_base = 60;
            }
            if app.screenshot.as_ref().map(|s| s.0.contains("prefs")).unwrap_or(false) {
                app.work.preferences = true;
            }
            if app.screenshot.as_ref().map(|s| s.0.contains("tags")).unwrap_or(false) {
                if let Some(s) = &app.engine.song {
                    app.tag_form = Some(crate::tags::TagForm::new(&s.spc.tags));
                }
            }
        } else {
            app.flash(trf!("Sesión restaurada: {} canciones", app.engine.playlist.items.len()));
        }
        // Keep playing through the list while the window gets no frames.
        app.engine.start_helper(
            #[cfg(feature = "mpris")]
            app.media.clone(),
        );
        app.engine.release();
        app
    }

    pub fn flash(&mut self, msg: impl Into<String>) {
        self.toast = Some((msg.into(), Instant::now()));
    }

    pub fn open_files(&mut self) {
        let mut dlg = rfd::FileDialog::new().add_filter(tr("Música SPC"), &["spc", "sp0", "sp1", "sp2", "sp3", "zip", "rsn", "7z", "rar", "spcdeck"]);
        if let Some(d) = &self.cfg.last_dir {
            dlg = dlg.set_directory(d);
        }
        if let Some(files) = dlg.pick_files() {
            if let Some(project) = files.iter().find(|p| p.extension().is_some_and(|e| e.eq_ignore_ascii_case("spcdeck"))) {
                self.intent(crate::project::Intent::Open(project.clone()));
            } else {
                self.add_paths(files);
            }
        }
    }

    pub fn open_folder(&mut self) {
        if let Some(dir) = rfd::FileDialog::new().pick_folder() {
            self.add_paths(vec![dir]);
        }
    }

    fn add_paths(&mut self, paths: Vec<PathBuf>) {
        // Drop the built-in demo once real music is added.
        let only_demo =
            self.engine.playlist.items.len() == 1 && matches!(self.engine.playlist.items[0].source, spcdeck_engine::playlist::Source::Memory(..));
        let demo = if only_demo { self.engine.playlist.items.pop() } else { None };
        let was_current = self.engine.playlist.current;
        if demo.is_some() {
            self.engine.playlist.current = None;
        }
        let start = self.engine.playlist.items.len();
        let mut added = 0;
        for p in &paths {
            added += self.engine.add_path(p);
            if let Some(dir) = if p.is_dir() { Some(p.clone()) } else { p.parent().map(|x| x.to_path_buf()) } {
                self.cfg.last_dir = Some(dir);
            }
        }
        if added == 0 {
            if let Some(d) = demo {
                self.engine.playlist.items.push(d);
                self.engine.playlist.current = was_current;
            }
            self.flash(tr("No se encontraron archivos SPC"));
            return;
        }
        if let Err(e) = self.engine.play_index(start) {
            self.flash(e);
        } else {
            self.flash(trf!("{added} canciones añadidas", added));
        }
        self.engine.save_session();
    }

    fn start_export(&mut self) {
        let Some(song) = self.engine.song.clone() else { return };
        let choice = (self.export.wav, self.export.stems, self.export.midi, self.export.samples, self.export.rate, self.export.it);
        let extra = (self.export.flac, self.export.ogg, self.export.xml, self.export.pdf);
        let daw = self.export.daw.then_some(self.export.daw_pcm24);
        if !(extra.0 || extra.1 || extra.2 || extra.3 || choice.0 || choice.1 || choice.2 || choice.3 || choice.5 || daw.is_some()) {
            self.flash(tr("Elige al menos un formato"));
            return;
        }
        let Some(dir) = rfd::FileDialog::new()
            .set_title(tr("Carpeta de destino"))
            .set_directory(self.cfg.export_dir.clone().or(self.cfg.last_dir.clone()).unwrap_or_default())
            .pick_folder()
        else {
            return;
        };
        self.cfg.export_dir = Some(dir.clone());
        let (song, analysis, previous) = if let Some(ed) = self.editor.as_ref().filter(|ed| ed.belongs(&song)) {
            let (song, a) = ed.export_input();
            (song, a, ed.source == crate::editor::ExportSource::LastPreview)
        } else {
            (song, self.engine.analysis.clone().filter(|a| a.complete), false)
        };
        let mut settings = self.engine.settings.clone();
        let loops = match settings.loop_mode {
            LoopMode::Count(n) => n,
            _ => 2,
        };
        settings.loop_mode = LoopMode::Count(loops);
        let (tx, rx) = channel();
        self.export_rx = Some(rx);
        std::thread::spawn(move || {
            let (wav, stems, midi, samples, rate, it) = choice;
            let a = analysis.unwrap_or_else(|| Arc::new(analyze(&song.spc, &AnalysisOptions::default())));
            let mut base = sanitize(&song.display_name);
            if previous {
                base.push_str("_escucha");
            }
            let mut errs = Vec::new();
            let mut notes = Vec::new();
            if let Some(pcm24) = daw {
                use spcdeck_engine::daw::{export_daw, DawOptions};
                use spcdeck_engine::spc_tools::wav::StudioFormat;
                let format = if pcm24 { StudioFormat::Pcm24 } else { StudioFormat::Float32 };
                let opts = DawOptions { rate, format, loops };
                match export_daw(&dir.join(format!("{base} (DAW)")), &song, &a, &opts, &std::sync::atomic::AtomicBool::new(false)) {
                    Ok(r) => notes.push(trf!("paquete DAW con {} pistas y {} instrumentos", r.stems, r.instruments)),
                    Err(e) => errs.push(e.to_string()),
                }
            }
            for (enabled, ext) in [(extra.0, "flac"), (extra.1, "ogg")] {
                if enabled {
                    if let Err(e) = spcdeck_engine::export::compressed(&dir.join(format!("{base}.{ext}")), &song, a.clone(), &settings, rate) {
                        errs.push(e.to_string());
                    }
                }
            }
            for (enabled, ext) in [(extra.2, "musicxml"), (extra.3, "pdf")] {
                if enabled {
                    if let Err(e) =
                        spcdeck_engine::spc_tools::score::save(&dir.join(format!("{base}.{ext}")), &song.title(), &a, settings.pitch_semitones)
                    {
                        errs.push(e.to_string());
                    }
                }
            }
            if wav {
                if let Err(e) = export_wav(&dir.join(format!("{base}.wav")), &song, Some(a.clone()), &settings, rate) {
                    errs.push(e.to_string());
                }
            }
            if stems {
                if let Err(e) = export_stems(&dir, &base, &song, Some(a.clone()), &settings, rate) {
                    errs.push(e.to_string());
                }
            }
            if midi {
                if let Err(e) = export_midi_file(&dir.join(format!("{base}.mid")), &song, &a, loops, settings.pitch_semitones) {
                    errs.push(e.to_string());
                }
            }
            if it {
                if let Err(e) = spcdeck_engine::export::export_it_file(&dir.join(format!("{base}.it")), &song, &a) {
                    errs.push(e.to_string());
                }
            }
            if samples {
                if let Err(e) = export_samples(&dir.join(format!("{base}_samples")), &song, Some(&a)) {
                    errs.push(e.to_string());
                }
            }
            let done = if notes.is_empty() { String::new() } else { format!(" ({})", notes.join(", ")) };
            let _ = tx.send(if errs.is_empty() {
                trf!("Exportado en {}{done}", dir.display(), done)
            } else {
                trf!("Error al exportar: {}", errs.join("; "))
            });
        });
        self.flash(tr("Exportando…"));
    }

    fn handle_keys(&mut self, ctx: &egui::Context) {
        if ctx.input(|i| i.key_pressed(Key::F11)) {
            self.fullscreen(ctx);
        }
        if ctx.egui_wants_keyboard_input() || self.work.projects.busy() || self.editor.as_ref().is_some_and(|e| e.midi_preview.is_some()) {
            return;
        }
        let piano = self.practice_pc_keys(ctx);
        let pressed = |k: Key| ctx.input(|i| i.key_pressed(k));
        if pressed(Key::Space) {
            if self.practice.practice.waiting() {
                // Waiting for a note: Space skips it.
                self.practice.practice.skip();
            } else {
                self.engine.toggle_pause();
            }
        }
        // In the editor, arrows move the selected notes instead.
        let editor_arrows = self.tab == Tab::Editor
            && self.editor.as_mut().filter(|e| self.engine.song.as_ref().is_some_and(|s| e.belongs(s))).is_some_and(|e| e.keys(ctx));
        if pressed(Key::ArrowLeft) && !editor_arrows {
            self.engine.seek_by_seconds(-5.0);
        }
        if pressed(Key::ArrowRight) && !editor_arrows {
            self.engine.seek_by_seconds(5.0);
        }
        let digits = [Key::Num1, Key::Num2, Key::Num3, Key::Num4, Key::Num5, Key::Num6, Key::Num7, Key::Num8];
        for (v, k) in digits.iter().enumerate() {
            if pressed(*k) && !piano {
                self.engine.update_settings(|s| {
                    s.solo = None;
                    s.mute_mask ^= 1 << v;
                });
            }
        }
        if pressed(Key::Tab) {
            self.tab = match self.tab {
                Tab::Keys => Tab::Roll,
                Tab::Roll => Tab::Editor,
                Tab::Editor => Tab::Mixer,
                Tab::Mixer => Tab::Learn,
                Tab::Learn => Tab::Registers,
                Tab::Registers => Tab::Keys,
            };
        }
    }

    fn header(&mut self, ui: &mut egui::Ui) {
        self.top_bar(ui);
    }

    fn now_playing(&mut self, ui: &mut egui::Ui) {
        let vis = self.engine.vis();
        let compact = ui.available_width() < 1190.;
        ui.horizontal(|ui| {
            // Fixed-width column: long names scroll inside it, so the transport
            // buttons never move.
            let info_w = (ui.available_width() * 0.26).clamp(235.0, 377.0);
            ui.vertical(|ui| {
                ui.set_width(info_w);
                ui.horizontal(|ui| {
                    if info_w > 325. {
                        caption(ui, tr("\u{f51f}  PISTA"));
                    }
                    ui.add_space(6.0);
                    if self.engine.playlist.current.is_some()
                        && ui.small_button(tr("\u{f02b}  Editar ID666")).on_hover_text(tr("Título, juego, artista, duración…")).clicked()
                    {
                        if let Some(s) = &self.engine.song {
                            self.tag_form = Some(crate::tags::TagForm::new(&s.spc.tags));
                        }
                    }
                    if self.engine.song.as_ref().is_some_and(|s| s.spc.sequence.is_none()) {
                        ui.menu_button(tr("\u{f044}  Editar SPC"), |ui| {
                            if ui.button(tr("\u{f303}  Editar notas…")).clicked() {
                                self.tab = Tab::Editor;
                                ui.close();
                            }
                            if ui.button(tr("\u{f0c4}  Guardar desde este punto (recortar intro)…")).clicked() {
                                ui.close();
                                if let Some(spc) = self.engine.snapshot_here() {
                                    self.save_spc_dialog(spc, tr("recortada"));
                                }
                            }
                            let samples: Vec<(u8, bool, Option<String>)> = self
                                .engine
                                .analysis
                                .as_ref()
                                .map(|a| a.samples.values().map(|s| (s.srcn, s.percussive, s.instrument.map(|g| g.label()))).collect())
                                .unwrap_or_default();
                            if !samples.is_empty() {
                                ui.menu_button(tr("\u{f362}  Reemplazar instrumento…"), |ui| {
                                    for (srcn, perc, kind) in samples {
                                        let what = match kind {
                                            Some(k) => format!(" · {k}"),
                                            None if perc => tr(" · perc.").into(),
                                            None => String::new(),
                                        };
                                        if ui.button(format!("SRC {srcn:02X}{what}")).clicked() {
                                            ui.close();
                                            let song = self.engine.song.clone().unwrap();
                                            let a = self.engine.analysis.clone().unwrap();
                                            if let Some(spc) = self.replace_sample_dialog(&song.spc, &a, srcn) {
                                                let new = Arc::new(spcdeck_engine::Song {
                                                    path: None,
                                                    display_name: trf!("{} (instrumento nuevo)", song.display_name),
                                                    spc: spc.clone(),
                                                });
                                                let pos = self.engine.vis().song_pos;
                                                self.engine.play_unlisted(new, pos);
                                                self.save_spc_dialog(spc, tr("instrumento"));
                                            }
                                        }
                                    }
                                });
                            }
                        });
                    }
                });
                let (title, sub) = match &self.engine.song {
                    Some(s) => {
                        let t = &s.spc.tags;
                        let parts: Vec<&str> =
                            [t.game.as_str(), t.artist.as_str(), t.dumper.as_str()].into_iter().filter(|x| !x.is_empty()).collect();
                        (s.title(), parts.join(" · "))
                    }
                    None => ("—".into(), String::new()),
                };
                crate::widgets::marquee(ui, &title, FontId::proportional(21.0), TEXT, info_w, BG);
                crate::widgets::marquee(ui, &sub, FontId::proportional(13.0), MUTED, info_w, BG);
            });
            ui.add_space(8.0);
            let shuffle = self.engine.playlist.shuffle;
            if mode_button(ui, true, shuffle, false, if shuffle { tr("Aleatorio: activado") } else { tr("Aleatorio: desactivado") }) {
                self.engine.playlist.set_shuffle(!shuffle);
            }
            if icon_button(ui, Icon::Prev, false, tr("Anterior")) {
                self.engine.prev();
            }
            let playing = !vis.paused && !vis.finished;
            if icon_button(ui, if playing { Icon::Pause } else { Icon::Play }, true, tr("Reproducir / pausa (espacio)")) {
                self.engine.toggle_pause();
            }
            if icon_button(ui, Icon::Next, false, tr("Siguiente")) {
                self.engine.next();
            }
            let rep = self.engine.playlist.repeat;
            let tip = match rep {
                Repeat::Off => tr("Repetir: desactivado"),
                Repeat::All => tr("Repetir: toda la lista"),
                Repeat::One => tr("Repetir: esta pista"),
            };
            if mode_button(ui, false, rep != Repeat::Off, rep == Repeat::One, tip) {
                self.engine.playlist.repeat = rep.next();
            }
            if icon_button(ui, Icon::Stop, false, tr("Detener")) {
                self.engine.stop();
            }
            ui.add_space(10.0);
            self.volume_control(ui);
            if !compact {
                ui.add_space(8.);
                ui.vertical(|ui| self.timeline_bar(ui, &vis));
            }
        });
        if compact {
            self.timeline_bar(ui, &vis);
        }
    }
    fn timeline_bar(&mut self, ui: &mut egui::Ui, vis: &spcdeck_engine::VisState) {
        let plan = self.engine.plan();
        let pos = vis.song_pos;
        let total = plan.and_then(|p| p.total());
        let lp = self.engine.analysis.as_ref().and_then(|a| a.song_loop);
        let (frac, total_txt, span) = match total {
            Some(t) if t > 0 => (pos as f32 / t as f32, format_time(t), t),
            _ => {
                let span = lp.map(|l| l.start + l.length).unwrap_or(32000 * 60);
                let p = self.engine.analysis.as_ref().map(|a| a.timeline_position(pos)).unwrap_or(pos);
                (p as f32 / span as f32, "∞".into(), span)
            }
        };
        let ab = self.engine.settings.ab.map(|(a, b)| (a as f32 / span as f32, if b == u64::MAX { -1.0 } else { b as f32 / span as f32 }));
        ui.horizontal(|ui| {
            ui.label(RichText::new(format_time(pos)).monospace());
            let w = ui.available_width() - 198.0;
            ui.allocate_ui(vec2(w.max(64.), 22.0), |ui| {
                if let Some(f) = seek_bar(ui, frac, ab, lp.map(|l| l.start as f32 / span as f32)) {
                    self.engine.jump((f as f64 * span as f64) as u64);
                }
            });
            let fade = plan.map(|p| p.fade as f64 / 32000.0).unwrap_or(0.0);
            ui.label(RichText::new(trf!("{total_txt} · fundido {fade} s", total_txt, fade = format!("{:.0}", fade))).monospace().color(MUTED));
        });
        ui.horizontal_wrapped(|ui| {
            caption(ui, tr("\u{f2f1}  Vueltas del bucle"));
            let mode = self.engine.settings.loop_mode;
            let n = match mode {
                LoopMode::Count(n) => n,
                _ => 2,
            };
            let infinite = mode == LoopMode::Infinite;
            if ui.add_enabled(!infinite && n > 1, egui::Button::new("−")).clicked() {
                self.engine.update_settings(|s| s.loop_mode = LoopMode::Count(n - 1));
            }
            ui.label(RichText::new(if infinite { "∞".to_string() } else { format!("{n}") }).size(16.0).strong().monospace());
            if ui.add_enabled(!infinite, egui::Button::new("+")).clicked() {
                self.engine.update_settings(|s| s.loop_mode = LoopMode::Count((n + 1).min(99)));
            }
            if chip(ui, infinite, tr("∞ Bucle infinito"), YELLOW) {
                self.engine.update_settings(|s| s.loop_mode = if infinite { LoopMode::Count(2) } else { LoopMode::Infinite });
            }
            if chip(ui, mode == LoopMode::Tags, tr("Duración ID666"), ACCENT) {
                self.engine.update_settings(|s| s.loop_mode = if mode == LoopMode::Tags { LoopMode::Count(2) } else { LoopMode::Tags });
            }
            ui.separator();
            caption(ui, "A–B");
            let ab = self.engine.settings.ab;
            if ui.button(if ab.is_some_and(|(_, b)| b == u64::MAX) { tr("\u{f017}  Marcar B") } else { tr("\u{f017}  Marcar A") }).clicked() {
                self.engine.update_settings(|s| {
                    s.ab = match s.ab {
                        Some((a, b)) if b == u64::MAX && pos > a => Some((a, pos)),
                        _ => Some((pos, u64::MAX)),
                    }
                });
            }
            if ab.is_some() && ui.button(tr("\u{f00d}  Quitar A–B")).clicked() {
                self.engine.update_settings(|s| s.ab = None);
            }
            ui.separator();
            if let Some(a) = &self.engine.analysis {
                if let Some(b) = a.bpm {
                    ui.label(RichText::new(format!("≈{b:.0} BPM")).monospace().color(TEXT)).on_hover_text(
                        tr("Pulso estimado para la rejilla y el metrónomo. La velocidad del SPC depende de los controles de velocidad y tempo."),
                    );
                }
                if let Some(l) = a.song_loop {
                    ui.label(RichText::new(trf!("intro {} + bucle {}", format_time(l.start), format_time(l.length))).monospace().color(MUTED));
                }
            } else if self.engine.analyzing {
                ui.spinner();
                ui.label(RichText::new(tr("analizando…")).color(MUTED));
            }
            let (speed, tempo) = (self.engine.settings.speed, self.engine.settings.tempo);
            let normal = speed == 1. && tempo == 1.;
            let hint = trf!("Velocidad {} % · Tempo {} %\nPulsa para volver al 100 % en ambos controles.", format!("{:.0}", speed * 100.), format!("{:.0}", tempo * 100.));
            if ui
                .small_button(RichText::new(format!("\u{f3fd}  {:.0} %", speed * tempo * 100.)).color(if normal { GREEN } else { YELLOW }))
                .on_hover_text(hint)
                .clicked()
                && !normal
            {
                self.engine.update_settings(|s| {
                    s.speed = 1.;
                    s.tempo = 1.;
                });
            }
            if self.engine.seeking {
                ui.spinner();
                ui.label(RichText::new(tr("recuperando la posición…")).color(MUTED));
            }
        });
    }

    /// Speaker button (mute) + volume slider next to the transport buttons.
    /// The mouse wheel over it changes the volume too.
    fn volume_control(&mut self, ui: &mut egui::Ui) {
        let vol = self.engine.settings.volume;
        let muted = self.muted_volume.is_some();
        // Speaker icon button.
        let d = 38.0;
        let (rect, resp) = ui.allocate_exact_size(vec2(d, d), Sense::click());
        let p = ui.painter();
        p.circle_filled(rect.center(), d / 2.0, if resp.hovered() { Color32::from_rgb(40, 43, 54) } else { Color32::from_rgb(28, 30, 38) });
        p.circle_stroke(rect.center(), d / 2.0 - 0.5, Stroke::new(1.0, Color32::from_rgb(44, 47, 58)));
        let c = rect.center() + vec2(-3.0, 0.0);
        let col = if muted { RED } else { TEXT };
        p.rect_filled(egui::Rect::from_center_size(c + vec2(-5.0, 0.0), vec2(4.0, 7.0)), 1.0, col);
        p.add(egui::Shape::convex_polygon(
            vec![pos2(c.x - 3.0, c.y - 3.5), pos2(c.x + 3.0, c.y - 8.0), pos2(c.x + 3.0, c.y + 8.0), pos2(c.x - 3.0, c.y + 3.5)],
            col,
            Stroke::NONE,
        ));
        if muted {
            p.line_segment([pos2(c.x + 6.0, c.y - 4.0), pos2(c.x + 13.0, c.y + 4.0)], Stroke::new(1.8, col));
            p.line_segment([pos2(c.x + 6.0, c.y + 4.0), pos2(c.x + 13.0, c.y - 4.0)], Stroke::new(1.8, col));
        } else {
            let level = vol.clamp(0.0, 1.0).cbrt();
            let waves = if level > 0.66 {
                3
            } else if level > 0.33 {
                2
            } else {
                1
            };
            for i in 0..waves {
                let r = 5.0 + i as f32 * 3.5;
                let pts: Vec<egui::Pos2> = (0..=8)
                    .map(|k| {
                        let a = -0.8 + 1.6 * k as f32 / 8.0;
                        pos2(c.x + 4.0 + r * a.cos(), c.y + r * a.sin())
                    })
                    .collect();
                p.add(egui::Shape::line(pts, Stroke::new(1.6, col)));
            }
        }
        if resp.on_hover_text(if muted { tr("Quitar silencio") } else { tr("Silenciar") }).clicked() {
            match self.muted_volume.take() {
                Some(v) => self.engine.update_settings(|s| s.volume = v),
                None => {
                    self.muted_volume = Some(vol);
                    self.engine.update_settings(|s| s.volume = 0.0);
                }
            }
        }
        // Slider (shows the remembered level while muted).
        // Perceptual scale: 100 % = the console's normal level, and the slider
        // follows loudness (gain = position³) instead of raw amplitude.
        let mut pct = (self.muted_volume.unwrap_or(vol).clamp(0.0, 1.0).cbrt() * 100.0) as f32;
        ui.spacing_mut().slider_width = 120.0;
        let r = ui.add(egui::Slider::new(&mut pct, 0.0..=100.0).show_value(false).trailing_fill(true));
        let wheel: f32 = if r.hovered() {
            ui.input(|i| {
                i.raw
                    .events
                    .iter()
                    .map(|e| match e {
                        egui::Event::MouseWheel { delta, .. } => delta.y,
                        _ => 0.0,
                    })
                    .sum()
            })
        } else {
            0.0
        };
        if wheel != 0.0 {
            pct = (pct + wheel.signum() * 5.0).clamp(0.0, 100.0);
        }
        if r.changed() || wheel != 0.0 {
            self.muted_volume = None;
            self.engine.update_settings(|s| s.volume = (pct as f64 / 100.0).powi(3));
        }
        r.on_hover_text(tr("Volumen (también con la rueda del ratón)"));
        ui.label(RichText::new(format!("{:>3.0} %", pct)).monospace().color(if muted { RED } else { TEXT }));
    }

    fn playlist(&mut self, ui: &mut egui::Ui) {
        ui.add_space(6.0);
        ui.horizontal(|ui| {
            ui.label(RichText::new("\u{f51f}  SNES").strong());
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if ui.small_button(tr("\u{f2ed}  Vaciar")).on_hover_text(tr("Quitar todas las canciones de la lista")).clicked()
                    && !self.engine.playlist.items.is_empty()
                {
                    self.confirm_clear = true;
                }
                if ui
                    .small_button("\u{f0ad}")
                    .on_hover_text(tr("Corregir: añadir intro, bucle y duración a las canciones de la lista que no los tengan"))
                    .clicked()
                    && self.repair.is_none()
                {
                    self.repair = Some(self.repair_jobs());
                }
                ui.label(RichText::new(format!("{} SPC", self.engine.playlist.items.len())).size(12.0).color(MUTED));
                if self.engine.tags_pending > 0 {
                    ui.spinner().on_hover_text(trf!("Leyendo etiquetas: faltan {}", self.engine.tags_pending));
                }
            });
        });
        ui.add(egui::TextEdit::singleline(&mut self.search).hint_text(tr("\u{f0b0}  Título, juego, compositor…")).desired_width(f32::INFINITY));
        ui.horizontal(|ui| {
            ui.spacing_mut().button_padding.x = 4.;
            ui.spacing_mut().item_spacing.x = 3.;
            for (i, label) in [tr("Orden"), tr("Juego"), tr("Autor"), tr("Título")].iter().enumerate() {
                if ui.selectable_label(self.work.sort == i, *label).clicked() {
                    self.work.sort = i;
                    self.search_cache.0 .0 = "\0".into();
                }
            }
        });
        let q = self.search.to_lowercase();
        let mut play = None;
        // Only the visible rows are drawn, so lists with thousands of songs stay fast.
        // Filtered rows, recomputed only when the search or the list changes.
        let key = (q.clone(), self.engine.playlist.items.len(), self.engine.tags_pending, self.engine.playlist.generation());
        if self.search_cache.0 != key {
            let rows: Vec<usize> = (0..self.engine.playlist.items.len())
                .filter(|&i| {
                    let it = &self.engine.playlist.items[i];
                    q.is_empty() || format!("{} {} {}", it.title, it.game, it.artist).to_lowercase().contains(&q)
                })
                .collect();
            let mut rows = rows;
            let items = &self.engine.playlist.items;
            match self.work.sort {
                1 => rows.sort_by_key(|&i| (&items[i].game, &items[i].title)),
                2 => rows.sort_by_key(|&i| (&items[i].artist, &items[i].game, &items[i].title)),
                3 => rows.sort_by_key(|&i| &items[i].title),
                _ => {}
            }
            self.search_cache = (key, Arc::new(rows));
        }
        let visible = self.search_cache.1.clone();
        let digits = self.engine.playlist.items.len().max(1).to_string().len().max(2);
        let time = ui.input(|i| i.time);
        let mut on_screen = None;
        egui::ScrollArea::vertical().auto_shrink([false, false]).max_height(ui.available_height() - 50.0).show_rows(
            ui,
            34.0,
            visible.len(),
            |ui, range| {
                // On-screen rows plus the next screenful get their tags read first.
                let ahead = (range.end + (range.end - range.start)).min(visible.len());
                on_screen = Some(visible[range.start..ahead].to_vec());
                for &i in &visible[range] {
                    let it = &self.engine.playlist.items[i];
                    let current = self.engine.playlist.current == Some(i);
                    let (rect, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 34.0), Sense::click());
                    let p = ui.painter();
                    if current {
                        p.rect_filled(rect, 8.0, ACCENT_BG);
                    } else if resp.hovered() {
                        p.rect_filled(rect, 8.0, Color32::from_rgb(28, 30, 38));
                    }
                    // Number column sized for the longest number in the list.
                    let num_font = FontId::monospace(12.0);
                    let num_w = p.layout_no_wrap("0".repeat(digits), num_font.clone(), MUTED).size().x;
                    p.text(
                        pos2(rect.left() + 10.0, rect.center().y),
                        Align2::LEFT_CENTER,
                        format!("{:0w$}", i + 1, w = digits),
                        num_font.clone(),
                        MUTED,
                    );
                    // Duration column on the right.
                    let mut right = rect.right() - 8.0;
                    if let Some(sec) = it.tag_seconds {
                        let r = p.text(pos2(right, rect.center().y), Align2::RIGHT_CENTER, format_time((sec * 32000.0) as u64), num_font, MUTED);
                        right = r.left() - 10.0;
                    }
                    // Title between both, clipped; scrolls to show the rest while hovered.
                    let title_rect = egui::Rect::from_min_max(pos2(rect.left() + 10.0 + num_w + 10.0, rect.top()), pos2(right, rect.bottom()));
                    let color = if current { Color32::WHITE } else { Color32::from_rgb(195, 198, 209) };
                    let galley = p.layout_no_wrap(it.title.clone(), FontId::proportional(14.0), color);
                    let overflow = galley.size().x - title_rect.width();
                    let mut offset = 0.0f32;
                    if overflow > 0.0 && resp.hovered() {
                        // Pause 0.8 s, scroll at 45 px/s, pause, scroll back.
                        let travel = overflow as f64 / 45.0;
                        let cycle = 2.0 * (travel + 0.8);
                        let t = (time % cycle) - 0.8;
                        let f = if t < 0.0 {
                            0.0
                        } else if t < travel {
                            t / travel
                        } else if t < travel + 0.8 {
                            1.0
                        } else {
                            (1.0 - (t - travel - 0.8) / travel).max(0.0)
                        };
                        offset = (f as f32) * overflow;
                    }
                    let y = rect.center().y - galley.size().y / 2.0;
                    p.with_clip_rect(title_rect.intersect(p.clip_rect())).galley(pos2(title_rect.left() - offset, y), galley, color);
                    if overflow > 0.0 && !resp.hovered() {
                        // Soft fade where the title is cut.
                        let bg = if current { ACCENT_BG } else { BG };
                        for k in 0..12 {
                            let x = title_rect.right() - 12.0 + k as f32;
                            let a = (k as f32 / 12.0 * 255.0) as u8;
                            p.rect_filled(
                                egui::Rect::from_min_max(pos2(x, rect.top() + 4.0), pos2(x + 1.0, rect.bottom() - 4.0)),
                                0.0,
                                Color32::from_rgba_unmultiplied(bg.r(), bg.g(), bg.b(), a),
                            );
                        }
                    }
                    if resp.on_hover_text(format!("SNES  ·  {}\n{}\n{}", it.game, it.title, it.artist)).clicked() {
                        play = Some(i);
                    }
                }
            },
        );
        if let Some(rows) = on_screen {
            self.engine.request_tag_rows(rows);
        }
        if let Some(i) = play {
            if let Err(e) = self.engine.play_index(i) {
                self.flash(e);
            }
        }
        let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 38.0), Sense::hover());
        ui.painter().rect_stroke(rect, 8.0, Stroke::new(1.0, Color32::from_rgb(52, 56, 70)), egui::StrokeKind::Inside);
        ui.painter().text(rect.center(), Align2::CENTER_CENTER, "\u{f093}  SPC · ZIP · RSN · 7z", FontId::proportional(12.0), MUTED);
    }

    fn dsp_panel(&mut self, ui: &mut egui::Ui) {
        egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
            ui.add_space(6.0);
            ui.spacing_mut().slider_width = (ui.available_width() - 70.0).max(120.0);
            ui.horizontal(|ui| {
                ui.label(RichText::new(tr("\u{f1de}  Sonido y DSP")).strong());
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if ui
                        .small_button(tr("Valores de SNES real"))
                        .on_hover_text(tr("Gaussiana, filtro analógico de la consola, DSP completo, sin efectos, tono y velocidad normales"))
                        .clicked()
                    {
                        self.engine.update_settings(|s| s.reset_to_hardware());
                    }
                });
            });
            ui.add_space(4.0);
            caption(ui, tr("\u{f201}  Interpolación"));
            ui.horizontal_wrapped(|ui| {
                for i in Interpolation::ALL {
                    let label = match i {
                        Interpolation::Linear => tr("Lineal 2p"),
                        Interpolation::Cubic => tr("Cúbica 4p"),
                        Interpolation::Gaussian => tr("Gaussiana 4p"),
                        Interpolation::Sinc => tr("Sinc 8p"),
                    };
                    if chip(ui, self.engine.settings.interpolation == i, label, ACCENT) {
                        self.engine.update_settings(|s| s.interpolation = i);
                    }
                }
            });
            ui.add_space(6.0);
            let mut s = self.engine.settings.clone();
            let mut changed = false;
            caption(ui, tr("\u{f11c}  Tono (semitonos)"));
            changed |= ui.add(egui::Slider::new(&mut s.pitch_semitones, -6..=6)).changed();
            caption(ui, tr("\u{f3fd}  Velocidad (cambia también el tono)"));
            let mut sp = s.speed * 100.0;
            if ui.add(egui::Slider::new(&mut sp, 1.0..=800.0).suffix(" %").logarithmic(true).fixed_decimals(0)).changed() {
                s.speed = sp / 100.0;
                changed = true;
            }
            caption(ui, tr("\u{f2f2}  Tempo sin cambiar el tono (práctica)"));
            let mut tp = s.tempo * 100.0;
            if ui.add(egui::Slider::new(&mut tp, 25.0..=200.0).suffix(" %").fixed_decimals(0)).changed() {
                s.tempo = tp / 100.0;
                changed = true;
            }
            ui.add_space(6.0);
            caption(ui, tr("\u{f0d0}  Extras"));
            changed |= ui.checkbox(&mut s.bass_boost, tr("Refuerzo de graves")).changed();
            changed |= ui.checkbox(&mut s.lowpass, tr("Filtro paso bajo (como el hardware)")).changed();
            changed |= ui.checkbox(&mut s.reverse_stereo, tr("Invertir izquierda/derecha")).changed();
            ui.add_space(6.0);
            caption(ui, tr("\u{f2db}  Forzar desactivar del DSP"));
            ui.horizontal_wrapped(|ui| {
                let d = &mut s.dsp_options;
                for (flag, label) in [
                    (&mut d.disable_surround, tr("Surround")),
                    (&mut d.disable_echo, tr("Eco")),
                    (&mut d.disable_fir, "FIR"),
                    (&mut d.disable_pmod, tr("Mod. de tono")),
                    (&mut d.disable_envelope, tr("Envolvente")),
                    (&mut d.disable_noise, tr("Ruido")),
                ] {
                    if chip(ui, *flag, label, RED) {
                        *flag = !*flag;
                        changed = true;
                    }
                }
            });
            if changed {
                self.engine.update_settings(|x| *x = s);
            }
            ui.add_space(10.0);
            egui::CollapsingHeader::new(tr("\u{f1de}  Instrumentos y afinación")).default_open(false).show(ui, |ui| {
                ui.label(
                    RichText::new(tr("Instrumento estimado de cada sample (con ? si no es seguro). Si las notas salen corridas, corrige su tono base."))
                        .size(12.0)
                        .color(MUTED),
                );
                let samples: Vec<(u8, Option<f64>, bool, f64, Option<String>)> = match &self.engine.analysis {
                    Some(a) => a
                        .samples
                        .values()
                        .map(|s| {
                            (s.srcn, s.base_hz, s.percussive, a.tuning_offsets.get(&s.srcn).copied().unwrap_or(0.0), s.instrument.map(|g| g.label()))
                        })
                        .collect(),
                    None => Vec::new(),
                };
                for (srcn, hz, perc, off, kind) in samples {
                    ui.horizontal(|ui| {
                        ui.label(RichText::new(format!("SRC {srcn:02X}")).monospace());
                        let base = hz.map(|h| trf!("{h} Hz", h = format!("{:.0}", h))).unwrap_or("—".into());
                        let base = if perc { trf!("{base} · perc.", base) } else { base };
                        let base = match kind {
                            Some(k) => format!("{k} · {base}"),
                            None => base,
                        };
                        ui.label(RichText::new(base).size(12.0).color(MUTED));
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            if ui.small_button("+").clicked() {
                                self.engine.set_tuning_offset(srcn, off + 1.0);
                            }
                            ui.label(RichText::new(format!("{off:+.0}")).monospace());
                            if ui.small_button("−").clicked() {
                                self.engine.set_tuning_offset(srcn, off - 1.0);
                            }
                        });
                    });
                }
            });
        });
    }

    fn export_bar(&mut self, ui: &mut egui::Ui) {
        let color = self.accent();
        let n = [
            self.export.wav,
            self.export.flac,
            self.export.ogg,
            self.export.xml,
            self.export.pdf,
            self.export.stems,
            self.export.midi,
            self.export.it,
            self.export.samples,
            self.export.daw,
        ]
        .iter()
        .filter(|v| **v)
        .count();
        ui.horizontal(|ui| {
            if let Some(ed) = self.editor.as_mut().filter(|ed| self.engine.song.as_ref().is_some_and(|s| ed.belongs(s))) {
                use crate::editor::ExportSource::*;
                let label = match ed.source {
                    Original => tr("Original"),
                    Project => tr("Proyecto actual"),
                    LastPreview => tr("Última escucha"),
                };
                egui::ComboBox::from_id_salt("fuente_export")
                    .width(154.)
                    .selected_text(RichText::new(format!("\u{f56e}  {label}")).strong())
                    .show_ui(ui, |ui| {
                        ui.selectable_value(&mut ed.source, Project, tr("Proyecto actual"))
                            .on_hover_text(tr("Incluye todos los cambios aunque no los hayas escuchado aún."));
                        ui.selectable_value(&mut ed.source, Original, tr("Original")).on_hover_text(tr("SPC de partida con la mezcla del monitor."));
                        ui.add_enabled_ui(ed.preview.is_some(), |ui| {
                            ui.selectable_value(&mut ed.source, LastPreview, tr("Última escucha"))
                                .on_hover_text(tr("Notas e instrumentos de la última preescucha con los controles de mezcla actuales."));
                        });
                    });
                if ed.stale {
                    ui.colored_label(YELLOW, "\u{f071}")
                        .on_hover_text(tr("Hay cambios posteriores a la última escucha. Elige Proyecto actual para incluirlos."));
                }
            } else {
                ui.label(RichText::new(tr("\u{f56e}  Pista actual")).strong());
            }
            for (name, flag) in [("WAV", &mut self.export.wav), ("FLAC", &mut self.export.flac), ("OGG", &mut self.export.ogg)] {
                if chip(ui, *flag, name, color) {
                    *flag = !*flag;
                }
            }
            egui::ComboBox::from_id_salt("rate").selected_text(trf!("{} Hz", self.export.rate)).width(90.).show_ui(ui, |ui| {
                for r in [32000, 44100, 48000, 96000] {
                    ui.selectable_value(&mut self.export.rate, r, trf!("{r} Hz", r));
                }
            });
            ui.separator();
            if chip(ui, self.export.midi, "\u{f11c}  MIDI", color) {
                self.export.midi = !self.export.midi;
            }
            let tip = tr("Paquete para DAW (Reaper, FL Studio, Ableton, Cubase, Bitwig…): una pista por canal sin eco, el eco aparte, la mezcla, MIDI, banco SoundFont y SFZ con las muestras originales, marcadores del bucle y una guía. Usa la frecuencia elegida.");
            if chip_tip(ui, self.export.daw, "\u{f1de}  DAW", color, tip) {
                self.export.daw = !self.export.daw;
            }
            if self.export.daw {
                let bits = if self.export.daw_pcm24 { tr("24 bits") } else { tr("32 bits") };
                egui::ComboBox::from_id_salt("daw_bits").selected_text(bits).width(70.).show_ui(ui, |ui| {
                    ui.selectable_value(&mut self.export.daw_pcm24, false, tr("32 bits flotante"))
                        .on_hover_text(tr("Recomendado: nunca recorta y lo abre cualquier DAW actual."));
                    ui.selectable_value(&mut self.export.daw_pcm24, true, tr("24 bits")).on_hover_text(tr("Para programas o flujos que pidan PCM entero."));
                });
            }
            ui.menu_button(tr("\u{f518}  Partitura"), |ui| {
                ui.checkbox(&mut self.export.xml, tr("\u{f1c9}  MusicXML"));
                ui.checkbox(&mut self.export.pdf, tr("\u{f1c1}  PDF de estudio"));
            });
            ui.menu_button(tr("\u{f5fd}  Pistas"), |ui| {
                ui.checkbox(&mut self.export.it, tr("\u{f550}  Tracker (.it)"));
                ui.checkbox(&mut self.export.stems, tr("\u{f1de}  WAV por canal"));
                ui.checkbox(&mut self.export.samples, tr("\u{f1c7}  Muestras BRR a WAV"));
            });
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                let text = if self.export_rx.is_some() { tr("Exportando…").into() } else { trf!("\u{f019}  Exportar ({n})", n) };
                let btn = egui::Button::new(RichText::new(text).strong().color(BG)).fill(color).min_size(vec2(124., 32.));
                if ui.add_enabled(self.export_rx.is_none() && n > 0, btn).clicked() {
                    self.start_export();
                }
            });
        });
        if let Some((m, t)) = &self.toast {
            if t.elapsed() < Duration::from_secs(8) {
                ui.add(egui::Label::new(RichText::new(m).color(YELLOW)).truncate()).on_hover_text(m);
            }
        }
    }

    fn central(&mut self, ui: &mut egui::Ui) {
        let vis = self.engine.vis();
        self.tabs(ui);
        ui.add_space(8.);
        match self.tab {
            Tab::Keys => {
                egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| views::channels(self, ui, &vis));
            }
            Tab::Roll => views::roll(self, ui, &vis),
            Tab::Learn => {
                egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| views::learn(self, ui, &vis));
            }
            Tab::Registers => self.lab(ui, &vis),
            Tab::Mixer => self.mixer(ui, &vis),
            Tab::Editor => {
                egui::ScrollArea::vertical().id_salt("edit-body").auto_shrink([false, false]).show(ui, |ui| self.editor_tab(ui, &vis));
            }
        }
    }

    fn editor_tab(&mut self, ui: &mut egui::Ui, vis: &spcdeck_engine::VisState) {
        use crate::editor::EditorAction;
        let current = self.engine.song.clone();
        let editing_other = match (&self.editor, &current) {
            (Some(e), Some(c)) => !e.belongs(c),
            _ => false,
        };
        if self.editor.is_none() || editing_other {
            ui.add_space(20.0);
            ui.vertical_centered(|ui| {
                ui.label(RichText::new(tr("Editor de notas")).size(20.0).strong());
                ui.label(RichText::new(tr("Las notas de la canción en un rollo de piano que puedes cambiar: mover, alargar, borrar, añadir, transponer.\nSe guarda como un .spc nuevo que suena con los instrumentos del propio juego.")).color(MUTED));
                ui.add_space(10.0);
                let ready = self.engine.analysis.as_ref().map(|a| a.complete).unwrap_or(false);
                if let Some(e) = &self.editor {
                    if ui.button(trf!("Seguir editando «{}»", e.base.title())).clicked() {
                        let base = e.original.clone();
                        let mix=e.mix;
                        self.engine.update_settings(|s|mix.apply(s));
                        self.engine.load_unlisted(base, 0,true);
                    }
                }
                let label = if ready { tr("Editar la canción actual") } else { tr("Analizando la canción…") };
                if ui.add_enabled(ready, egui::Button::new(RichText::new(label).strong().color(BG)).fill(ACCENT).min_size(vec2(220.0, 36.0))).clicked() {
                    self.intent(crate::project::Intent::Current);
                }
            });
            return;
        }
        let playing_preview = match (&self.editor, &current) {
            (Some(e), Some(c)) => e.preview.as_ref().map(|p| Arc::ptr_eq(p, c)).unwrap_or(false),
            _ => false,
        };
        // The original song shares the editor's time line until notes are moved.
        let playing_original = match (&self.editor, &current) {
            (Some(e), Some(c)) => Arc::ptr_eq(&e.original, c),
            _ => false,
        };
        let play_pos = (playing_preview || playing_original).then_some(vis.song_pos);
        let running = !vis.paused && !vis.finished;
        let notation = self.notation;
        let action = self.editor.as_mut().unwrap().ui(ui, notation, play_pos, running, &mut self.work.projects.clipboard);
        match action {
            EditorAction::None => {}
            EditorAction::Audition(pcm) => self.audition(pcm),
            EditorAction::Play(song, pos) => self.engine.play_unlisted(song, pos),
            EditorAction::BackToOriginal => {
                let original = self.editor.as_ref().unwrap().original.clone();
                self.engine.play_unlisted(original, 0);
            }
            EditorAction::SaveSpc(spc) => self.save_spc_dialog(spc, tr("editada")),
            EditorAction::ExportMidi => self.export_editor_midi(),
            EditorAction::ReplaceSample(srcn) => {
                let ed = self.editor.as_ref().unwrap();
                let (base, analysis) = (ed.base.clone(), ed.analysis.clone());
                if let Some(spc) = self.replace_sample_dialog(&base.spc, &analysis, srcn) {
                    let song = Arc::new(spcdeck_engine::Song { path: base.path.clone(), display_name: base.display_name.clone(), spc });
                    let ed = self.editor.as_mut().unwrap();
                    ed.checkpoint();
                    ed.base = song;
                    crate::inspector::Inspector::refresh(ed, srcn);
                    ed.status = tr("Instrumento actualizado · Escuchar edición para probarlo").into();
                }
            }
        }
    }

    /// Ask for a WAV and put it in place of instrument `srcn`.
    fn replace_sample_dialog(
        &mut self,
        spc: &spcdeck_engine::spc_core::SpcFile,
        a: &spcdeck_engine::spc_tools::Analysis,
        srcn: u8,
    ) -> Option<spcdeck_engine::spc_core::SpcFile> {
        let path =
            rfd::FileDialog::new().set_title(trf!("WAV para el instrumento SRC {srcn}", srcn = format!("{:02X}", srcn))).add_filter(tr("Audio WAV"), &["wav"]).pick_file()?;
        let data = match std::fs::read(&path) {
            Ok(d) => d,
            Err(e) => {
                self.flash(format!("{}: {e}", path.display()));
                return None;
            }
        };
        let wav = match spcdeck_engine::spc_tools::wav::read_wav(&data) {
            Ok(w) => w,
            Err(e) => {
                self.flash(e);
                return None;
            }
        };
        let base_hz = a.samples.get(&srcn).filter(|s| !s.percussive).and_then(|s| s.base_hz);
        match spcdeck_engine::spc_tools::edit::replace_sample(spc, srcn, &wav, base_hz) {
            Ok(r) => {
                let note = r
                    .wav_hz
                    .map(|h| {
                        trf!(" (nota del WAV: {})", spcdeck_engine::spc_tools::notes::note_name_ascii(
                                spcdeck_engine::spc_tools::notes::hz_to_midi(h).round() as i32,
                                self.notation
                            ))
                    })
                    .unwrap_or_default();
                let cut = if r.trimmed { tr(" · recortado para que quepa") } else { "" };
                self.flash(trf!("Instrumento SRC {srcn} reemplazado{note}{cut}", srcn = format!("{:02X}", srcn), note, cut));
                Some(r.spc)
            }
            Err(e) => {
                self.flash(e);
                None
            }
        }
    }

    fn save_spc_dialog(&mut self, spc: spcdeck_engine::spc_core::SpcFile, suffix: &str) {
        let base = self.engine.song.as_ref().map(|s| s.display_name.clone()).unwrap_or_else(|| "cancion".into());
        let name = format!("{}_{suffix}.spc", sanitize(base.trim_end_matches(&trf!("{} (editada)", "")[..])));
        let mut dlg = rfd::FileDialog::new().add_filter("SPC", &["spc"]).set_file_name(name);
        if let Some(d) = self.cfg.last_dir.as_deref() {
            dlg = dlg.set_directory(d);
        }
        let Some(path) = dlg.save_file() else { return };
        match std::fs::write(&path, spc.to_bytes()) {
            Ok(_) => {
                self.engine.add_export(&path);
                // SPC export is lossy. Only saving the project clears the dirty flag.
                self.flash(trf!("Guardado en {} y añadido a la lista", path.display()));
            }
            Err(e) => self.flash(trf!("No se pudo guardar: {e}", e)),
        }
    }

    fn audition(&mut self, pcm: Vec<i16>) {
        if !self.engine.audition(pcm) {
            if let Some(ed) = self.editor.as_mut() {
                ed.status = tr("Pulsa Escuchar edición u Original una vez para activar el sonido").into();
            }
        }
    }

    fn export_editor_midi(&mut self) {
        let Some(ed) = &self.editor else { return };
        let mut a =
            spcdeck_engine::spc_tools::Analysis::from_notes(ed.arr.notes.clone(), ed.analysis.samples.clone(), ed.analysis.tuning_offsets.clone());
        a.bpm = ed.analysis.bpm;
        let tags = ed.base.spc.tags.clone();
        let name = format!("{}_editada.mid", sanitize(&ed.base.display_name));
        let Some(path) = rfd::FileDialog::new().add_filter("MIDI", &["mid"]).set_file_name(name).save_file() else {
            return;
        };
        let data = spcdeck_engine::spc_tools::midi::export_midi(&a, &tags, &Default::default());
        match std::fs::write(&path, data) {
            Ok(_) => self.flash(trf!("MIDI guardado en {}", path.display())),
            Err(e) => self.flash(trf!("No se pudo guardar: {e}", e)),
        }
    }

    fn confirm_clear_dialog(&mut self, ctx: &egui::Context) {
        if !self.confirm_clear {
            return;
        }
        let n = self.engine.playlist.items.len();
        let mut choice = None;
        let resp = egui::Modal::new(egui::Id::unique("confirm_clear")).show(ctx, |ui| {
            ui.set_width(380.0);
            ui.label(RichText::new(tr("¿Vaciar la lista?")).size(18.0).strong());
            ui.add_space(6.0);
            ui.label(trf!("Se quitarán las {n} canciones de la lista. Los archivos no se borran del disco.", n));
            ui.add_space(12.0);
            ui.horizontal(|ui| {
                let yes = egui::Button::new(RichText::new(tr("\u{f2ed}  Vaciar")).strong().color(BG)).fill(RED);
                if ui.add(yes).clicked() {
                    choice = Some(true);
                }
                if ui.button(tr("Cancelar")).clicked() || ui.input(|i| i.key_pressed(Key::Escape)) {
                    choice = Some(false);
                }
            });
        });
        if resp.should_close() && choice.is_none() {
            choice = Some(false);
        }
        match choice {
            Some(true) => {
                self.engine.clear_playlist();
                self.confirm_clear = false;
                self.flash(trf!("Lista vaciada ({n} canciones)", n));
            }
            Some(false) => self.confirm_clear = false,
            None => {}
        }
    }

    /// The songs "Corregir" will look at: plain files only.
    fn repair_jobs(&self) -> crate::repair_ui::Stage {
        use spcdeck_engine::playlist::Source;
        let items = &self.engine.playlist.items;
        let jobs: Vec<_> = items
            .iter()
            .filter_map(|it| match &it.source {
                Source::File(p) => Some((p.clone(), if it.title.is_empty() { p.display().to_string() } else { it.title.clone() })),
                _ => None,
            })
            .collect();
        let in_archives = items.len() - jobs.len();
        crate::repair_ui::Stage::Confirm { jobs, in_archives }
    }

    fn repair_window(&mut self, ctx: &egui::Context) {
        use crate::repair_ui::RepairAction;
        let Some(stage) = self.repair.as_mut() else { return };
        match crate::repair_ui::show(stage, ctx) {
            RepairAction::None => {}
            RepairAction::Close => self.repair = None,
            RepairAction::Changed(paths) => {
                self.engine.files_changed(&paths);
                self.search_cache.0 .3 = self.search_cache.0 .3.wrapping_add(1);
            }
        }
    }

    fn tag_editor(&mut self, ctx: &egui::Context) {
        use crate::tags::TagAction;
        let Some(mut form) = self.tag_form.take() else { return };
        let file = self.engine.current_file();
        let label = match &file {
            Some(p) => p.display().to_string(),
            None => tr("Canción dentro de un .zip o en memoria").into(),
        };
        let analysis = self.engine.analysis.clone().filter(|a| a.complete);
        match form.show(ctx, analysis.as_deref(), file.is_some(), &label) {
            TagAction::None => self.tag_form = Some(form),
            TagAction::Cancel => {}
            action => {
                let tags = match form.to_tags() {
                    Ok(t) => t,
                    Err(e) => {
                        form.error = Some(e);
                        self.tag_form = Some(form);
                        return;
                    }
                };
                let dest = if matches!(action, TagAction::SaveAs) {
                    let name = format!("{}.spc", sanitize(if tags.title.is_empty() { "cancion" } else { &tags.title }));
                    let mut dlg = rfd::FileDialog::new().add_filter("SPC", &["spc"]).set_file_name(name);
                    if let Some(d) = file.as_ref().and_then(|f| f.parent()).or(self.cfg.last_dir.as_deref()) {
                        dlg = dlg.set_directory(d);
                    }
                    match dlg.save_file() {
                        Some(p) => Some(p),
                        None => {
                            self.tag_form = Some(form);
                            return;
                        }
                    }
                } else {
                    None
                };
                match self.engine.save_tags(&tags, dest.as_deref()) {
                    Ok(p) => self.flash(trf!("Etiquetas guardadas en {}", p.display())),
                    Err(e) => {
                        form.error = Some(e);
                        self.tag_form = Some(form);
                    }
                }
            }
        }
    }

    fn take_screenshot(&mut self, ctx: &egui::Context) {
        let Some((path, ms)) = self.screenshot.clone() else { return };
        if self.engine.analyzing || self.frames < 5 {
            return;
        }
        if self.tab == Tab::Editor && self.editor.is_none() {
            if let (Some(song), Some(a)) = (self.engine.song.clone(), self.engine.analysis.clone()) {
                let mut ed = crate::editor::Editor::new(song, a);
                ed.select_first(0, 6);
                self.editor = Some(ed);
            }
        }
        if self.frames == 5 || self.engine.vis().song_pos < (ms as u64 * 32) {
            self.engine.seek_to(ms as u64 * 32);
        }
        // Also let real time pass, so animations (scrolling names) are where they would be.
        if self.frames < 30 || ctx.input(|i| i.time) < ms as f64 / 1000.0 {
            return;
        }
        if !self.shot_requested {
            self.shot_requested = true;
            let slot = self.shot.clone();
            let ctx2 = ctx.clone();
            ctx.send_viewport_cmd(egui::ViewportCommand::Screenshot(egui::ScreenshotCallback::new(move |img| {
                if let Ok(mut g) = slot.lock() {
                    *g = Some(img);
                }
                ctx2.request_repaint();
            })));
        }
        let shot = self.shot.lock().ok().and_then(|mut g| g.take());
        if let Some(img) = shot {
            let [w, h] = img.size;
            let mut out = format!("P6\n{w} {h}\n255\n").into_bytes();
            for px in &img.pixels {
                out.extend_from_slice(&[px.r(), px.g(), px.b()]);
            }
            let _ = std::fs::write(&path, out);
            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
        }
    }
}

impl DeckApp {
    pub(crate) fn apply_mix_change(&mut self) {
        let Some(ed) = self.editor.as_mut() else { return };
        if !std::mem::take(&mut ed.mix_pending) {
            return;
        }
        let mix = ed.mix;
        let pos = self.engine.vis().song_pos;
        let paused = self.engine.with_player(|p| p.paused).unwrap_or(true);
        let song = ed.listen();
        self.engine.update_settings(|s| mix.apply(s));
        self.engine.load_unlisted(song, if pos < ed.arr.end { pos } else { 0 }, paused);
    }
    pub fn draw(&mut self, ui: &mut egui::Ui) {
        let ctx = ui.ctx().clone();
        self.engine.acquire();
        self.frames += 1;
        self.engine.tick();
        self.project_frame(&ctx);
        self.practice_frame(&ctx);
        #[cfg(feature = "mpris")]
        if let Some(m) = self.media.lock().as_mut() {
            match m.update(&mut self.engine) {
                Some(spcdeck_engine::media::MediaRequest::Raise) => ctx.send_viewport_cmd(egui::ViewportCommand::Focus),
                Some(spcdeck_engine::media::MediaRequest::Quit) => {
                    if self.editor.as_ref().is_some_and(|ed| ed.modified) {
                        self.work.projects.pending = Some(crate::project::Intent::Quit);
                    } else {
                        ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                    }
                }
                None => {}
            }
        }
        if let Some(rx) = &self.export_rx {
            if let Ok(msg) = rx.try_recv() {
                self.export_rx = None;
                self.flash(msg);
            }
        }
        let dropped: Vec<PathBuf> = if self.work.projects.busy() || self.editor.as_ref().is_some_and(|e| e.midi_preview.is_some()) {
            vec![]
        } else {
            ctx.input(|i| i.raw.dropped_files.iter().map(|f| f.path().to_path_buf()).collect())
        };
        if let Some(p) = dropped.iter().find(|p| p.extension().is_some_and(|e| e.eq_ignore_ascii_case("spcdeck"))) {
            self.intent(crate::project::Intent::Open(p.clone()));
        } else if !dropped.is_empty() {
            self.add_paths(dropped);
        }
        self.handle_keys(&ctx);
        self.take_screenshot(&ctx);
        self.tag_editor(&ctx);
        self.repair_window(&ctx);
        self.confirm_clear_dialog(&ctx);

        let bar = |fill: Color32| egui::Frame::new().fill(fill).inner_margin(egui::Margin::symmetric(16, 10)).stroke(Stroke::new(1.0, LINE));
        egui::Panel::top("header").frame(bar(PANEL)).show(ui, |ui| self.header(ui));
        egui::Panel::top("now").frame(bar(BG)).show(ui, |ui| self.now_playing(ui));
        egui::Panel::bottom("export").frame(bar(PANEL)).show(ui, |ui| self.export_bar(ui));
        let wide = ui.available_width() >= 1260.;
        if self.cfg.show_list && (wide || !self.cfg.show_dsp || self.tab == Tab::Keys) {
            egui::Panel::left("playlist").default_size(252.0).frame(bar(BG)).show(ui, |ui| self.playlist(ui));
        }
        if self.cfg.show_dsp && (wide || !self.cfg.show_list || !matches!(self.tab, Tab::Keys | Tab::Editor | Tab::Learn | Tab::Mixer)) {
            egui::Panel::right("dsp").default_size(302.0).frame(bar(BG)).show(ui, |ui| self.dsp_panel(ui));
        }
        egui::CentralPanel::no_frame()
            .frame(egui::Frame::new().fill(BG).inner_margin(egui::Margin::symmetric(16, 12)))
            .show(ui, |ui| self.central(ui));
        if self.tab != Tab::Learn {
            self.leave_academy();
        }
        self.apply_mix_change();
        ctx.request_repaint_after(Duration::from_millis(16));
        self.engine.release();
    }
}
impl eframe::App for DeckApp {
    fn ui(&mut self, ui: &mut egui::Ui, _: &mut eframe::Frame) {
        self.draw(ui);
    }
    fn on_exit(&mut self, _gl: Option<&eframe::glow::Context>) {
        self.engine.acquire();
        self.leave_academy();
        self.engine.save_session();
        let mut settings = self.engine.settings.clone();
        if let Some(v) = self.muted_volume {
            settings.volume = v;
        }
        self.cfg.capture(&settings, self.notation);
        self.cfg.repeat = self.engine.playlist.repeat.key().into();
        self.cfg.shuffle = self.engine.playlist.shuffle;
        self.cfg.save();
    }
}
