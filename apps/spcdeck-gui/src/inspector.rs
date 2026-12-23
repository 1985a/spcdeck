use spcdeck_i18n::{tr, trf};
use crate::{
    editor::{Editor, EditorAction},
    theme::*,
};
use eframe::egui::{self, pos2, vec2, Stroke};
use spcdeck_engine::{
    spc_core::brr::{self, DecodedSample},
    spc_tools::{
        analysis::Modulation,
        instrument::{InstrumentGuess, InstrumentKind::*},
        import,
        notes::{is_black_key, midi_to_hz, note_name_ascii},
        Notation, NoteEvent,
    },
};
use std::sync::Arc;

pub struct Inspector {
    src: u8,
    sample: DecodedSample,
    gain: f32,
    reverse: bool,
    end: usize,
    looped: bool,
    lp: usize,
    adsr: [u8; 4],
    motion: Modulation,
    only: bool,
    echo: bool,
    volume: u8,
    /// The note the keyboard plays from (its voice, volume and registers).
    template: NoteEvent,
    /// Lowest key shown on the keyboard.
    low_key: i32,
    /// Key clicked last and when (egui seconds), to light it while it sounds.
    pressed: Option<(i32, f64)>,
}
impl Inspector {
    pub fn new(ed: &Editor, src: u8) -> Self {
        let bank = &ed.base.spc;
        let dir = ed.arr.globals.dir as usize * 256 + src as usize * 4;
        let word = |i: usize| u16::from_le_bytes([bank.ram[i & 65535], bank.ram[(i + 1) & 65535]]);
        let sample = brr::decode_sample(&bank.ram, word(dir), word(dir + 2), 4096);
        let selected = ed.selected.iter().filter_map(|i| ed.arr.notes.get(*i)).find(|n| n.srcn == src);
        let n = selected.or_else(|| ed.arr.notes.iter().find(|n| n.srcn == src)).cloned().unwrap_or(NoteEvent {
            volume: 100,
            adsr1: 0x8f,
            adsr2: 0xe0,
            ..Default::default()
        });
        let adsr = [n.adsr1 & 15, (n.adsr1 >> 4) & 7, n.adsr2 >> 5, n.adsr2 & 31];
        // Start the keyboard on the C at or below the instrument's usual notes.
        let usual = ed
            .arr
            .notes
            .iter()
            .filter(|m| m.srcn == src && Editor::audible(m) && !ed.analysis.is_percussive(m))
            .map(|m| ed.analysis.note_number(m))
            .min()
            .unwrap_or(60);
        let low_key = (usual.div_euclid(12) * 12).clamp(12, 96);
        Self {
            src,
            end: sample.pcm.len() / 16,
            lp: sample.loop_start.unwrap_or(0) / 16,
            looped: sample.loop_start.is_some(),
            sample,
            gain: 1.,
            reverse: false,
            adsr,
            motion: n.automation.clone(),
            only: selected.is_some(),
            volume: n.volume,
            echo: n.echo,
            template: NoteEvent { srcn: src, keyed: true, ..n },
            low_key,
            pressed: None,
        }
    }
    fn apply_pcm(&self, ed: &mut Editor) -> Result<(), String> {
        let mut pcm: Vec<_> = self.sample.pcm[..self.end * 16].iter().map(|s| (*s as f32 * self.gain) as i16).collect();
        if self.reverse {
            pcm.reverse();
        }
        let (bytes, lp) = brr::encode(&pcm, self.looped.then_some(self.lp * 16));
        if bytes.len() > self.sample.pcm.len() / 16 * 9 {
            return Err(tr("La muestra no cabe en el espacio original").into());
        }
        let dir = ed.arr.globals.dir as usize * 256;
        let entry = (dir + self.src as usize * 4) & 65535;
        let mut others: Vec<u8> = ed.analysis.samples.keys().copied().chain(ed.arr.notes.iter().map(|n| n.srcn)).filter(|s| *s != self.src).collect();
        others.sort_unstable();
        others.dedup();
        let ram = &ed.base.spc.ram;
        let mut map = spcdeck_engine::spc_tools::arrange::RamMap::new(ram, &ed.arr.globals, &others);
        map.reserve(dir, (self.src as usize + 1) * 4);
        let mut at = self.sample.start_addr as usize;
        if !map.is_free(at, bytes.len()) {
            // Another SRC or its loop uses these bytes. Copy on write, only redirect our entry.
            map.reserve(at, self.sample.pcm.len() / 16 * 9);
            map.reserve_nonzero(ram);
            let (free, size) = map.largest_free();
            if size < bytes.len() {
                return Err(tr("No hay espacio para separar esta muestra sin alterar el banco").into());
            }
            at = free;
        }
        ed.checkpoint();
        let bank = &mut Arc::make_mut(&mut ed.base).spc;
        bank.ram[at..at + bytes.len()].copy_from_slice(&bytes);
        bank.ram[entry..entry + 2].copy_from_slice(&(at as u16).to_le_bytes());
        bank.ram[entry + 2..entry + 4].copy_from_slice(&((at + lp) as u16).to_le_bytes());
        Self::refresh(ed, self.src);
        Ok(())
    }
    pub(crate) fn refresh(ed: &mut Editor, src: u8) {
        let updated = Self::new(ed, src).sample;
        if let Some(info) = Arc::make_mut(&mut ed.analysis).samples.get_mut(&src) {
            info.length = updated.pcm.len();
            info.looped = updated.loop_start.is_some();
            (info.base_hz, info.confidence) = spcdeck_engine::spc_tools::analysis::estimate_base_hz(&updated);
        }
    }

    #[cfg(test)]
    pub(crate) fn test_recode(ed: &mut Editor) -> Result<(), String> {
        let mut ins = Self::new(ed, 0);
        ins.end = 1;
        ins.gain = 0.5;
        ins.reverse = true;
        ins.looped = true;
        ins.lp = 0;
        ins.apply_pcm(ed)
    }
    /// The note `key` (MIDI) with the envelope and volume being edited here.
    fn key_note(&self, ed: &Editor, key: i32) -> Option<NoteEvent> {
        let mut n = self.template.clone();
        if !ed.analysis.is_percussive(&n) {
            n.pitch = import::pitch_for_hz(midi_to_hz(key as f64), ed.analysis.base_hz(self.src))?;
        }
        let [a, d, s, r] = self.adsr;
        n.adsr1 = 128 | d << 4 | a;
        n.adsr2 = s << 5 | r;
        let scale = self.volume as f32 / n.volume.max(1) as f32;
        n.vol_l = (n.vol_l as f32 * scale).clamp(-128., 127.) as i8;
        n.vol_r = (n.vol_r as f32 * scale).clamp(-128., 127.) as i8;
        // Half a second, so the decay and release can be heard.
        n.start = 0;
        n.end = 16000;
        Some(n)
    }

    /// Two octaves of piano keys; returns the key clicked. `used`: keys the part
    /// plays somewhere in the song; `lit`: keys sounding now.
    fn keyboard(&self, ui: &mut egui::Ui, notation: Notation, used: &std::collections::BTreeSet<i32>, lit: &std::collections::BTreeSet<i32>, color: egui::Color32) -> Option<i32> {
        let keys = 24;
        let whites: Vec<i32> = (self.low_key..self.low_key + keys + 1).filter(|k| !is_black_key(*k)).collect();
        let (r, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 86.), egui::Sense::click());
        let p = ui.painter();
        let w = r.width() / whites.len() as f32;
        let mut rects = Vec::new();
        for (i, k) in whites.iter().enumerate() {
            let kr = egui::Rect::from_min_size(pos2(r.left() + i as f32 * w, r.top()), vec2(w - 1., r.height()));
            rects.push((*k, kr, false));
        }
        for (i, k) in whites.iter().enumerate() {
            if is_black_key(k + 1) && i + 1 < whites.len() {
                let x = r.left() + (i + 1) as f32 * w - w * 0.3;
                rects.push((k + 1, egui::Rect::from_min_size(pos2(x, r.top()), vec2(w * 0.6, r.height() * 0.6)), true));
            }
        }
        let hover = resp.hover_pos();
        let hit = |pos: egui::Pos2| rects.iter().rev().find(|(_, kr, _)| kr.contains(pos)).map(|x| x.0);
        let under = hover.and_then(hit);
        for (k, kr, black) in &rects {
            let fill = if lit.contains(k) {
                color
            } else if under == Some(*k) {
                ACCENT
            } else if *black {
                egui::Color32::from_rgb(28, 30, 38)
            } else {
                egui::Color32::from_rgb(222, 224, 230)
            };
            p.rect_filled(*kr, 3., fill);
            // A bar at the bottom of every key the part uses in the song.
            if used.contains(k) && !lit.contains(k) {
                let bar = egui::Rect::from_min_max(pos2(kr.left() + 2., kr.bottom() - 7.), pos2(kr.right() - 2., kr.bottom() - 2.));
                p.rect_filled(bar, 2., color);
            }
            if !black && k % 12 == 0 {
                p.text(
                    pos2(kr.center().x, kr.bottom() - 4.),
                    egui::Align2::CENTER_BOTTOM,
                    note_name_ascii(*k, notation),
                    egui::FontId::monospace(10.),
                    BG,
                );
            }
        }
        if resp.clicked() {
            return resp.interact_pointer_pos().and_then(hit);
        }
        None
    }

    pub fn ui(&mut self, ctx: &egui::Context, ed: &mut Editor, action: &mut EditorAction, notation: Notation) -> bool {
        let mut open = true;
        let mut done = false;
        egui::Window::new(trf!("\u{f1de}  Instrumento · SRC {}", format!("{:02X}", self.src)))
            .default_pos(ctx.content_rect().center() - vec2(282., (ctx.content_rect().height() / 2. - 20.).min(365.)))
            .default_size(vec2(550., 736.))
            .fade_in(false)
            .open(&mut open)
            .vscroll(true)
            .show(ctx, |ui| {
                ui.horizontal_wrapped(|ui| {
                    ui.label(tr("Instrumento MIDI"));
                    let kind = ed.analysis.instrument_of(self.src).map(|g| g.kind);
                    egui::ComboBox::from_id_salt("kind").selected_text(kind.map(|k| k.name()).unwrap_or(tr("Automático"))).show_ui(ui, |ui| {
                        for k in [
                            Piano, Plucked, Harp, Bells, Organ, Strings, Choir, Brass, Flute, Clarinet, Reed, SynthLead, Bass, Kick, Snare, Tom,
                            HiHat, Cymbal, Percussion,
                        ] {
                            if ui.selectable_label(kind == Some(k), k.name()).clicked() {
                                ed.checkpoint();
                                if let Some(s) = Arc::make_mut(&mut ed.analysis).samples.get_mut(&self.src) {
                                    s.instrument = Some(InstrumentGuess { kind: k, confidence: 1. });
                                    s.percussive = k.is_drum();
                                }
                            }
                        }
                    });
                    if ui.button(tr("\u{f56f}  Reemplazar WAV")).clicked() {
                        *action = EditorAction::ReplaceSample(self.src);
                        done = true;
                    }
                });
                ui.separator();
                ui.heading(tr("\u{f11c}  Tocar"));
                ui.horizontal_wrapped(|ui| {
                    let has_part = ed.part_start(self.src, 0).is_some();
                    let tip = if has_part {
                        tr("Suena solo lo que toca este instrumento, desde su primera nota a partir de la vista del editor")
                    } else {
                        tr("En la canción este instrumento no llega a oírse: el juego lo enciende y lo corta al instante")
                    };
                    if ui
                        .add_enabled(has_part, egui::Button::new(egui::RichText::new(tr("\u{f04b}  Escuchar su parte")).strong().color(BG)).fill(GREEN))
                        .on_hover_text(tip)
                        .on_disabled_hover_text(tip)
                        .clicked()
                    {
                        if let Some((song, start)) = ed.listen_only(self.src) {
                            ed.status = trf!("Parte de SRC {} desde {}", format!("{:02X}", self.src), spcdeck_engine::format_time(start));
                            *action = EditorAction::Play(song, start);
                        }
                    }
                    if ui.button(tr("\u{f1da}  Toda la edición")).on_hover_text(tr("Vuelve a escuchar todos los instrumentos")).clicked() {
                        let song = ed.listen();
                        *action = EditorAction::Play(song, ed.view_start());
                    }
                    ui.separator();
                    if ui.small_button("\u{f060}").on_hover_text(tr("Una octava más grave")).clicked() {
                        self.low_key = (self.low_key - 12).max(12);
                    }
                    ui.label(egui::RichText::new(format!("{} – {}", note_name_ascii(self.low_key, notation), note_name_ascii(self.low_key + 24, notation))).monospace());
                    if ui.small_button("\u{f061}").on_hover_text(tr("Una octava más aguda")).clicked() {
                        self.low_key = (self.low_key + 12).min(96);
                    }
                });
                let pitched: Vec<&NoteEvent> =
                    ed.arr.notes.iter().filter(|n| n.srcn == self.src && Editor::audible(n) && !ed.analysis.is_percussive(n)).collect();
                let used: std::collections::BTreeSet<i32> = pitched.iter().map(|n| ed.analysis.note_number(n)).collect();
                let mut lit: std::collections::BTreeSet<i32> = match ed.play_pos {
                    Some(pos) => pitched.iter().filter(|n| n.start <= pos && pos < n.end).map(|n| ed.analysis.note_number(n)).collect(),
                    None => Default::default(),
                };
                let now = ui.input(|i| i.time);
                if let Some((k, t)) = self.pressed {
                    if now - t < 0.5 {
                        lit.insert(k);
                        ui.ctx().request_repaint_after(std::time::Duration::from_millis(60));
                    }
                }
                let voice = pitched.first().map(|n| n.voice).unwrap_or(self.template.voice) as usize;
                let color = crate::theme::CHANNELS[voice % 8];
                if let (Some(lo), Some(hi)) = (used.first(), used.last()) {
                    let outside = used.iter().filter(|k| **k < self.low_key || **k > self.low_key + 24).count();
                    let mut text = trf!("En la canción toca de {} a {}", note_name_ascii(*lo, notation), note_name_ascii(*hi, notation));
                    if outside > 0 {
                        let what = if outside == 1 { tr("1 nota fuera").to_string() } else { trf!("{outside} notas fuera", outside) };
                        text += &trf!(" · {what} de estas dos octavas", what);
                    }
                    ui.label(egui::RichText::new(text).size(11.5).color(color));
                }
                if let Some(key) = self.keyboard(ui, notation, &used, &lit, color) {
                    self.pressed = Some((key, now));
                    match self.key_note(ed, key) {
                        Some(n) => {
                            ed.play_note(&n);
                            ed.status = format!("SRC {:02X} · {}", self.src, note_name_ascii(key, notation));
                        }
                        None => ed.status = tr("Esa altura no cabe en el registro de tono del chip con esta muestra").into(),
                    }
                }
                ui.label(
                    egui::RichText::new(tr("Pulsa las teclas para tocar el instrumento con la envolvente y el volumen de abajo, antes de aplicarlos. Las barras de color marcan las notas que usa en la canción y las teclas se encienden cuando suenan."))
                        .size(11.5)
                        .color(MUTED),
                );
                ui.separator();
                ui.label(trf!("Forma de onda BRR   ·   {} muestras a 32 kHz", self.sample.pcm.len()));
                let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), 96.), egui::Sense::hover());
                let p = ui.painter();
                p.rect_filled(r, 6., BG);
                let len = self.end * 16;
                let n = r.width().max(2.) as usize;
                p.hline(r.x_range(), r.center().y, Stroke::new(1., LINE));
                let mut line = Vec::with_capacity(n);
                for i in 0..n {
                    let j = if self.reverse { n - 1 - i } else { i };
                    let part = &self.sample.pcm[j * len / n..((j + 1) * len / n).max(j * len / n + 1)];
                    let x = r.left() + i as f32;
                    let y = |s: i16| r.center().y - (s as f32 / 32768. * self.gain).clamp(-1., 1.) * 45.;
                    line.push(pos2(x, y(part[0])));
                    let low = y(*part.iter().min().unwrap());
                    let high = y(*part.iter().max().unwrap());
                    p.vline(x, high.min(r.center().y)..=low.max(r.center().y), Stroke::new(1., GREEN.gamma_multiply(0.24)));
                    if low - high > 1. {
                        p.vline(x, high..=low, Stroke::new(1., GREEN));
                    }
                }
                p.add(egui::Shape::line(line, Stroke::new(1.75, GREEN)));
                if self.looped {
                    let x = r.left() + r.width() * self.lp as f32 / self.end as f32;
                    p.vline(x, r.y_range(), Stroke::new(2., YELLOW));
                }
                ui.horizontal_wrapped(|ui| {
                    ui.add(egui::Slider::new(&mut self.gain, 0.0..=2.0).text(tr("Ganancia")));
                    ui.checkbox(&mut self.reverse, tr("Invertir onda"));
                    ui.checkbox(&mut self.looped, tr("Bucle"));
                });
                ui.add(egui::Slider::new(&mut self.end, 1..=self.sample.pcm.len() / 16).text(tr("Fin en bloques")));
                self.lp = self.lp.min(self.end - 1);
                if self.looped {
                    ui.add(egui::Slider::new(&mut self.lp, 0..=self.end - 1).text(tr("Inicio del bucle")));
                }
                if ui.button(tr("\u{f0c7}  Recodificar BRR en el proyecto")).clicked() {
                    match self.apply_pcm(ed) {
                        Ok(()) => {
                            ed.status = tr("Muestra actualizada").into();
                            done = true;
                        }
                        Err(s) => ed.status = s,
                    }
                }
                ui.separator();
                ui.heading(tr("\u{f201}  Envolvente ADSR"));
                let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 64.), egui::Sense::hover());
                let p = ui.painter();
                p.rect_filled(rect, 5., BG);
                let point = |x: f32, y: f32| pos2(rect.left() + x * rect.width(), rect.bottom() - 4. - y * 56.);
                let [a, d, s, r] = self.adsr;
                let attack = (16 - a) as f32 / 60.;
                let decay = attack + (8 - d) as f32 / 30.;
                let level = (s + 1) as f32 / 8.;
                p.add(egui::Shape::line(
                    vec![point(0., 0.), point(attack, 1.), point(decay, level), point(0.94, level * (1. - r as f32 / 31.)), point(1., 0.)],
                    Stroke::new(2., ACCENT),
                ));
                egui::Grid::new("adsr grid").num_columns(2).show(ui, |ui| {
                    for (i, (label, max)) in [(tr("Ataque"), 15), (tr("Decaimiento"), 7), (tr("Sostenido"), 7), (tr("Tasa de caída"), 31)].into_iter().enumerate() {
                        ui.add(egui::Slider::new(&mut self.adsr[i], 0..=max).text(label));
                        if i % 2 == 1 {
                            ui.end_row();
                        }
                    }
                });
                ui.horizontal_wrapped(|ui| {
                    ui.add(egui::Slider::new(&mut self.volume, 0..=127).text(tr("Volumen")));
                    ui.checkbox(&mut self.echo, tr("Eco"));
                    ui.checkbox(&mut self.motion.fade, tr("Fundido"));
                    ui.checkbox(&mut self.motion.echo_toggle, tr("Alternar eco a mitad"));
                });
                ui.add(egui::Slider::new(&mut self.motion.glide, -12..=12).text(tr("Deslizamiento (semitonos)")));
                ui.add(egui::Slider::new(&mut self.motion.vibrato, 0..=100).text(tr("Vibrato (centésimas, 5 Hz)")));
                ui.checkbox(&mut self.only, tr("Solo notas seleccionadas de este instrumento"));
                if ui.button(tr("\u{f00c}  Aplicar envolvente y efectos")).clicked() {
                    ed.checkpoint();
                    for (i, n) in ed.arr.notes.iter_mut().enumerate() {
                        if n.srcn != self.src || (self.only && !ed.selected.contains(&i)) {
                            continue;
                        }
                        let [a, d, s, r] = self.adsr;
                        n.adsr1 = 128 | d << 4 | a;
                        n.adsr2 = s << 5 | r;
                        n.echo = self.echo;
                        n.automation = self.motion.clone();
                        let scale = self.volume as f32 / n.volume.max(1) as f32;
                        n.volume = self.volume;
                        n.vol_l = (n.vol_l as f32 * scale) as i8;
                        n.vol_r = (n.vol_r as f32 * scale) as i8;
                    }
                    ed.status = tr("Envolvente y automatización actualizadas").into();
                    done = true;
                }
            });
        open && !done
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use spcdeck_engine::spc_core::demo::demo_spc;
    use spcdeck_engine::spc_tools::{analyze, AnalysisOptions};
    use spcdeck_engine::Song;

    fn editor() -> Editor {
        let song = Arc::new(Song { path: None, display_name: "demo".into(), spc: demo_spc() });
        let a = Arc::new(analyze(&song.spc, &AnalysisOptions::default()));
        Editor::new(song, a)
    }

    #[test]
    fn hearing_one_part_keeps_the_arrangement() {
        let mut ed = editor();
        let src = ed.arr.notes.iter().find(|n| !ed.analysis.is_percussive(n)).unwrap().srcn;
        let before = ed.arr.notes.clone();
        let (song, start) = ed.listen_only(src).expect("the part has notes");
        assert!(ed.arr.notes.iter().any(|n| n.srcn == src && n.start >= start && Editor::audible(n)));
        assert_eq!(ed.arr.notes, before);
        assert!(ed.stale, "exports must rebuild the whole project");
        assert!(ed.preview.as_ref().is_some_and(|p| Arc::ptr_eq(p, &song)));
        assert!(ed.listen_only(0xEE).is_none());
    }

    #[test]
    fn keyboard_plays_the_instrument_an_octave_apart() {
        let ed = editor();
        let src = ed.arr.notes.iter().find(|n| !ed.analysis.is_percussive(n)).unwrap().srcn;
        let ins = Inspector::new(&ed, src);
        assert_eq!(ins.low_key % 12, 0);
        let a = ins.key_note(&ed, 60).unwrap();
        let b = ins.key_note(&ed, 72).unwrap();
        assert_eq!(a.srcn, src);
        assert!((b.pitch as f64 / a.pitch as f64 - 2.0).abs() < 0.01, "{} {}", a.pitch, b.pitch);
        assert_eq!(a.adsr1 & 0x80, 0x80, "the envelope being edited is used");
        assert!(!spcdeck_engine::audition::render_note(&ed.base.spc, &a, a.pitch).iter().all(|s| *s == 0));
    }

    #[test]
    fn cut_key_ons_do_not_count_as_a_part() {
        let mut ed = editor();
        let template = ed.arr.notes.iter().find(|n| !ed.analysis.is_percussive(n)).unwrap().clone();
        // An instrument the game only keys on and cuts at once.
        ed.arr.notes.push(NoteEvent { srcn: 0x7E, start: 0, end: 0, ..template.clone() });
        assert_eq!(ed.part_start(0x7E, 0), None);
        assert!(ed.listen_only(0x7E).is_none());
        // A cut key-on at the start and the real part later: start at the later one.
        ed.arr.notes.push(NoteEvent { srcn: 0x7D, start: 0, end: 0, ..template.clone() });
        ed.arr.notes.push(NoteEvent { srcn: 0x7D, start: 320_000, end: 330_000, ..template.clone() });
        assert_eq!(ed.part_start(0x7D, 0), Some(320_000));
        assert_eq!(ed.part_start(0x7D, 400_000), Some(320_000), "nothing after the view: its first note");
        let (_, start) = ed.listen_only(0x7D).unwrap();
        assert_eq!(start, 320_000 - 8_000);
        assert!(ed.play_pos.is_none());
    }

    /// SPCDECK_PROBE="a.spc;b.spc": every part that has audible notes is heard
    /// when "Escuchar su parte" starts it.
    #[test]
    #[ignore]
    fn every_audible_part_sounds() {
        let Ok(list) = std::env::var("SPCDECK_PROBE") else { return };
        for path in list.split(';') {
            let spc = spcdeck_engine::spc_core::SpcFile::parse(&std::fs::read(path).unwrap()).unwrap();
            let song = Arc::new(Song { path: None, display_name: "x".into(), spc });
            let a = Arc::new(analyze(&song.spc, &AnalysisOptions::default()));
            let mut ed = Editor::new(song, a);
            let mut srcns: Vec<u8> = ed.arr.notes.iter().map(|n| n.srcn).collect();
            srcns.sort_unstable();
            srcns.dedup();
            for s in srcns {
                let Some((part, start)) = ed.listen_only(s) else {
                    println!("{path} SRC {s:02X}: no se oye en la canción");
                    continue;
                };
                let mut p = spcdeck_engine::Player::new(part, Default::default());
                p.seek(start);
                let pcm = p.render_native_i16(32000 * 3);
                let peak = pcm.iter().map(|x| x.unsigned_abs()).max().unwrap_or(0);
                println!("{path} SRC {s:02X}: desde {:.1} s pico {peak}", start as f64 / 32000.);
                assert!(peak > 50, "{path} SRC {s:02X} is silent from {start}");
            }
        }
    }
}
