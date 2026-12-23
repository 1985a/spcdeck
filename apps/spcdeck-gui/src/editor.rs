//! Note editor: the song's notes on a piano roll, editable, saved as a new SPC
//! that plays them with the game's own instruments.

use spcdeck_i18n::{tr, trf};
mod midi;
use crate::theme::*;
use crate::widgets::{caption, chip};
use eframe::egui::{self, pos2, vec2, Align2, Color32, FontId, Key, Rect, RichText, Sense, Stroke};
use spcdeck_engine::spc_core::SpcFile;
use spcdeck_engine::spc_tools::arrange::{build_spc, Arrangement};
use spcdeck_engine::spc_tools::import;
use spcdeck_engine::spc_tools::notes::{is_black_key, midi_to_hz, note_name_ascii};
use spcdeck_engine::spc_tools::{Analysis, Notation, NoteEvent};
use spcdeck_engine::{format_time, PlaybackSettings, Song};
use std::collections::BTreeSet;
use std::sync::Arc;

const SR: f64 = 32000.0;
const UNDO_DEPTH: usize = 100;

#[derive(Clone, Copy, PartialEq)]
enum DragKind {
    Move,
    Resize,
    Select,
}

struct Drag {
    kind: DragKind,
    origin: egui::Pos2,
    /// Notes as they were when the drag started (index, note).
    before: Vec<(usize, NoteEvent)>,
    /// Semitones of the last moved pitch that was heard.
    heard: i32,
}

#[derive(Clone, Copy, PartialEq, Eq, Default)]
pub enum ExportSource {
    #[default]
    Project,
    Original,
    LastPreview,
}
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Mix {
    pub levels: [f32; 8],
    pub pan: [f32; 8],
}
impl Mix {
    pub const UNITY: Self = Self { levels: [1.; 8], pan: [0.; 8] };
    pub fn read(settings: &PlaybackSettings) -> Self {
        Self { levels: settings.levels, pan: settings.pan }
    }
    pub fn apply(self, settings: &mut PlaybackSettings) {
        settings.levels = self.levels;
        settings.pan = self.pan;
    }
}
type Snapshot = (Arrangement, Arc<Song>, Arc<Analysis>, Option<Mix>);
pub struct CopiedNote {
    note: NoteEvent,
    hz: f64,
    percussion: bool,
}

pub struct Editor {
    pub(crate) midi_preview: Option<midi::Preview>,
    draw_instrument: Option<(u8, bool)>,
    pub original: Arc<Song>,
    budget: Option<spcdeck_engine::spc_tools::arrange::MemoryBudget>,
    pub(crate) inspector: Option<crate::inspector::Inspector>,
    /// The song the instruments come from (may have replaced samples).
    pub base: Arc<Song>,
    pub analysis: Arc<Analysis>,
    pub arr: Arrangement,
    pub selected: BTreeSet<usize>,
    undo: Vec<Snapshot>,
    redo: Vec<Snapshot>,
    /// First visible song sample, seconds visible, rows visible, centre note.
    view_start: f64,
    view_secs: f32,
    rows: i32,
    center: f32,
    /// Only this channel is shown editable (None = all).
    pub filter: Option<u8>,
    /// Grid in fractions of a beat (0 = free).
    grid: u32,
    drag: Option<Drag>,
    pub status: String,
    /// The SPC last built for listening, to recognise it in the player.
    pub preview: Option<Arc<Song>>,
    pub modified: bool,
    pub source: ExportSource,
    pub mix: Mix,
    pub mix_pending: bool,
    pub stale: bool,
    last_analysis: Option<Arc<Analysis>>,
    /// Keep the playing position in view.
    pub follow: bool,
    /// Play notes and instruments when they are clicked or changed.
    pub hear_notes: bool,
    /// The user scrolled by hand: don't follow until this time (egui seconds).
    manual_until: f64,
    /// Sound for the player to play over the music (32 kHz stereo).
    pending_audition: Option<Vec<i16>>,
    /// Position playing in the editor's time, as last drawn (for the instrument window).
    pub(crate) play_pos: Option<u64>,
    /// The sample whose part alone is playing ("Escuchar su parte"), if so.
    solo_part: Option<u8>,
}

pub enum EditorAction {
    None,
    /// Play this song from this position.
    Play(Arc<Song>, u64),
    BackToOriginal,
    SaveSpc(SpcFile),
    ExportMidi,
    ReplaceSample(u8),
    /// Play this short sound (an instrument preview) over the music.
    Audition(Vec<i16>),
}

impl Editor {
    pub fn new(base: Arc<Song>, analysis: Arc<Analysis>) -> Editor {
        let arr = Arrangement::from_analysis(&base.spc, &analysis);
        let pitched: Vec<i32> = arr.notes.iter().filter(|n| !analysis.is_percussive(n)).map(|n| analysis.note_number(n)).collect();
        let (lo, hi) = (pitched.iter().copied().min().unwrap_or(48), pitched.iter().copied().max().unwrap_or(84));
        Editor {
            midi_preview: None,
            draw_instrument: None,
            original: base.clone(),
            base,
            analysis,
            arr,
            selected: BTreeSet::new(),
            undo: Vec::new(),
            redo: Vec::new(),
            view_start: 0.0,
            view_secs: 10.0,
            rows: (hi - lo + 6).clamp(18, 60),
            center: (lo + hi) as f32 / 2.0,
            filter: None,
            grid: 4,
            drag: None,
            status: String::new(),
            preview: None,
            modified: false,
            source: ExportSource::Project,
            mix: Mix::UNITY,
            mix_pending: false,
            stale: false,
            last_analysis: None,
            budget: None,
            inspector: None,
            follow: true,
            hear_notes: true,
            manual_until: 0.0,
            pending_audition: None,
            play_pos: None,
            solo_part: None,
        }
    }

    /// Notes shorter than this are key-ons the game cuts at once: nothing is heard.
    pub(crate) fn audible(n: &NoteEvent) -> bool {
        n.end >= n.start + SR as u64 / 100
    }

    /// Where the part of sample `srcn` is first heard at or after `from`,
    /// or its first audible note if there is none after it.
    pub(crate) fn part_start(&self, srcn: u8, from: u64) -> Option<u64> {
        let starts = self.arr.notes.iter().filter(|n| n.srcn == srcn && Self::audible(n)).map(|n| n.start);
        let (mut after, mut first) = (None::<u64>, None::<u64>);
        for t in starts {
            first = Some(first.map_or(t, |f| f.min(t)));
            if t >= from {
                after = Some(after.map_or(t, |a| a.min(t)));
            }
        }
        after.or(first)
    }

    /// Queue the sound of `n` as it is now (with the instruments of `base`).
    fn hear_note(&mut self, n: &NoteEvent) {
        if self.hear_notes {
            self.play_note(n);
        }
    }

    /// Queue the sound of `n` whatever the "Oír notas" switch says (explicit requests).
    pub(crate) fn play_note(&mut self, n: &NoteEvent) {
        self.pending_audition = Some(spcdeck_engine::audition::render_note(&self.base.spc, n, n.pitch));
    }

    /// The arrangement with only the notes of sample `srcn`, to hear that part
    /// alone, and where to start: just before its first note from the view on.
    /// The view moves there so the roll shows what plays.
    pub(crate) fn listen_only(&mut self, srcn: u8) -> Option<(Arc<Song>, u64)> {
        let start = self.part_start(srcn, self.view_start as u64)?.saturating_sub(SR as u64 / 4);
        if start < self.view_start as u64 || start > (self.view_start + self.view_secs as f64 * SR * 0.9) as u64 {
            self.view_start = start as f64;
        }
        let all = self.arr.notes.clone();
        self.arr.notes.retain(|n| n.srcn == srcn);
        let (song, analysis) = self.render_project();
        self.arr.notes = all;
        self.preview = Some(song.clone());
        self.last_analysis = Some(analysis);
        // What was heard is not the whole project: exports rebuild it.
        self.stale = true;
        self.solo_part = Some(srcn);
        Some((song, start))
    }

    pub(crate) fn view_start(&self) -> u64 {
        self.view_start as u64
    }

    fn hear_first_selected(&mut self) {
        if let Some(n) = self.selected.first().and_then(|&i| self.arr.notes.get(i)).cloned() {
            self.hear_note(&n);
        }
    }

    /// Play an instrument on its own: its first note in the arrangement, or as the song keyed it.
    fn hear_instrument(&mut self, srcn: u8, noise: bool) {
        let n = self
            .arr
            .notes
            .iter()
            .chain(self.analysis.notes.iter())
            .find(|n| n.keyed && n.srcn == srcn && n.noise == noise)
            .or_else(|| self.arr.notes.iter().find(|n| n.srcn == srcn))
            .cloned();
        if let Some(n) = n {
            let was = std::mem::replace(&mut self.hear_notes, true);
            self.hear_note(&n);
            self.hear_notes = was;
        }
    }

    /// Select the first `count` notes of `voice` (used for screenshots).
    pub fn select_first(&mut self, voice: u8, count: usize) {
        self.selected = self.arr.notes.iter().enumerate().filter(|(_, n)| n.voice == voice).take(count).map(|(i, _)| i).collect();
        self.status = trf!("{count} notas seleccionadas", count);
    }

    fn snapshot(&self, with_mix: bool) -> Snapshot {
        (self.arr.clone(), self.base.clone(), self.analysis.clone(), with_mix.then_some(self.mix))
    }
    fn restore(&mut self, state: Snapshot) {
        let (arr, base, analysis, mix) = state;
        (self.arr, self.base, self.analysis) = (arr, base, analysis);
        if let Some(m) = mix {
            self.mix = m;
            self.mix_pending = true;
        }
        self.mark_changed();
        self.modified = true;
        self.budget = None;
        self.inspector = None;
        self.selected.clear();
    }
    fn mark_changed(&mut self) {
        self.modified = true;
        self.stale = self.preview.is_some();
        self.source = ExportSource::Project;
        self.budget = None;
    }
    pub fn checkpoint(&mut self) {
        self.save_undo(false);
    }
    fn save_undo(&mut self, with_mix: bool) {
        self.mark_changed();
        self.undo.push(self.snapshot(with_mix));
        if self.undo.len() > UNDO_DEPTH {
            self.undo.remove(0);
        }
        self.redo.clear();
        self.modified = true;
    }

    pub(crate) fn undo(&mut self) {
        if let Some(prev) = self.undo.pop() {
            self.redo.push(self.snapshot(prev.3.is_some()));
            self.restore(prev);
            self.selected.clear();
        }
    }

    pub(crate) fn redo(&mut self) {
        if let Some(next) = self.redo.pop() {
            self.undo.push(self.snapshot(next.3.is_some()));
            self.restore(next);
            self.selected.clear();
        }
    }

    /// Re-sort notes by start keeping the selection.
    fn resort(&mut self) {
        self.arr.end = self.arr.end.max(self.arr.notes.iter().map(|n| n.end).max().unwrap_or(1));
        self.budget = None;
        let mut tagged: Vec<(NoteEvent, bool)> = self.arr.notes.drain(..).enumerate().map(|(i, n)| (n, self.selected.contains(&i))).collect();
        tagged.sort_by_key(|(n, _)| (n.start, n.voice));
        self.selected = tagged.iter().enumerate().filter(|(_, (_, s))| *s).map(|(i, _)| i).collect();
        self.arr.notes = tagged.into_iter().map(|(n, _)| n).collect();
    }

    fn beat(&self) -> f64 {
        SR * 60.0 / self.analysis.bpm.unwrap_or(120.0)
    }

    fn snap(&self, t: f64) -> f64 {
        if self.grid == 0 {
            return t.max(0.0);
        }
        let g = self.beat() / self.grid as f64;
        ((t / g).round() * g).max(0.0)
    }

    fn grid_len(&self) -> f64 {
        if self.grid == 0 {
            self.beat() / 4.0
        } else {
            self.beat() / self.grid as f64
        }
    }

    fn editable(&self, n: &NoteEvent) -> bool {
        self.filter.map(|f| f == n.voice).unwrap_or(true)
    }

    fn midi(&self, n: &NoteEvent) -> f64 {
        self.analysis.midi_note(n.srcn, n.pitch)
    }

    fn transpose(&mut self, semis: i32) {
        if self.selected.is_empty() {
            return;
        }
        self.checkpoint();
        let r = 2f64.powf(semis as f64 / 12.0);
        for &i in &self.selected {
            let n = &mut self.arr.notes[i];
            if !n.noise {
                n.pitch = ((n.pitch as f64 * r).round() as u16).clamp(1, 0x3FFF);
            }
        }
        self.hear_first_selected();
    }

    fn shift_time(&mut self, samples: f64) {
        if self.selected.is_empty() {
            return;
        }
        self.checkpoint();
        for &i in &self.selected {
            let n = &mut self.arr.notes[i];
            let len = n.end - n.start;
            n.start = (n.start as f64 + samples).max(0.0) as u64;
            n.end = n.start + len;
        }
        self.resort();
    }

    fn delete_selected(&mut self) {
        if self.selected.is_empty() {
            return;
        }
        self.checkpoint();
        let sel = std::mem::take(&mut self.selected);
        let mut i = 0;
        self.arr.notes.retain(|_| {
            let keep = !sel.contains(&i);
            i += 1;
            keep
        });
    }

    fn duplicate_selected(&mut self) {
        if self.selected.is_empty() {
            return;
        }
        self.checkpoint();
        let picked: Vec<NoteEvent> = self.selected.iter().map(|&i| self.arr.notes[i].clone()).collect();
        let from = picked.iter().map(|n| n.start).min().unwrap();
        let to = picked.iter().map(|n| n.end).max().unwrap();
        let shift = self.snap((to - from) as f64).max(self.grid_len()) as u64;
        let first_new = self.arr.notes.len();
        for n in picked {
            self.arr.notes.push(NoteEvent { start: n.start + shift, end: n.end + shift, ..n });
        }
        self.selected = (first_new..self.arr.notes.len()).collect();
        self.resort();
    }

    /// A new note on `voice`, sounding like that channel's last note.
    pub(crate) fn add_note(&mut self, voice: u8, midi: i32, start: f64) {
        let template = if let Some(id) = self.draw_instrument {
            self.analysis.notes.iter().find(|n| n.keyed && (n.srcn, n.noise) == id)
        } else {
            self.arr
                .notes
                .iter()
                .rev()
                .find(|n| n.voice == voice && !self.analysis.is_percussive(n))
                .or_else(|| self.analysis.notes.iter().find(|n| n.voice == voice && n.keyed && !self.analysis.is_percussive(n)))
                .or_else(|| self.arr.notes.iter().rev().find(|n| !self.analysis.is_percussive(n)))
                .or_else(|| self.analysis.notes.iter().find(|n| n.keyed && !self.analysis.is_percussive(n)))
        };
        let Some(t) = template.cloned() else {
            self.status = tr("Elige una muestra del banco para dibujar notas").into();
            return;
        };
        let pitch = if self.analysis.is_percussive(&t) {
            t.pitch
        } else if let Some(p) = import::pitch_for_hz(midi_to_hz(midi as f64), self.analysis.base_hz(t.srcn)) {
            p
        } else {
            self.status = tr("Altura fuera de rango. Elige otra muestra o baja una octava").into();
            return;
        };
        self.checkpoint();
        let start = self.snap(start) as u64;
        let end = start + self.grid_len().max(SR / 16.0) as u64;
        self.arr.notes.push(NoteEvent { voice, start, end, pitch, keyed: true, ..t });
        self.selected = [self.arr.notes.len() - 1].into_iter().collect();
        self.resort();
        self.hear_first_selected();
    }

    pub fn belongs(&self, song: &Arc<Song>) -> bool {
        Arc::ptr_eq(&self.original, song) || Arc::ptr_eq(&self.base, song) || self.preview.as_ref().is_some_and(|p| Arc::ptr_eq(p, song))
    }
    pub fn capture_mix(&mut self, s: &PlaybackSettings) {
        let current = Mix::read(s);
        if !self.mix_pending && self.mix != current {
            self.mix = current;
            self.modified = true;
        }
    }
    pub fn bake(&mut self) -> Result<usize, String> {
        if self.arr.notes.is_empty() {
            return Err(tr("Añade notas antes de fijar la mezcla").into());
        }
        if self.mix == Mix::UNITY {
            return Err(tr("Los niveles y el panorama ya están centrados").into());
        }
        let mut settings = PlaybackSettings::default();
        self.mix.apply(&mut settings);
        self.save_undo(true);
        let mut clipped = 0;
        for note in &mut self.arr.notes {
            let [l, r] = settings.stereo_gains(note.voice as usize);
            if [l, r] == [1., 1.] {
                continue;
            }
            let left = (note.vol_l as f32 * l).round();
            let right = (note.vol_r as f32 * r).round();
            if !(-128.0..=127.).contains(&left) || !(-128.0..=127.).contains(&right) {
                clipped += 1;
            }
            note.vol_l = left as i8;
            note.vol_r = right as i8;
            note.volume = ((note.vol_l.unsigned_abs() as u16 + note.vol_r.unsigned_abs() as u16) / 2).min(127) as u8;
        }
        self.mix = Mix::UNITY;
        self.mix_pending = true;
        Ok(clipped)
    }

    pub fn arrangement_analysis(&self) -> Arc<Analysis> {
        let mut a = Analysis::from_notes(self.arr.notes.clone(), self.analysis.samples.clone(), self.analysis.tuning_offsets.clone());
        a.bpm = self.analysis.bpm;
        a.complete = true;
        a.analyzed = self.arr.end;
        if let Some(start) = self.arr.loop_start.filter(|&t| t < self.arr.end) {
            a.song_loop = Some(spcdeck_engine::spc_tools::LoopInfo { start, length: self.arr.end - start });
        } else {
            a.end = Some(self.arr.end);
        }
        Arc::new(a)
    }
    fn render_project(&self) -> (Arc<Song>, Arc<Analysis>) {
        let spc = self.build().unwrap_or_else(|_| spcdeck_engine::spc_tools::arrange::project_preview(&self.base.spc, &self.arr));
        let song = Song { path: None, display_name: trf!("{} (editada)", self.base.display_name), spc };
        (Arc::new(song), self.arrangement_analysis())
    }
    pub fn listen(&mut self) -> Arc<Song> {
        let (song, analysis) = self.render_project();
        if song.spc.sequence.is_some() {
            self.status = tr("Reproducción directa · guarda como .spcdeck o exporta el audio").into();
        }
        self.preview = Some(song.clone());
        self.last_analysis = Some(analysis);
        self.stale = false;
        self.solo_part = None;
        self.source = ExportSource::Project;
        song
    }
    /// LastPreview keeps the exact note timeline that went with that SPC,
    /// even when the current project has subsequently been changed or saved.
    pub fn export_input(&self) -> (Arc<Song>, Option<Arc<Analysis>>) {
        if self.source == ExportSource::Original {
            return (self.original.clone(), None);
        }
        if self.source == ExportSource::LastPreview || !self.stale {
            if let (Some(s), Some(a)) = (&self.preview, &self.last_analysis) {
                return (s.clone(), Some(a.clone()));
            }
        }
        let (s, a) = self.render_project();
        (s, Some(a))
    }

    pub fn build(&self) -> Result<SpcFile, String> {
        let mut arr = self.arr.clone();
        arr.sort();
        build_spc(&self.base.spc, &arr)
    }

    /// Keyboard shortcuts while the editor is shown. Returns true if it used the arrows.
    pub fn keys(&mut self, ctx: &egui::Context) -> bool {
        if ctx.egui_wants_keyboard_input() {
            return false;
        }
        let mods = ctx.input(|i| i.modifiers);
        let pressed = |key: Key| ctx.input(|i| i.key_pressed(key));
        let cmd = mods.command;
        if cmd && pressed(Key::Z) {
            if mods.shift {
                self.redo();
            } else {
                self.undo();
            }
        }
        if cmd && pressed(Key::Y) {
            self.redo();
        }
        if cmd && pressed(Key::A) {
            self.selected = (0..self.arr.notes.len()).filter(|&i| self.editable(&self.arr.notes[i])).collect();
        }
        if cmd && pressed(Key::D) {
            self.duplicate_selected();
        }
        if pressed(Key::Delete) || pressed(Key::Backspace) {
            self.delete_selected();
        }
        if pressed(Key::Escape) {
            self.selected.clear();
        }
        if self.selected.is_empty() {
            return false;
        }
        let step = if mods.shift { 12 } else { 1 };
        if pressed(Key::ArrowUp) {
            self.transpose(step);
        }
        if pressed(Key::ArrowDown) {
            self.transpose(-step);
        }
        let g = self.grid_len();
        if pressed(Key::ArrowLeft) {
            self.shift_time(-g);
        }
        if pressed(Key::ArrowRight) {
            self.shift_time(g);
        }
        true
    }

    /// `play_pos`: the position playing in the editor's time, if it is shown;
    /// `running`: whether it is moving (not paused).
    pub fn ui(&mut self, ui: &mut egui::Ui, notation: Notation, play_pos: Option<u64>, running: bool, clipboard: &mut Vec<CopiedNote>) -> EditorAction {
        self.studio_tools(ui, clipboard);
        self.play_pos = play_pos;
        let mut action = EditorAction::None;
        // ---- toolbar
        ui.horizontal_wrapped(|ui| {
            if ui
                .add(egui::Button::new(RichText::new(tr("\u{f04b}  Escuchar edición")).strong().color(BG)).fill(GREEN))
                .on_hover_text(tr("Escucha desde el inicio de la vista, incluso si el arreglo excede la memoria del SPC"))
                .clicked()
            {
                let song = self.listen();
                action = EditorAction::Play(song, self.view_start as u64);
            }
            if ui.button(tr("\u{f1da}  Original")).on_hover_text(tr("Volver a escuchar la canción original")).clicked() {
                self.source = ExportSource::Original;
                self.solo_part = None;
                action = EditorAction::BackToOriginal;
            }
            ui.checkbox(&mut self.follow, tr("\u{f124}  Seguir"))
                .on_hover_text(tr("Desplaza la vista para mostrar lo que está sonando. Al mover la vista a mano se detiene unos segundos"));
            ui.checkbox(&mut self.hear_notes, tr("\u{f028}  Oír notas"))
                .on_hover_text(tr("Suena la nota con su instrumento al pulsarla, dibujarla o cambiar su altura"));
            ui.separator();
            if ui.add_enabled(!self.undo.is_empty(), egui::Button::new(tr("\u{f0e2}  Deshacer"))).on_hover_text(tr("Ctrl+Z")).clicked() {
                self.undo();
            }
            if ui.add_enabled(!self.redo.is_empty(), egui::Button::new(tr("\u{f01e}  Rehacer"))).on_hover_text(tr("Ctrl+Y")).clicked() {
                self.redo();
            }
            ui.separator();
            let has_sel = !self.selected.is_empty();
            if ui.add_enabled(has_sel, egui::Button::new("−1")).on_hover_text(tr("Bajar un semitono (flecha abajo)")).clicked() {
                self.transpose(-1);
            }
            if ui.add_enabled(has_sel, egui::Button::new("+1")).on_hover_text(tr("Subir un semitono (flecha arriba)")).clicked() {
                self.transpose(1);
            }
            if ui.add_enabled(has_sel, egui::Button::new(tr("Octava +"))).on_hover_text(tr("Shift + flecha arriba")).clicked() {
                self.transpose(12);
            }
            if ui.add_enabled(has_sel, egui::Button::new(tr("Octava −"))).on_hover_text(tr("Shift + flecha abajo")).clicked() {
                self.transpose(-12);
            }
            if ui.add_enabled(has_sel, egui::Button::new(tr("\u{f24d}  Duplicar"))).on_hover_text(tr("Ctrl+D")).clicked() {
                self.duplicate_selected();
            }
            if ui.add_enabled(has_sel, egui::Button::new(tr("\u{f2ed}  Borrar"))).on_hover_text(tr("Supr")).clicked() {
                self.delete_selected();
            }
            ui.separator();
            if ui.add(egui::Button::new(RichText::new(tr("\u{f0c7}  Guardar SPC…")).strong().color(BG)).fill(ACCENT)).clicked() {
                match self.build() {
                    Ok(spc) => action = EditorAction::SaveSpc(spc),
                    Err(e) => self.status = e,
                }
            }
            if ui.button(tr("\u{f56e}  Exportar MIDI…")).clicked() {
                action = EditorAction::ExportMidi;
            }
            ui.menu_button(tr("\u{f028}  Eco y volumen"), |ui| {
                let mut g = self.arr.globals.clone();
                let mut changed = false;
                ui.set_min_width(285.);
                if ui.add(egui::Slider::new(&mut g.evol_l, -128..=127).text(tr("Eco"))).changed() {
                    g.evol_r = g.evol_l;
                    changed = true;
                }
                changed |= ui.add(egui::Slider::new(&mut g.efb, -128..=127).text(tr("Realimentación"))).changed();
                changed |= ui.add(egui::Slider::new(&mut g.edl, 0..=15).text(tr("Retardo ×16 ms"))).changed();
                if ui.add(egui::Slider::new(&mut g.mvol_l, -128..=127).text(tr("Volumen"))).changed() {
                    g.mvol_r = g.mvol_l;
                    changed = true;
                }
                if changed {
                    self.checkpoint();
                    self.arr.globals = g;
                }
            });
        });
        ui.horizontal_wrapped(|ui| {
            caption(ui, tr("Canal"));
            if chip(ui, self.filter.is_none(), tr("Todos"), TEXT) {
                self.filter = None;
            }
            for v in 0..8u8 {
                if chip(ui, self.filter == Some(v), &format!("{}", v + 1), CHANNELS[v as usize]) {
                    self.filter = Some(v);
                    self.selected.retain(|&i| self.arr.notes.get(i).map(|n| n.voice == v).unwrap_or(false));
                }
            }
            if let Some(v) = self.filter {
                if ui.button(trf!("Quitar canal {}", v + 1)).on_hover_text(tr("Borra todas las notas de este canal")).clicked() {
                    self.checkpoint();
                    self.arr.notes.retain(|n| n.voice != v);
                    self.selected.clear();
                }
            }
            ui.separator();
            let label = self.draw_instrument.map_or(tr("Automático").into(), |(src, noise)| {
                let name =
                    if noise { tr("Ruido").into() } else { spcdeck_engine::instrument_label(Some(&self.analysis), src).unwrap_or(tr("Muestra").into()) };
                format!("{src:02X} · {name}")
            });
            caption(ui, tr("\u{f303}  Dibujar"));
            egui::ComboBox::from_id_salt("draw-instrument")
                .width(145.)
                .selected_text(label)
                .show_ui(ui, |ui| {
                    ui.selectable_value(&mut self.draw_instrument, None, tr("Automático"));
                    for t in import::instruments(&self.analysis) {
                        let id = (t.attack.srcn, t.attack.noise);
                        if ui.selectable_value(&mut self.draw_instrument, Some(id), t.label).clicked() {
                            self.hear_instrument(id.0, id.1);
                        }
                    }
                })
                .response
                .on_hover_text(tr("Instrumento para las notas nuevas. La percusión usa la altura de la muestra."));
            ui.separator();
            caption(ui, tr("Rejilla"));
            egui::ComboBox::from_id_salt("grid")
                .selected_text(match self.grid {
                    0 => tr("libre").to_string(),
                    1 => tr("1 tiempo").to_string(),
                    g => trf!("1/{g} de tiempo", g),
                })
                .width(110.0)
                .show_ui(ui, |ui| {
                    for (g, l) in [(1, tr("1 tiempo")), (2, "1/2"), (4, "1/4"), (8, "1/8"), (0, tr("libre"))] {
                        ui.selectable_value(&mut self.grid, g, l);
                    }
                });
            ui.separator();
            let mut looped = self.arr.loop_start.is_some();
            if ui.checkbox(&mut looped, tr("Bucle")).on_hover_text(tr("Al llegar al final vuelve al inicio del bucle")).changed() {
                self.checkpoint();
                self.arr.loop_start = if looped { Some(self.arr.loop_start.unwrap_or(0)) } else { None };
                self.modified = true;
            }
            if let Some(l) = self.arr.loop_start {
                ui.label(RichText::new(trf!("desde {} · fin {}", format_time(l), format_time(self.arr.end))).monospace().color(MUTED));
                if ui.small_button(tr("\u{f2f1}  Bucle desde aquí")).on_hover_text(tr("El bucle empieza donde empieza la vista")).clicked() {
                    self.checkpoint();
                    self.arr.loop_start = Some((self.view_start as u64).min(self.arr.end.saturating_sub(32000)));
                    self.modified = true;
                }
            }
        });

        // ---- canvas
        let (rect, resp) = ui.allocate_exact_size(vec2(ui.available_width(), (ui.available_height() - 90.0).max(200.0)), Sense::click_and_drag());
        let p = ui.painter().with_clip_rect(rect);
        p.rect_filled(rect, 10.0, Color32::from_rgb(19, 20, 26));
        let label_w = 48.0;
        let lane_h = 26.0;
        let area = Rect::from_min_max(pos2(rect.left() + label_w, rect.top() + 6.0), pos2(rect.right() - 6.0, rect.bottom() - lane_h - 6.0));
        let lane = Rect::from_min_max(pos2(area.left(), area.bottom() + 4.0), pos2(area.right(), rect.bottom() - 4.0));
        let lo = (self.center - self.rows as f32 / 2.0).round() as i32;
        let hi = lo + self.rows;
        let row_h = area.height() / (hi - lo) as f32;
        // Wheel: scroll time; Ctrl: zoom time; Shift: scroll pitch.
        if resp.hovered() {
            let (dx, dy, m) = ui.input(|i| {
                let (mut dx, mut dy) = (0.0, 0.0);
                for e in &i.raw.events {
                    if let egui::Event::MouseWheel { delta, .. } = e {
                        dx += delta.x;
                        dy += delta.y;
                    }
                }
                (dx, dy, i.modifiers)
            });
            if dy != 0.0 || dx != 0.0 {
                self.manual_until = ui.input(|i| i.time) + 4.0;
                if m.command {
                    let span0 = self.view_secs as f64 * SR;
                    let anchor = ui
                        .input(|i| i.pointer.hover_pos())
                        .map(|p| self.view_start + ((p.x - area.left()) / area.width()) as f64 * span0)
                        .unwrap_or(self.view_start);
                    let f = if dy > 0.0 { 1.0 / 1.2 } else { 1.2 };
                    let new_secs = (self.view_secs * f).clamp(1.0, 120.0);
                    self.view_start = (anchor - (anchor - self.view_start) * (new_secs / self.view_secs) as f64).max(0.0);
                    self.view_secs = new_secs;
                } else if m.shift {
                    self.center = (self.center + dy.signum() * 2.0).clamp(12.0, 116.0);
                } else {
                    self.view_start = (self.view_start - (dy + dx) as f64 * self.view_secs as f64 * SR / 600.0).max(0.0);
                }
            }
        }

        // Follow the music: turn the page when the position leaves the view.
        if let (true, true, Some(pp)) = (self.follow, running, play_pos) {
            let span = self.view_secs as f64 * SR;
            let pp = pp as f64;
            let idle = self.drag.is_none() && ui.input(|i| i.time) >= self.manual_until;
            if idle && (pp < self.view_start || pp > self.view_start + span * 0.9) {
                self.view_start = (pp - span * 0.05).max(0.0);
            }
        }
        let span = self.view_secs as f64 * SR;
        let vs = self.view_start;
        let x_of = |t: f64| area.left() + ((t - vs) / span) as f32 * area.width();
        let t_of = |x: f32| vs + ((x - area.left()) / area.width()) as f64 * span;
        let y_of = |m: f64| area.bottom() - ((m - lo as f64 + 0.5) as f32) * row_h;
        let m_of = |y: f32| ((area.bottom() - y) / row_h) as f64 + lo as f64 - 0.5;

        // Grid.
        for m in lo..hi {
            let y = y_of(m as f64);
            if is_black_key(m) {
                p.rect_filled(Rect::from_center_size(pos2(area.center().x, y), vec2(area.width(), row_h)), 0.0, Color32::from_rgb(23, 24, 31));
            }
            if m % 12 == 0 || row_h >= 12.0 {
                let c = if m % 12 == 0 { MUTED } else { Color32::from_rgb(96, 100, 114) };
                p.text(pos2(rect.left() + 6.0, y), Align2::LEFT_CENTER, note_name_ascii(m, notation), FontId::monospace(10.5), c);
            }
            if m % 12 == 0 {
                p.line_segment([pos2(area.left(), y + row_h / 2.0), pos2(area.right(), y + row_h / 2.0)], Stroke::new(1.0, LINE));
            }
        }
        let beat = self.beat();
        let mut k = (self.view_start / beat).floor() as i64;
        loop {
            let t = k as f64 * beat;
            if t > self.view_start + span {
                break;
            }
            let x = x_of(t);
            let bar = k.rem_euclid(4) == 0;
            p.line_segment(
                [pos2(x, area.top()), pos2(x, lane.bottom())],
                Stroke::new(1.0, if bar { Color32::from_rgb(44, 47, 58) } else { Color32::from_rgb(28, 30, 38) }),
            );
            if bar {
                p.text(
                    pos2(x + 3.0, area.top() + 2.0),
                    Align2::LEFT_TOP,
                    format!("{}", k / 4 + 1),
                    FontId::monospace(10.0),
                    Color32::from_rgb(96, 100, 114),
                );
            }
            k += 1;
        }
        // Loop and end markers.
        if let Some(l) = self.arr.loop_start {
            let x = x_of(l as f64);
            p.line_segment([pos2(x, area.top()), pos2(x, lane.bottom())], Stroke::new(2.0, YELLOW));
            p.text(pos2(x + 4.0, area.top() + 14.0), Align2::LEFT_TOP, tr("bucle"), FontId::proportional(11.0), YELLOW);
        }
        let xe = x_of(self.arr.end as f64);
        p.line_segment([pos2(xe, area.top()), pos2(xe, lane.bottom())], Stroke::new(2.0, RED));
        p.rect_filled(lane, 4.0, Color32::from_rgb(23, 24, 31));
        p.text(pos2(rect.left() + 6.0, lane.center().y), Align2::LEFT_CENTER, tr("perc."), FontId::monospace(10.5), MUTED);

        // Notes. Those sounding now are lit, and so is their row in the name column.
        let mut hits: Vec<(usize, Rect)> = Vec::new();
        let mut lit_rows: Vec<(i32, Color32)> = Vec::new();
        for (i, n) in self.arr.notes.iter().enumerate() {
            let (x0, x1) = (x_of(n.start as f64), x_of(n.end as f64).max(x_of(n.start as f64) + 3.0));
            if x1 < area.left() || x0 > area.right() {
                continue;
            }
            let perc = self.analysis.is_percussive(n);
            let r = if perc {
                let y = lane.top() + 3.0 + (n.voice as f32 % 4.0) * 5.0;
                Rect::from_min_max(pos2(x0, y), pos2(x1.max(x0 + 5.0), y + 4.0))
            } else {
                let m = self.midi(n).round();
                if m < lo as f64 || m >= hi as f64 {
                    continue;
                }
                let y = y_of(m);
                Rect::from_min_max(pos2(x0, y - row_h / 2.0 + 1.0), pos2(x1, y + row_h / 2.0 - 1.0))
            };
            let editable = self.editable(n);
            let sounding = play_pos.is_some_and(|pp| n.start <= pp && pp < n.end) && self.solo_part.is_none_or(|s| s == n.srcn);
            let mut col = CHANNELS[n.voice as usize];
            if !editable {
                col = dim(col, 0.3);
            }
            if sounding {
                p.rect_filled(r.expand(3.0), 5.0, col.gamma_multiply(0.35));
                p.rect_filled(r, 3.0, col.lerp_to_gamma(Color32::WHITE, 0.45));
                if !perc {
                    lit_rows.push((self.midi(n).round() as i32, CHANNELS[n.voice as usize]));
                }
            } else {
                p.rect_filled(r, 3.0, col);
            }
            if self.selected.contains(&i) {
                p.rect_stroke(r.expand(1.0), 3.0, Stroke::new(2.0, Color32::WHITE), egui::StrokeKind::Outside);
            }
            if !perc && row_h >= 11.0 && r.width() > 28.0 {
                p.text(
                    pos2(r.left() + 3.0, r.center().y),
                    Align2::LEFT_CENTER,
                    note_name_ascii(self.midi(n).round() as i32, notation),
                    FontId::proportional((row_h * 0.7).min(11.0)),
                    BG,
                );
            }
            if editable {
                hits.push((i, r));
            }
        }
        for (m, col) in &lit_rows {
            if *m < lo || *m >= hi {
                continue;
            }
            let y = y_of(*m as f64);
            let h = row_h.max(14.0) / 2.0;
            let key = Rect::from_min_max(pos2(rect.left() + 2.0, y - h + 0.5), pos2(area.left() - 3.0, y + h - 0.5));
            p.rect_filled(key, 3.0, *col);
            p.text(pos2(rect.left() + 6.0, y), Align2::LEFT_CENTER, note_name_ascii(*m, notation), FontId::monospace(10.5), BG);
        }
        if let Some(pp) = play_pos {
            let x = x_of(pp as f64);
            if x >= area.left() && x <= area.right() {
                p.line_segment([pos2(x, rect.top()), pos2(x, rect.bottom())], Stroke::new(2.0, Color32::WHITE));
            }
        }

        // Mouse editing.
        let pointer = ui.input(|i| i.pointer.interact_pos());
        let hit_at = |pos: egui::Pos2| hits.iter().rev().find(|(_, r)| r.expand(2.0).contains(pos)).copied();
        let ctrl = ui.input(|i| i.modifiers.command || i.modifiers.shift);
        if let Some(pos) = pointer {
            if let Some((_, r)) = hit_at(pos) {
                if (pos.x - r.right()).abs() < 6.0 {
                    ui.ctx().set_cursor_icon(egui::CursorIcon::ResizeHorizontal);
                } else if resp.hovered() {
                    ui.ctx().set_cursor_icon(egui::CursorIcon::Grab);
                }
            }
        }
        if resp.drag_started() {
            if let Some(pos) = resp.interact_pointer_pos() {
                match hit_at(pos) {
                    Some((i, r)) => {
                        if !self.selected.contains(&i) {
                            if !ctrl {
                                self.selected.clear();
                            }
                            self.selected.insert(i);
                        }
                        let kind = if (pos.x - r.right()).abs() < 6.0 { DragKind::Resize } else { DragKind::Move };
                        self.checkpoint();
                        let before = self.selected.iter().map(|&j| (j, self.arr.notes[j].clone())).collect();
                        self.drag = Some(Drag { kind, origin: pos, before, heard: 0 });
                    }
                    None => {
                        if !ctrl {
                            self.selected.clear();
                        }
                        self.drag = Some(Drag { kind: DragKind::Select, origin: pos, before: Vec::new(), heard: 0 });
                    }
                }
            }
        }
        let mut heard_pitch = None;
        if let (Some(d), Some(pos)) = (&self.drag, resp.interact_pointer_pos()) {
            let dt = t_of(pos.x) - t_of(d.origin.x);
            match d.kind {
                DragKind::Move => {
                    let dm = (m_of(pos.y) - m_of(d.origin.y)).round() as i32;
                    let r = 2f64.powf(dm as f64 / 12.0);
                    // Snap the moved group by its first note.
                    let first = d.before.iter().map(|(_, n)| n.start).min().unwrap_or(0) as f64;
                    let shift = self.snap(first + dt) - first;
                    let updates: Vec<(usize, u64, u64, u16)> = d
                        .before
                        .iter()
                        .map(|(j, n)| {
                            let start = (n.start as f64 + shift).max(0.0) as u64;
                            let pitch = if !n.noise && !self.analysis.is_percussive(n) {
                                ((n.pitch as f64 * r).round() as u16).clamp(1, 0x3FFF)
                            } else {
                                n.pitch
                            };
                            (*j, start, start + (n.end - n.start), pitch)
                        })
                        .collect();
                    for (j, start, end, pitch) in updates {
                        let m = &mut self.arr.notes[j];
                        m.start = start;
                        m.end = end;
                        m.pitch = pitch;
                    }
                    if dm != d.heard {
                        heard_pitch = Some(dm);
                    }
                    if dm != 0 || shift.abs() > 1.0 {
                        let (cnt, first_n) = (d.before.len(), d.before.first().map(|x| x.0));
                        if let Some(j) = first_n {
                            let n = &self.arr.notes[j];
                            self.status =
                                trf!("{cnt} nota(s) · {} · {}", cnt, note_name_ascii(self.midi(n).round() as i32, notation), format_time(n.start));
                        }
                    }
                }
                DragKind::Resize => {
                    let ends: Vec<(usize, u64)> =
                        d.before.iter().map(|(j, n)| (*j, self.snap(n.end as f64 + dt).max(n.start as f64 + SR / 64.0) as u64)).collect();
                    for (j, e) in ends {
                        self.arr.notes[j].end = e;
                    }
                }
                DragKind::Select => {
                    let sel = Rect::from_two_pos(d.origin, pos);
                    p.rect_filled(sel, 2.0, Color32::from_rgba_unmultiplied(76, 141, 255, 40));
                    p.rect_stroke(sel, 2.0, Stroke::new(1.0, ACCENT), egui::StrokeKind::Inside);
                }
            }
        }
        if let Some(dm) = heard_pitch {
            if let Some(d) = &mut self.drag {
                d.heard = dm;
                if let Some(n) = d.before.first().and_then(|(j, _)| self.arr.notes.get(*j)).cloned() {
                    self.hear_note(&n);
                }
            }
        }
        if resp.drag_stopped() {
            if let Some(d) = self.drag.take() {
                match d.kind {
                    DragKind::Select => {
                        if let Some(pos) = resp.interact_pointer_pos() {
                            let sel = Rect::from_two_pos(d.origin, pos);
                            for (i, r) in &hits {
                                if sel.intersects(*r) {
                                    self.selected.insert(*i);
                                }
                            }
                        }
                    }
                    _ => {
                        // Nothing moved: drop the undo step taken at drag start.
                        let unchanged = d.before.iter().all(|(j, n)| self.arr.notes[*j] == *n);
                        if unchanged {
                            self.undo.pop();
                        }
                        self.resort();
                    }
                }
            }
        }
        if resp.clicked() {
            if let Some(pos) = resp.interact_pointer_pos() {
                match hit_at(pos) {
                    Some((i, _)) => {
                        if ctrl {
                            if !self.selected.remove(&i) {
                                self.selected.insert(i);
                            }
                        } else {
                            self.selected = [i].into_iter().collect();
                        }
                        let n = &self.arr.notes[i];
                        self.status = trf!("Canal {} · {} · {} · SRC {}", n.voice + 1, note_name_ascii(self.midi(n).round() as i32, notation), format_time(n.start), format!("{:02X}", n.srcn));
                        let n = n.clone();
                        self.hear_note(&n);
                    }
                    None => self.selected.clear(),
                }
            }
        }
        if resp.double_clicked() {
            if let Some(pos) = resp.interact_pointer_pos() {
                if hit_at(pos).is_none() && area.contains(pos) {
                    let voice =
                        self.filter.unwrap_or_else(|| self.arr.notes.iter().find(|n| !self.analysis.is_percussive(n)).map(|n| n.voice).unwrap_or(0));
                    self.add_note(voice, m_of(pos.y).round() as i32, t_of(pos.x));
                }
            }
        }

        // ---- status line and instruments
        ui.horizontal(|ui| {
            let sel = self.selected.len();
            ui.label(RichText::new(trf!("{} notas · {sel} seleccionadas", self.arr.notes.len(), sel)).color(MUTED));
            ui.separator();
            ui.label(RichText::new(&self.status).color(YELLOW));
        });
        ui.label(
            RichText::new(tr("Doble clic: nueva nota · Arrastrar: mover (en el borde: alargar) · Arrastrar en vacío: seleccionar · Flechas: transponer/mover · Supr: borrar · Rueda: desplazar · Ctrl+rueda: zoom · Shift+rueda: tono"))
                .size(11.5)
                .color(MUTED),
        );
        ui.horizontal_wrapped(|ui| {
            caption(ui, tr("Instrumentos"));
            let mut srcns: Vec<u8> = self.arr.notes.iter().map(|n| n.srcn).collect();
            srcns.sort_unstable();
            srcns.dedup();
            for s in srcns {
                let info = self.analysis.samples.get(&s);
                let kind = info.and_then(|i| i.instrument).map(|g| format!("{} · ", g.label())).unwrap_or_default();
                let label = match info.and_then(|i| i.base_hz) {
                    Some(hz) if !info.map(|i| i.percussive).unwrap_or(false) => {
                        format!("{kind}SRC {s:02X} · {}", note_name_ascii(spcdeck_engine::spc_tools::notes::hz_to_midi(hz).round() as i32, notation))
                    }
                    _ if !kind.is_empty() => format!("{kind}SRC {s:02X}"),
                    _ => trf!("SRC {s} · perc.", s = format!("{:02X}", s)),
                };
                let heard = self.part_start(s, 0);
                let label = match heard {
                    Some(t) => format!("{label} · {}", format_time(t)),
                    None => label,
                };
                if ui.small_button("\u{f04b}").on_hover_text(trf!("Escuchar el instrumento SRC {s}", s = format!("{:02X}", s))).clicked() {
                    let noise = self.arr.notes.iter().find(|n| n.srcn == s).map(|n| n.noise).unwrap_or(false);
                    self.hear_instrument(s, noise);
                }
                let text = RichText::new(format!("\u{f1de}  {label}"));
                let (text, tip) = match heard {
                    Some(_) => (text, tr("Forma de onda, BRR, envolvente y automatización. La hora es donde empieza a sonar")),
                    None => (
                        text.color(MUTED),
                        tr("El juego enciende este instrumento pero lo corta al instante: en la canción no se oye. Puedes abrirlo y tocarlo igualmente"),
                    ),
                };
                if ui.button(text).on_hover_text(tip).clicked() {
                    self.inspector = Some(crate::inspector::Inspector::new(self, s));
                }
            }
        });
        if let Some(mut panel) = self.inspector.take() {
            if panel.ui(ui.ctx(), self, &mut action, notation) {
                self.inspector = Some(panel);
            }
        }
        if let (EditorAction::None, Some(pcm)) = (&action, self.pending_audition.take()) {
            action = EditorAction::Audition(pcm);
        }
        action
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use spcdeck_engine::spc_core::demo::{demo_spc, DEMO_MELODY};
    use spcdeck_engine::spc_tools::{analyze, AnalysisOptions};

    fn editor() -> Editor {
        let song = Arc::new(Song { path: None, display_name: "demo".into(), spc: demo_spc() });
        let a = Arc::new(analyze(&song.spc, &AnalysisOptions::default()));
        Editor::new(song, a)
    }

    #[test]
    fn clipboard_retunes_without_rounding_and_keeps_relative_times() {
        let mut e = editor();
        e.select_first(0, 2);
        e.arr.notes[*e.selected.first().unwrap()].pitch += 17;
        let copied = e.copy_notes();
        let src = copied[0].note.srcn;
        let mut target = editor();
        Arc::make_mut(&mut target.analysis).tuning_offsets.insert(src, 12.);
        target.arr.notes.clear();
        target.view_start = 32000.;
        target.filter = Some(4);
        target.paste_notes(&copied);
        assert_eq!(target.arr.notes.len(), 2);
        for (n, c) in target.arr.notes.iter().zip(&copied) {
            assert_eq!(n.voice, 4);
            assert_eq!(n.start, 32000 + c.note.start - copied[0].note.start);
            assert_eq!(n.end - n.start, c.note.end - c.note.start);
            assert!((n.pitch * 2).abs_diff(c.note.pitch) <= 1);
        }
        target.undo();
        assert!(target.arr.notes.is_empty());
        Arc::make_mut(&mut target.analysis).tuning_offsets.insert(src, -96.);
        Arc::make_mut(&mut target.analysis).notes.retain(|n| n.srcn == src);
        target.paste_notes(&copied);
        assert!(target.arr.notes.is_empty() && target.status.contains("omitidas"));
        target.redo();
        assert_eq!(target.arr.notes.len(), 2);
    }

    #[test]
    fn sampled_percussion_is_not_confused_with_a_melody() {
        let mut ed = editor();
        let src = ed.analysis.notes.iter().find(|n| n.voice == 0).unwrap().srcn;
        Arc::make_mut(&mut ed.analysis).samples.get_mut(&src).unwrap().percussive = true;
        ed.draw_instrument = Some((src, false));
        ed.add_note(4, 90, 0.);
        let copied = ed.copy_notes();
        assert!(copied[0].percussion && !copied[0].note.noise);
        let mut dest = editor();
        dest.arr.notes.clear();
        dest.paste_notes(&copied);
        assert!(dest.analysis.is_percussive(&dest.arr.notes[0]));
    }

    #[test]
    fn transpose_delete_duplicate_add_undo() {
        let mut e = editor();
        let total = e.arr.notes.len();
        e.select_first(0, 1);
        let i = *e.selected.iter().next().unwrap();
        let before = e.midi(&e.arr.notes[i]).round() as i32;
        assert_eq!(before, DEMO_MELODY[0][0] as i32);
        e.transpose(2);
        assert_eq!(e.midi(&e.arr.notes[i]).round() as i32, before + 2);
        e.transpose(-12);
        assert_eq!(e.midi(&e.arr.notes[i]).round() as i32, before - 10);
        e.undo();
        e.undo();
        assert_eq!(e.midi(&e.arr.notes[i]).round() as i32, before);
        e.select_first(0, 1); // undo clears the selection
        e.duplicate_selected();
        assert_eq!(e.arr.notes.len(), total + 1);
        e.delete_selected();
        assert_eq!(e.arr.notes.len(), total);
        e.add_note(0, 60, 16000.0); // in the intro, where channel 1 is silent
        assert_eq!(e.arr.notes.len(), total + 1);
        let added = &e.arr.notes[*e.selected.iter().next().unwrap()];
        assert_eq!(e.midi(added).round() as i32, 60);
        // Notes stay sorted after edits.
        assert!(e.arr.notes.windows(2).all(|w| w[0].start <= w[1].start));
        // And the result builds and plays the new note.
        let spc = e.build().unwrap();
        let back = analyze(&spc, &AnalysisOptions::default());
        assert!(back.notes.iter().any(|n| n.voice == 0 && back.note_number(n) == 60 && n.start.abs_diff(16000) < 400));
    }
}

impl Editor {
    fn copy_notes(&self) -> Vec<CopiedNote> {
        self.selected
            .iter()
            .filter_map(|i| self.arr.notes.get(*i))
            .map(|n| CopiedNote {
                note: n.clone(),
                hz: self.analysis.base_hz(n.srcn) * n.pitch as f64 / 4096.,
                percussion: self.analysis.is_percussive(n),
            })
            .collect()
    }

    fn paste_notes(&mut self, clipboard: &[CopiedNote]) {
        let Some(from) = clipboard.iter().map(|c| c.note.start).min() else {
            return;
        };
        let offset = self.snap(self.view_start) as u64;
        let bank = import::instruments(&self.analysis);
        let mut added = Vec::new();
        for c in clipboard {
            let n = &c.note;
            let voice = self.filter.unwrap_or(n.voice);
            let start = n.start - from + offset;
            let end = n.end - from + offset;
            if end > 32000 * 7201 {
                continue;
            }
            // Keep the original patch if available. Otherwise try the target
            // channel first, then other samples that can reproduce the pitch.
            let target = bank
                .iter()
                .filter(|i| i.percussion == c.percussion || (n.drum_key.is_some() && i.attack.srcn == n.srcn))
                .filter_map(|i| {
                    let t = &i.attack;
                    let pitch = if c.percussion {
                        if t.srcn == n.srcn && t.noise == n.noise {
                            n.pitch
                        } else {
                            t.pitch
                        }
                    } else {
                        import::pitch_for_hz(c.hz, self.analysis.base_hz(t.srcn))?
                    };
                    let score = ((t.srcn, t.noise) != (n.srcn, n.noise), t.voice != voice, t.noise != n.noise, t.srcn);
                    Some((score, t, pitch))
                })
                .min_by_key(|x| x.0);
            if let Some((_, t, pitch)) = target {
                added.push(NoteEvent { voice, pitch, start, end, srcn: t.srcn, noise: t.noise, ..n.clone() });
            }
        }
        let count = added.len();
        if count > 0 {
            self.checkpoint();
            self.selected = (self.arr.notes.len()..self.arr.notes.len() + count).collect();
            self.arr.notes.extend(added);
            self.resort();
        }
        self.status = if count == clipboard.len() {
            trf!("{count} notas pegadas con la afinación del banco de destino", count)
        } else {
            trf!("{count} pegadas · {} omitidas por rango, instrumento o duración", count, clipboard.len() - count)
        };
    }

    fn studio_tools(&mut self, ui: &mut egui::Ui, clipboard: &mut Vec<CopiedNote>) {
        ui.horizontal_wrapped(|ui| {
            let b = *self.budget.get_or_insert_with(|| spcdeck_engine::spc_tools::arrange::memory_budget(&self.base.spc, &self.arr));
            let color = if b.needed > b.available { RED } else { GREEN };
            ui.add(egui::ProgressBar::new(b.needed as f32 / b.available.max(1) as f32).desired_width(186.).fill(dim(color, 0.52)).text(trf!("\u{f2db}  {} / {} KiB", format!("{:.1}", b.needed as f32 / 1024.), format!("{:.1}", b.available as f32 / 1024.))))
            .on_hover_text(trf!("Espacio contiguo para la secuencia SPC. Compresión · {} bytes ahorrados", b.saved));
            if b.needed > b.available {
                ui.colored_label(RED, tr("No cabe en SPC"));
            }
            if ui.button(tr("\u{f56f}  Importar MIDI…")).on_hover_text(tr("Revisa las voces y las notas omitidas antes de reemplazar el arreglo")).clicked()
            {
                if let Some(path) = rfd::FileDialog::new().add_filter("MIDI", &["mid", "midi"]).pick_file() {
                    if let Err(e) = self.open_midi(&path) {
                        self.status = e;
                    }
                }
            }
            let shortcut = |key| self.midi_preview.is_none() && ui.input(|i| i.modifiers.command && i.key_pressed(key));
            let copy = shortcut(Key::C);
            let paste = shortcut(Key::V);
            if (ui.button(tr("\u{f0c5}  Copiar")).clicked() || copy) && !self.selected.is_empty() {
                *clipboard = self.copy_notes();
                self.status = trf!("{} notas copiadas", clipboard.len());
            }
            if (ui.button(tr("\u{f0ea}  Pegar")).on_hover_text(tr("Pega desde el inicio de la vista en el canal elegido o los originales")).clicked()
                || paste)
                && !clipboard.is_empty()
            {
                self.paste_notes(clipboard);
            }
            if ui.button(tr("\u{f0c4}  Conservar vista")).on_hover_text(tr("Recorta el arreglo a la zona visible. Se puede deshacer.")).clicked() {
                let start = self.view_start as u64;
                let end = start + (self.view_secs as f64 * SR) as u64;
                self.checkpoint();
                self.arr.notes.retain(|n| n.end > start && n.start < end);
                for n in &mut self.arr.notes {
                    n.start = n.start.saturating_sub(start);
                    n.end = n.end.min(end) - start;
                }
                self.arr.end = end - start;
                self.arr.loop_start = None;
                self.selected.clear();
                self.view_start = 0.;
            }
            if ui.button(tr("\u{f1de}  Instrumento")).clicked() {
                let src = self
                    .selected
                    .first()
                    .and_then(|i| self.arr.notes.get(*i))
                    .or_else(|| self.arr.notes.first())
                    .or_else(|| self.analysis.notes.first())
                    .map(|n| n.srcn);
                if let Some(s) = src {
                    self.inspector = Some(crate::inspector::Inspector::new(self, s));
                }
            }
            if ui.button(tr("\u{f1c1}  Partitura")).clicked() {
                if let Some(p) = rfd::FileDialog::new().add_filter(tr("MusicXML"), &["musicxml"]).add_filter("PDF", &["pdf"]).save_file() {
                    let mut a = Analysis::from_notes(self.arr.notes.clone(), self.analysis.samples.clone(), self.analysis.tuning_offsets.clone());
                    a.bpm = self.analysis.bpm;
                    self.status = match spcdeck_engine::spc_tools::score::save(&p, &self.base.title(), &a, 0) {
                        Ok(_) => trf!("Guardado · {}", p.display()),
                        Err(e) => e.to_string(),
                    };
                }
            }
        });
    }
}
