//! Piano practice in the "Aprender" tab: input from a MIDI keyboard, the
//! computer keyboard or the mouse; toolbar, score and keyboard highlights.

use spcdeck_i18n::{tk, tr, trf};
use crate::app::{DeckApp, Tab};
use crate::history::{Conditions, History};
use crate::theme::*;
use crate::widgets::{caption, chip, KeyLayout};
use eframe::egui::{self, pos2, Align2, Color32, FontId, Key, Painter, Rect, RichText, Stroke, StrokeKind};
use spcdeck_engine::practice::{Practice, PracticeMode};
use spcdeck_engine::spc_tools::notes::note_name_ascii;
use spcdeck_engine::{
    spc_tools::{score, Analysis},
    PlaybackSettings,
};
use std::{
    collections::BTreeSet,
    sync::{Arc, Weak},
    time::Duration,
};
const LEVELS: [(&str, f64, f64, u64); 3] = [(tk("Inicial"), 0.5, 0.32, 2), (tk("Intermedio"), 0.75, 0.2, 4), (tk("Avanzado"), 1., 0.12, 8)];
const HANDS: [&str; 4] = [tk("Melodía"), tk("Izquierda"), tk("Derecha"), tk("Ambas")];

/// Computer keys laid out like a piano (tracker style): bottom row from the base
/// note, top row an octave higher.
pub const PC_KEYS: [(Key, i32); 29] = [
    (Key::Z, 0),
    (Key::S, 1),
    (Key::X, 2),
    (Key::D, 3),
    (Key::C, 4),
    (Key::V, 5),
    (Key::G, 6),
    (Key::B, 7),
    (Key::H, 8),
    (Key::N, 9),
    (Key::J, 10),
    (Key::M, 11),
    (Key::Comma, 12),
    (Key::Q, 12),
    (Key::Num2, 13),
    (Key::W, 14),
    (Key::Num3, 15),
    (Key::E, 16),
    (Key::R, 17),
    (Key::Num5, 18),
    (Key::T, 19),
    (Key::Num6, 20),
    (Key::Y, 21),
    (Key::Num7, 22),
    (Key::U, 23),
    (Key::I, 24),
    (Key::Num9, 25),
    (Key::O, 26),
    (Key::Num0, 27),
];

pub struct PracticeUi {
    pub hands: u8,
    level: Option<usize>,
    original: Option<PlaybackSettings>,
    pub history: History,
    conditions: Option<Conditions>,
    last_song: String,
    load: Option<u64>,
    active: bool,
    block_mouse: bool,
    was_paused: bool,
    analysis: Weak<Analysis>,
    mapping: score::Hands,
    overrides: [Option<bool>; 8],
    pressed: Vec<(Key, i32)>,
    midi_keys: BTreeSet<i32>,
    pub fingers: bool,
    pub practice: Practice,
    #[cfg(feature = "midi")]
    pub midi: spcdeck_engine::midi_in::MidiKeyboard,
    #[cfg(feature = "midi")]
    ports: Option<(std::time::Instant, Vec<String>)>,
    /// Play notes with the computer keyboard.
    pub pc_keys: bool,
    /// Note of the Z key.
    pub pc_base: i32,
    pub mouse_key: Option<i32>,
}

impl Default for PracticeUi {
    fn default() -> Self {
        PracticeUi {
            practice: Practice::new(),
            hands: 0,
            level: None,
            original: None,
            conditions: None,
            load: None,
            active: false,
            block_mouse: false,
            was_paused: false,
            analysis: Weak::new(),
            mapping: Default::default(),
            overrides: [None; 8],
            pressed: Vec::new(),
            midi_keys: BTreeSet::new(),
            fingers: true,
            last_song: String::new(),
            history: History::default(),
            #[cfg(feature = "midi")]
            midi: spcdeck_engine::midi_in::MidiKeyboard::new(),
            #[cfg(feature = "midi")]
            ports: None,
            pc_keys: false,
            pc_base: 48,
            mouse_key: None,
        }
    }
}

impl PracticeUi {
    pub fn left(&self, v: u8) -> bool {
        self.overrides[v as usize].unwrap_or(self.mapping.left & (1 << v) != 0)
    }
    fn release_if_unused(&mut self, n: i32) {
        if self.mouse_key != Some(n) && !self.midi_keys.contains(&n) && !self.pressed.iter().any(|p| p.1 == n) {
            self.practice.note_off(n);
        }
    }
    pub fn mouse(&mut self, under: Option<i32>) {
        if under.is_none() {
            self.block_mouse = false;
        }
        if self.block_mouse {
            return;
        }
        if under != self.mouse_key {
            if let Some(k) = self.mouse_key.take() {
                self.release_if_unused(k);
            }
            self.mouse_key = under;
            if let Some(k) = under {
                self.practice.note_on(k);
            }
        }
    }
    fn pc_event(&mut self, key: Key, down: bool) {
        if let Some(i) = self.pressed.iter().position(|p| p.0 == key) {
            if !down {
                let (_, n) = self.pressed.remove(i);
                self.release_if_unused(n);
            }
        } else if down {
            if let Some(&(_, off)) = PC_KEYS.iter().find(|k| k.0 == key) {
                let n = self.pc_base + off;
                self.pressed.push((key, n));
                self.practice.note_on(n);
            }
        }
    }
    fn release_pc(&mut self) {
        for (_, n) in std::mem::take(&mut self.pressed) {
            self.release_if_unused(n);
        }
    }
    fn release_all(&mut self) {
        self.block_mouse |= self.mouse_key.is_some();
        self.mouse_key = None;
        self.pressed.clear();
        self.midi_keys.clear();
        self.practice.release_keys();
    }
    #[cfg(feature = "midi")]
    fn midi_event(&mut self, n: i32, down: bool) {
        if down {
            self.midi_keys.insert(n);
            self.practice.note_on(n);
        } else {
            self.midi_keys.remove(&n);
            self.release_if_unused(n);
        }
    }
}

impl DeckApp {
    pub fn practice_voices(&self) -> Vec<u8> {
        let p = &self.practice;
        if p.hands != 0 {
            let used = p.mapping.left | p.mapping.right;
            return (0..8).filter(|&v| used & (1 << v) != 0 && (p.hands == 3 || p.left(v) == (p.hands == 1))).collect();
        }
        if let Some(v) = self.focus {
            return vec![v];
        }
        self.engine.analysis.as_deref().or(self.engine.timeline.as_deref()).and_then(crate::views::melody_voice).into_iter().collect()
    }

    /// A C that puts the practised voice's usual notes inside the computer keys' range.
    fn practice_base_note(&self) -> Option<i32> {
        let a = self.engine.analysis.clone().or_else(|| self.engine.timeline.clone())?;
        let voices = self.practice_voices();
        let tr = self.engine.settings.pitch_semitones;
        let mut ns: Vec<i32> = a.notes.iter().filter(|n| voices.contains(&n.voice) && !a.is_percussive(n)).map(|n| a.note_number(n) + tr).collect();
        ns.sort_unstable();
        let median = *ns.get(ns.len() / 2)?;
        Some(((median - 12).div_euclid(12) * 12).clamp(12, 96))
    }

    /// Computer-keyboard notes. Returns true when the keys were used as a piano
    /// (so they should not trigger other shortcuts).
    pub fn practice_pc_keys(&mut self, ctx: &egui::Context) -> bool {
        if !(self.practice.pc_keys && self.tab == Tab::Learn && ctx.input(|i| i.focused)) {
            return false;
        }
        let events = ctx.input(|i| i.events.clone());
        for e in events {
            if let egui::Event::Key { key, pressed, repeat: false, .. } = e {
                self.practice.pc_event(key, pressed);
            }
        }
        true
    }

    fn conditions(&self, voices: Vec<u8>) -> Conditions {
        let p = &self.practice;
        let s = &self.engine.settings;
        let hand = if let Some(v) = self.focus.filter(|_| p.hands == 0) { format!("Canal {}", v + 1) } else { HANDS[p.hands as usize].into() };
        Conditions {
            song: self.engine.practice_identity().1,
            hand,
            voices,
            level: p.level.map_or(tk("Libre"), |i| LEVELS[i].0).into(),
            mode: p.practice.mode.key().into(),
            tempo: (s.tempo * 100.).round() as u16,
            speed: (s.speed * 100.).round() as u16,
            transpose: s.pitch_semitones,
            range: s.repeat_range(),
            any_octave: p.practice.ignore_octave,
        }
    }
    pub fn record_practice(&mut self) {
        let p = &mut self.practice;
        if let Some(context) = p.conditions.take() {
            if let Err(e) = p.history.log(&p.last_song, context, &p.practice.stats) {
                p.history.error = Some(e.to_string());
                self.flash(trf!("Error al guardar la práctica · {e}", e));
            }
        }
    }
    pub fn finish_practice(&mut self, changed_song: bool) {
        self.record_practice();
        self.practice.release_all();
        self.practice.practice.stop(&mut self.engine);
        if let Some(prev) = self.practice.original.take() {
            self.engine.update_settings(|s| {
                s.tempo = prev.tempo;
                s.click = prev.click;
                if !changed_song {
                    s.ab = prev.ab;
                }
            });
        }
        self.practice.level = None;
        self.practice.practice.timing_window = 0.2;
    }
    pub fn leave_academy(&mut self) {
        if self.practice.active {
            self.finish_practice(false);
            self.practice.active = false;
            #[cfg(feature = "midi")]
            self.practice.midi.disconnect();
        }
    }
    pub fn practice_frame(&mut self, ctx: &egui::Context) {
        if self.tab != Tab::Learn {
            self.leave_academy();
            return;
        }
        self.practice.active = true;
        let load = self.engine.practice_identity().0;
        if self.practice.load != Some(load) {
            if self.practice.load.is_some() {
                self.finish_practice(true);
            }
            self.practice.load = Some(load);
            self.practice.last_song = self.engine.song.as_ref().map(|s| s.title()).unwrap_or_default();
            self.practice.overrides = [None; 8];
            self.practice.mapping = Default::default();
            self.focus = None;
            self.practice.analysis = Weak::new();
        }
        if let Some(a) = self.engine.analysis.as_ref().or(self.engine.timeline.as_ref()) {
            if !self.practice.analysis.ptr_eq(&Arc::downgrade(a)) {
                self.practice.mapping = score::Hands::estimate(a);
                self.practice.analysis = Arc::downgrade(a);
            }
        }
        let voices = self.practice_voices();
        if self.practice.practice.mode != PracticeMode::Off {
            let context = self.conditions(voices.clone());
            if self.practice.conditions.as_ref() != Some(&context) {
                self.record_practice();
                self.practice.practice.restart();
                self.practice.conditions = Some(context);
            }
        }
        let paused = self.engine.vis().paused;
        let focused = ctx.input(|i| i.focused) && self.work.projects.pending.is_none() && !self.work.projects.recover;
        let p = &mut self.practice;
        if !focused || (paused && !p.was_paused && !p.practice.waiting()) {
            p.release_all();
        }
        p.was_paused = paused;
        if ctx.egui_wants_keyboard_input() {
            p.release_pc();
        }
        #[cfg(feature = "midi")]
        for e in p.midi.poll() {
            if focused {
                p.midi_event(e.key, e.down);
            }
        }
        self.practice.practice.drive(&mut self.engine, &voices);
    }

    fn begin_exercise(&mut self, i: usize) {
        if self.practice_voices().is_empty() {
            self.flash(tr("Elige una mano o un canal con notas"));
            return;
        }
        if !self.engine.analysis.as_ref().is_some_and(|a| a.complete) {
            self.flash(tr("Espera a que termine el análisis para iniciar el ejercicio"));
            return;
        }
        let (_, tempo, window, bars) = LEVELS[i];
        let bpm = self.engine.analysis.as_ref().and_then(|a| a.bpm).unwrap_or(120.).clamp(25., 360.);
        let start = self.engine.vis().song_pos;
        let end = start + (bars as f64 * 4. * 60. * 32000. / bpm).round() as u64;
        self.record_practice();
        let p = &mut self.practice;
        p.original.get_or_insert_with(|| self.engine.settings.clone());
        p.level = Some(i);
        p.release_all();
        p.practice.restart();
        p.practice.timing_window = window;
        p.practice.set_mode(if i == 0 { PracticeMode::Wait } else { PracticeMode::Rhythm });
        self.engine.update_settings(|s| {
            s.tempo = tempo;
            s.ab = Some((start, end));
            s.click = i != 0;
        });
        self.engine.with_player(|p| p.paused = false);
    }

    fn exercise_score(&mut self, ext: &str) {
        let Some((start, end)) = self.engine.settings.repeat_range() else {
            return;
        };
        let Some(a) = self.engine.analysis.as_deref().filter(|a| a.complete) else {
            self.flash(tr("Espera a que termine el análisis"));
            return;
        };
        let voices = self.practice_voices();
        let result = score::exercise(a, &voices, start, end);
        let Some(p) = rfd::FileDialog::new().add_filter(tr("Partitura"), &[ext]).set_file_name(format!("{}.{ext}", tr("ejercicio"))).save_file() else {
            return;
        };
        let title = format!("{} - {}", self.practice.last_song, self.conditions(voices).hand);
        if !p.extension().is_some_and(|e| e.eq_ignore_ascii_case(ext)) {
            self.flash(trf!("Usa la extensión .{ext}", ext));
            return;
        }
        let path = p;
        match score::save_at_tempo(
            &path,
            &title,
            &result,
            self.engine.settings.pitch_semitones,
            self.engine.settings.tempo * self.engine.settings.speed,
        ) {
            Ok(()) => self.flash(trf!("Partitura guardada en {}", path.display())),
            Err(e) => self.flash(e.to_string()),
        }
    }

    /// Second toolbar row of the learning view.
    pub fn practice_toolbar(&mut self, ui: &mut egui::Ui) {
        ui.horizontal_wrapped(|ui| {
            ui.menu_button(tr("\u{f256}  Manos  \u{f0d7}"), |ui| {
                let m = self.practice.mapping;
                ui.strong(tr("Reparto de canales"));
                ui.weak(tr("El signo ? indica una mano incierta."));
                for v in 0..8 {
                    if (m.left | m.right) & (1 << v) == 0 {
                        continue;
                    }
                    ui.horizontal(|ui| {
                        ui.colored_label(CHANNELS[v], trf!("Canal {}", v + 1));
                        let auto = trf!("Auto · {}{}", if m.left & (1 << v) != 0 { tr("Izq.") } else { tr("Der.") }, if m.doubtful & (1 << v) != 0 { " ?" } else { "" });
                        let o = &mut self.practice.overrides[v];
                        ui.selectable_value(o, None, auto);
                        ui.selectable_value(o, Some(true), tr("Izq."));
                        ui.selectable_value(o, Some(false), tr("Der."));
                    });
                }
            });
            for (i, name) in HANDS.iter().enumerate() {
                if ui.selectable_label(self.practice.hands == i as u8 && self.focus.is_none(), tr(name)).clicked() {
                    self.practice.hands = i as u8;
                    self.focus = None;
                }
            }
            ui.checkbox(&mut self.practice.practice.piano, tr("\u{f028}  Piano"));
            ui.checkbox(&mut self.practice.fingers, tr("Dedos"))
                .on_hover_text(tr("Digitación sugerida del 1 al 5. Un ? indica que la posición de la mano es incierta."));
            if chip(ui, self.engine.settings.click, tr("\u{f2f2}  Metrónomo"), ACCENT) {
                self.engine.update_settings(|s| s.click = !s.click);
            }
            if ui.button(tr("\u{f1da}  Historial")).clicked() {
                self.practice.history.open = true;
            }
            let name = self.practice.level.map_or(tr("Ejercicios"), |i| tr(LEVELS[i].0));
            ui.menu_button(format!("\u{f0ae}  {name}"), |ui| {
                for (i, (name, tempo, _, bars)) in LEVELS.into_iter().enumerate() {
                    if ui.button(trf!("{name} · {bars} compases · {} %", name = tr(name), bars, format!("{:.0}", tempo * 100.))).clicked() {
                        self.begin_exercise(i);
                        ui.close();
                    }
                }
                if self.engine.settings.repeat_range().is_some() {
                    ui.separator();
                    ui.weak(tr("Partitura del tramo y las voces elegidas"));
                    ui.horizontal(|ui| {
                        for (label, ext) in [(tr("MusicXML"), "musicxml"), ("PDF", "pdf")] {
                            if ui.button(label).clicked() {
                                self.exercise_score(ext);
                                ui.close();
                            }
                        }
                    });
                }
                if ui.button(tr("\u{f11e}  Finalizar y registrar")).clicked() {
                    self.finish_practice(false);
                    ui.close();
                }
            });
        });
        self.practice.history.show(ui.ctx());
        ui.horizontal_wrapped(|ui| {
            caption(ui, tr("Practicar"));
            for m in [PracticeMode::Off, PracticeMode::Wait, PracticeMode::Rhythm] {
                if chip(ui, self.practice.practice.mode == m, m.name(), if m == PracticeMode::Off { TEXT } else { GREEN }) {
                    if m == PracticeMode::Off {
                        self.finish_practice(false);
                    } else if m != self.practice.practice.mode {
                        self.record_practice();
                        self.practice.practice.set_mode(m);
                    }
                }
            }
            if self.practice.practice.mode != PracticeMode::Off {
                if chip(ui, self.practice.practice.ignore_octave, tr("Cualquier octava"), ACCENT) {
                    self.practice.practice.ignore_octave = !self.practice.practice.ignore_octave;
                }
                if chip(ui, self.practice.practice.play_myself, tr("Esa voz la toco yo"), ACCENT) {
                    self.practice.practice.play_myself = !self.practice.practice.play_myself;
                }
                if ui.small_button(tr("\u{f0e2}  Reiniciar")).on_hover_text(tr("Puntuación a cero, desde aquí")).clicked() {
                    self.practice.practice.restart();
                }
            }
            ui.separator();
            caption(ui, tr("Entrada"));
            #[cfg(feature = "midi")]
            {
                let label = match self.practice.midi.connected() {
                    Some(n) => format!("MIDI: {}", short_port(n)),
                    None => tr("MIDI: buscando teclado…").to_string(),
                };
                let ports = &mut self.practice.ports;
                let midi = &mut self.practice.midi;
                egui::ComboBox::from_id_salt("midi_port").selected_text(label).width(210.0).show_ui(ui, |ui| {
                    if ports.as_ref().map(|p| p.0.elapsed() > Duration::from_secs(1)).unwrap_or(true) {
                        *ports = Some((std::time::Instant::now(), spcdeck_engine::midi_in::MidiKeyboard::ports().unwrap_or_default()));
                    }
                    let list = &ports.as_ref().unwrap().1;
                    if ui.selectable_label(midi.wanted.is_none(), tr("Automático (el primero que aparezca)")).clicked() {
                        midi.wanted = None;
                        let _ = midi.connect();
                    }
                    for name in list.clone() {
                        if ui.selectable_label(midi.wanted.as_deref() == Some(name.as_str()), short_port(&name)).clicked() {
                            midi.wanted = Some(name);
                            if let Err(e) = midi.connect() {
                                midi.error = Some(e);
                            }
                        }
                    }
                    if list.is_empty() {
                        ui.label(RichText::new(tr("No hay entradas MIDI. Conecta el teclado por USB; se detecta solo.")).size(12.0).color(MUTED));
                    }
                });
            }
            if chip(ui, self.practice.pc_keys, tr("\u{f11c}  Teclado del PC"), ACCENT) {
                self.practice.pc_keys = !self.practice.pc_keys;
                if !self.practice.pc_keys {
                    self.practice.release_pc();
                }
                if self.practice.pc_keys {
                    // Start the two octaves where the practised voice plays.
                    if let Some(base) = self.practice_base_note() {
                        self.practice.pc_base = base;
                    }
                }
            }
            if self.practice.pc_keys {
                if ui.small_button("-").on_hover_text(tr("Bajar una octava")).clicked() {
                    self.practice.pc_base = (self.practice.pc_base - 12).max(12);
                }
                ui.label(RichText::new(format!("Z = {}", note_name_ascii(self.practice.pc_base, self.notation))).size(12.0).monospace().color(MUTED));
                if ui.small_button("+").on_hover_text(tr("Subir una octava")).clicked() {
                    self.practice.pc_base = (self.practice.pc_base + 12).min(96);
                }
            }
        });
    }
}

#[cfg(feature = "midi")]
fn short_port(name: &str) -> String {
    // ALSA names look like "Device:Device MIDI 1 20:0".
    let n = name.split(':').next().unwrap_or(name);
    n.chars().take(28).collect()
}

/// Keys the user plays, coloured by how they were judged, to paint over the
/// song's own notes.
pub fn user_keys(pu: &PracticeUi) -> Vec<(i32, Color32)> {
    let fb = pu.practice.feedback(Duration::from_millis(600));
    pu.practice
        .held()
        .map(|k| {
            let judged = fb.iter().rev().find(|f| f.0 == k).map(|f| f.1);
            (
                k,
                match judged {
                    Some(true) => GREEN,
                    Some(false) => RED,
                    None => Color32::from_rgb(140, 170, 255),
                },
            )
        })
        .collect()
}

/// Outlines on the keys the song is waiting for, and the computer keys' letters.
pub fn paint_overlay(p: &Painter, kl: &KeyLayout, pu: &PracticeUi, t: f64) {
    let glow = (0.6 + 0.4 * (t * 6.0).sin()) as f32;
    for &k in pu.practice.due() {
        let mut shown = vec![k];
        if pu.practice.ignore_octave {
            shown = (kl.lo..kl.hi).filter(|n| n.rem_euclid(12) == k.rem_euclid(12)).collect();
        }
        for n in shown {
            if kl.contains(n) {
                let r = kl.key_rect(n).shrink(1.0);
                p.rect_stroke(r, 3.0, Stroke::new(3.0, dim(YELLOW, glow)), StrokeKind::Inside);
            }
        }
    }
    if pu.pc_keys {
        for (key, off) in PC_KEYS {
            let n = pu.pc_base + off;
            if !kl.contains(n) || key == Key::Comma {
                continue;
            }
            let r = kl.key_rect(n);
            if r.width() < 12.0 {
                continue;
            }
            let black = spcdeck_engine::spc_tools::notes::is_black_key(n);
            let name = key.name().trim_start_matches("Num").to_uppercase();
            // Black keys: near their tip; white keys: above the note name.
            let at = if black { pos2(r.center().x, r.bottom() - 4.0) } else { pos2(r.center().x, r.bottom() - 20.0) };
            p.text(
                at,
                Align2::CENTER_BOTTOM,
                name,
                FontId::monospace(10.0),
                if black { Color32::from_rgb(170, 175, 190) } else { Color32::from_rgb(110, 115, 130) },
            );
        }
    }
}

/// Score box in the top-right corner of the falling-notes area.
pub fn paint_score(p: &Painter, area: Rect, pu: &PracticeUi, notation: spcdeck_engine::spc_tools::Notation) {
    let pr = &pu.practice;
    if pr.mode == PracticeMode::Off {
        return;
    }
    let s = &pr.stats;
    let w = area.width().min(358.);
    let r = Rect::from_min_size(area.right_top() - egui::vec2(w, 0.), egui::vec2(w, 116.));
    let p = p.with_clip_rect(r.intersect(p.clip_rect()));
    p.rect_filled(r, 10., CARD);
    let x = r.left() + 14.;
    let y = r.top() + 11.;
    let pct = s.accuracy().map_or_else(|| "—".into(), |v| format!("{v:.0} %"));
    let label = |at, align, value: String, size, color| p.text(at, align, value, FontId::proportional(size), color);
    label(pos2(x, y), Align2::LEFT_TOP, format!("\u{f201}  {}", pr.mode.name()), 14., TEXT);
    label(pos2(r.right() - 14., y), Align2::RIGHT_TOP, pct, 16., GREEN);
    let bar = Rect::from_min_size(pos2(x, y + 24.), egui::vec2(w - 28., 4.));
    p.rect_filled(bar, 2., LINE);
    if let Some(v) = s.accuracy() {
        p.rect_filled(Rect::from_min_size(bar.min, egui::vec2(bar.width() * v as f32 / 100., 4.)), 2., GREEN);
    }
    for (i, (title, value, color)) in
        [(tr("Aciertos"), s.hits, GREEN), (tr("Errores"), s.wrong, RED), (tr("Omitidas"), s.missed, YELLOW), (tr("Racha"), s.streak, ACCENT)].into_iter().enumerate()
    {
        let cx = x + (i as f32 + 0.5) * (w - 28.) / 4.;
        label(pos2(cx, y + 33.), Align2::CENTER_TOP, value.to_string(), 17., color);
        label(pos2(cx, y + 55.), Align2::CENTER_TOP, title.into(), 11., MUTED);
    }
    let (hint, color) = if pr.waiting() && !pr.due().is_empty() {
        let names: Vec<_> = pr.due().iter().map(|&k| note_name_ascii(k, notation)).collect();
        (trf!("Toca  {}", names.join(" + ")), YELLOW)
    } else if let Some(ms) = s.mean_timing_ms() {
        (trf!("Desvío medio {ms} ms · Mejor racha {}", ms = format!("{:.0}", ms), s.best_streak), TEXT)
    } else {
        (trf!("Mejor racha {} · {}", s.best_streak, if pr.ignore_octave { tr("Cualquier octava") } else { tr("Octava exacta") }), MUTED)
    };
    label(pos2(x, y + 80.), Align2::LEFT_TOP, hint, 12., color);
}

#[cfg(test)]
mod tests {
    use super::*;
    use spcdeck_engine::spc_tools::{NoteEvent, SampleInfo};
    use std::fs;

    #[test]
    fn keyboard_mouse_and_midi_release_only_their_own_notes() {
        let mut p = PracticeUi::default();
        p.pc_event(Key::Q, true);
        p.pc_event(Key::Comma, true);
        p.mouse(Some(60));
        #[cfg(feature = "midi")]
        p.midi_event(60, true);
        p.pc_base += 12;
        p.pc_event(Key::Q, false);
        p.pc_event(Key::Comma, false);
        assert_eq!(p.practice.held().collect::<Vec<_>>(), vec![60]);
        p.mouse(Some(63));
        #[cfg(feature = "midi")]
        {
            assert_eq!(p.practice.held().collect::<Vec<_>>(), vec![60, 63]);
            p.midi_event(60, false);
        }
        p.mouse(None);
        assert!(p.practice.held().next().is_none());
        p.pc_event(Key::S, true);
        p.release_pc();
        assert!(p.practice.held().next().is_none());
    }

    #[test]
    fn leaving_or_pausing_releases_piano_events() {
        let ctx = egui::Context::default();
        let mut app = DeckApp::create(&ctx, vec![], false, Some("learn:0:test".into()));
        app.engine.acquire();
        // Independent of the user's saved volume, which may be very low.
        app.engine.update_settings(|s| s.volume = 1.0);
        app.practice.pc_keys = true;
        app.practice_frame(&ctx);
        let press = egui::Event::Key { key: Key::Z, physical_key: Some(Key::Z), pressed: true, repeat: false, modifiers: Default::default() };
        ctx.run_ui(egui::RawInput { events: vec![press], ..Default::default() }, |_| {
            app.practice_pc_keys(&ctx);
        })
        .textures_delta
        .clear();
        app.practice.mouse(Some(66));
        assert_eq!(app.practice.practice.held().collect::<Vec<_>>(), [48, 66]);
        app.engine.with_player(|p| p.paused = true);
        std::thread::sleep(Duration::from_millis(2));
        app.engine.tick();
        app.practice_frame(&ctx);
        app.practice.mouse(Some(66));
        assert!(app.practice.practice.held().next().is_none());
        app.practice.mouse(None);
        app.practice.mouse(Some(64));
        app.practice_frame(&ctx);
        let mut buf = vec![0.; 4096];
        app.engine.with_player(|p| p.render(&mut buf, 48000));
        assert!(buf.iter().any(|x| x.abs() > 0.01));
        app.tab = Tab::Registers;
        app.practice_frame(&ctx);
        assert!(app.practice.practice.held().next().is_none());
        app.engine.with_player(|p| {
            assert!(p.paused);
            for _ in 0..15 {
                p.render(&mut buf, 48000);
            }
        });
        assert!(buf.iter().all(|x| x.abs() < 0.0001));
    }

    #[test]
    fn three_exercises_restore_transport_and_reopen_scores() {
        let ctx = egui::Context::default();
        let mut app = DeckApp::create(&ctx, vec![], false, Some("learn:0:test".into()));
        app.engine.acquire();
        let dir = crate::drafts::directory().unwrap();
        fs::create_dir_all(&dir).unwrap();
        let file = dir.join("practice.json");
        app.practice.history = History::load(Some(file.clone()));
        let mut samples = std::collections::BTreeMap::new();
        samples.insert(
            0,
            SampleInfo { srcn: 0, base_hz: Some(261.6256), confidence: 1., looped: true, length: 100, percussive: false, instrument: None },
        );
        let notes = (0..8)
            .map(|i| NoteEvent {
                start: i * 64000 + 8000,
                end: i * 64000 + 16000,
                keyed: true,
                pitch: 4096,
                voice: 0,
                volume: 100,
                ..Default::default()
            })
            .collect();
        let mut a = Analysis::from_notes(notes, samples, Default::default());
        a.bpm = Some(120.);
        a.complete = true;
        app.engine.analysis = Some(Arc::new(a.clone()));
        app.engine.update_settings(|s| {
            s.mute_mask = 8;
            s.tempo = 0.8;
            s.click = true;
        });
        app.practice_frame(&ctx);
        assert_eq!(app.practice_voices(), [0]);
        for (i, (name, tempo, _, bars)) in LEVELS.iter().copied().enumerate() {
            app.begin_exercise(i);
            app.practice_frame(&ctx);
            assert_eq!(app.engine.settings.tempo, tempo);
            assert_eq!(app.engine.settings.ab, Some((0, bars * 64000)));
            let ex = score::exercise(&a, &app.practice_voices(), 0, bars * 64000);
            assert_eq!(ex.notes.len() as u64, bars);
            let p = &mut app.practice.practice;
            for tick in 0..bars * 16 {
                if tick == 1 {
                    p.note_on(63);
                    p.note_off(63);
                }
                if tick % 16 == 2 {
                    if tick == 2 && i > 0 {
                        continue;
                    }
                    p.note_on(60);
                    p.note_off(60);
                }
                p.update(tick * 4000, true, tempo, Some(&a), &[0], 0);
            }
            assert_eq!(p.stats.wrong, 1);
            assert_eq!(p.stats.missed, u32::from(i > 0));
            assert_eq!(p.stats.hits, bars as u32 - u32::from(i > 0));
            for ext in ["musicxml", "pdf"] {
                let file = dir.join(format!("{name}.{ext}"));
                score::save_at_tempo(&file, name, &ex, 0, tempo).unwrap();
                let content = fs::read_to_string(&file).unwrap();
                if ext == "musicxml" {
                    assert_eq!(content.matches("<pitch>").count(), bars as usize);
                    assert_eq!(content.matches("<measure number=").count(), bars as usize);
                    assert!(content.contains(&format!("tempo=\"{}\"", 120. * tempo)));
                } else {
                    let heads = [" /Hb Do", " /Hh Do", " /Hw Do"].iter().map(|h| content.matches(h).count()).sum::<usize>();
                    assert_eq!(heads, bars as usize);
                }
                if let Ok(export) = std::env::var("DECK_SHOTS") {
                    fs::copy(&file, std::path::Path::new(&export).join(file.file_name().unwrap())).unwrap();
                }
            }
            app.practice.mouse(Some(63));
            app.leave_academy();
            assert!(app.practice.practice.held().next().is_none());
            assert_eq!(app.engine.settings.mute_mask, 8);
            assert_eq!(app.engine.settings.ab, None);
            assert_eq!(app.engine.settings.tempo, 0.8);
            assert!(app.engine.settings.click);
            app.practice.history = History::load(Some(file.clone()));
        }
        let saved: serde_json::Value = serde_json::from_slice(&fs::read(file).unwrap()).unwrap();
        let rows = saved.as_array().unwrap();
        assert_eq!(rows.len(), 3);
        for (row, (name, tempo, _, bars)) in rows.iter().rev().zip(LEVELS) {
            assert_eq!(row["conditions"]["level"], name);
            assert_eq!(row["conditions"]["tempo"], (100. * tempo) as u64);
            assert_eq!(row["hits"].as_u64().unwrap() + row["missed"].as_u64().unwrap(), bars);
        }
        fs::remove_dir_all(dir).unwrap();
    }
}
