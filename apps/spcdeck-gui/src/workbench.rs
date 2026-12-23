use spcdeck_i18n::{tr, trf};
use crate::{
    app::{DeckApp, Tab},
    project::Projects,
    theme::*,
    widgets::chip,
};
use eframe::egui::{self, pos2, vec2, Color32, RichText, Stroke};
use spcdeck_engine::{spc_tools::Notation, VisState};

#[derive(Default)]
pub struct Workbench {
    pub projects: Projects,
    pub sort: usize,
    pub fullscreen: bool,
    pub(crate) preferences: bool,
    /// Language chosen in Preferences ("es", "en", "auto"); starts as
    /// SPCDECK_LANG when set, else the saved setting.
    language: Option<String>,
    devices: Vec<String>,
    device: String,
    buffer: u32,
    pub memory: crate::laboratory::MemoryView,
    logo: Option<egui::TextureHandle>,
}

impl DeckApp {
    pub fn fullscreen(&mut self, ctx: &egui::Context) {
        self.work.fullscreen = !self.work.fullscreen;
        ctx.send_viewport_cmd(egui::ViewportCommand::Fullscreen(self.work.fullscreen));
    }
    pub fn accent(&self) -> Color32 {
        if let Some([r, g, b]) = self.cfg.accent {
            return Color32::from_rgb(r, g, b);
        }
        match self.cfg.theme {
            1 => Color32::from_rgb(83, 224, 192),
            2 => Color32::from_rgb(242, 174, 97),
            3 => Color32::from_rgb(187, 154, 255),
            _ => ACCENT,
        }
    }
    pub fn top_bar(&mut self, ui: &mut egui::Ui) {
        let ctx = ui.ctx().clone();
        let accent = self.accent();
        let compact = ui.available_width() < 1180.;
        ui.horizontal(|ui| {
            let texture = self.work.logo.get_or_insert_with(|| {
                let img = image::load_from_memory(include_bytes!("../assets/spcdeck.png")).unwrap().to_rgba8();
                ctx.load_texture("spcdeck", egui::ColorImage::from_rgba_unmultiplied([256, 256], img.as_raw()), egui::TextureOptions::LINEAR)
            });
            ui.image((texture.id(), vec2(36., 36.)));
            ui.label(RichText::new(tr("SPC Deck")).size(21.).strong().color(TEXT));
            if !compact {
                ui.label(RichText::new(env!("CARGO_PKG_VERSION")).monospace().size(12.).color(accent));
                ui.separator();
                ui.label(
                    RichText::new(if self.engine.has_audio() {
                        trf!("\u{f025}   {} Hz", self.engine.output_rate)
                    } else {
                        tr("\u{f026}   Sin audio").into()
                    })
                    .color(MUTED),
                );
            }
            if self.editor.as_ref().is_some_and(|e| e.modified) {
                ui.colored_label(YELLOW, tr("\u{f111}  Sin guardar"));
            }
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                let toggle = if self.work.fullscreen { "\u{f066}" } else { "\u{f065}" };
                if ui.button(toggle).on_hover_text(tr("Pantalla completa · F11")).clicked() {
                    self.fullscreen(&ctx);
                }
                if ui.button("\u{f013}").on_hover_text(tr("Salida, búfer y apariencia")).clicked() {
                    self.work.device = self.cfg.device.clone();
                    self.work.buffer = self.cfg.buffer;
                    self.work.devices = spcdeck_engine::audio::devices();
                    self.work.preferences = true;
                }
                if ui.selectable_label(self.cfg.show_dsp, "\u{f1de}  DSP").on_hover_text(tr("Panel de sonido")).clicked() {
                    self.cfg.show_dsp = !self.cfg.show_dsp;
                }
                if ui.selectable_label(self.cfg.show_list, tr("\u{f03a}  Biblioteca")).clicked() {
                    self.cfg.show_list = !self.cfg.show_list;
                }
                ui.separator();
                if ui.button(if self.notation == Notation::Latin { tr("Do Re Mi") } else { "C D E" }).clicked() {
                    self.notation = self.notation.toggle();
                }
                self.project_menu(ui);
                if ui.button(tr("\u{f07b}  Carpeta")).clicked() {
                    self.open_folder();
                }
                if ui
                    .add(egui::Button::new(RichText::new(tr("\u{f07c}  Abrir")).color(BG).strong()).fill(accent))
                    .on_hover_text(tr("SPC, proyecto .spcdeck, ZIP, RSN o 7z"))
                    .clicked()
                {
                    self.open_files();
                }
            });
        });
        if self.work.preferences {
            let mut open = true;
            egui::Window::new(tr("\u{f013}  Preferencias")).open(&mut open).resizable(false).show(&ctx, |ui| {
                ui.label(tr("\u{f1ab}  Idioma"));
                ui.horizontal(|ui| {
                    let saved = self.cfg.language.clone();
                    let chosen = self.work.language.get_or_insert_with(|| std::env::var("SPCDECK_LANG").unwrap_or(saved));
                    for (code, name) in [("es", "Español"), ("en", "English"), ("auto", tr("Del sistema"))] {
                        if ui.selectable_label(chosen == code, name).clicked() {
                            *chosen = code.into();
                            self.cfg.language = code.into();
                            spcdeck_i18n::set_language(spcdeck_i18n::pick(code, |n| std::env::var(n).ok()));
                        }
                    }
                });
                ui.separator();
                ui.label(tr("\u{f025}  Dispositivo de salida"));
                let device = &mut self.work.device;
                egui::ComboBox::from_id_salt("output")
                    .width(350.)
                    .selected_text(if device.is_empty() { tr("Predeterminado") } else { device.as_str() })
                    .show_ui(ui, |ui| {
                        ui.selectable_value(device, String::new(), tr("Predeterminado"));
                        for d in &self.work.devices {
                            ui.selectable_value(device, d.clone(), d);
                        }
                    });
                ui.label(tr("Búfer de audio · muestras"));
                ui.horizontal(|ui| {
                    for n in [0, 64, 128, 256, 512, 1024, 2048, 4096] {
                        ui.selectable_value(&mut self.work.buffer, n, if n == 0 { tr("Auto").into() } else { n.to_string() });
                    }
                });
                if self.work.buffer > 0 {
                    ui.weak(trf!("Duración solicitada por bloque · {} ms. Si el dispositivo la rechaza, se usa Auto.", format!("{:.1}", self.work.buffer as f64 * 1000. / self.engine.output_rate as f64)));
                }
                if let Some(desc)=self.engine.audio_description(){
                    ui.weak(desc).on_hover_text(tr("Recuperados indica que la interfaz y el audio coincidieron y el bloque salió completo. Omitidos cuenta silencios por bloqueo. Fuera de plazo cuenta bloques que tardaron más que su duración."));
                }
                if ui.button(tr("\u{f028}  Aplicar salida")).clicked() {
                    match self.engine.choose_audio(&self.work.device, self.work.buffer) {
                        Ok(()) => {
                            self.cfg.device = self.work.device.clone();
                            self.cfg.buffer = self.work.buffer;
                            self.flash(self.engine.status.clone());
                        }
                        Err(err) => self.flash(err),
                    }
                }
                ui.separator();
                ui.label(tr("\u{f53f}  Tema"));
                ui.horizontal(|ui| {
                    for (i, name) in [tr("Océano"), tr("Menta"), tr("Ámbar"), tr("Lavanda")].iter().enumerate() {
                        if ui.selectable_label(i == self.cfg.theme && self.cfg.accent.is_none(), *name).clicked() {
                            self.cfg.theme = i;
                            self.cfg.accent = None;
                        }
                    }
                    let mut custom = [accent.r(), accent.g(), accent.b()];
                    if ui.color_edit_button_srgb(&mut custom).changed() {
                        self.cfg.accent = Some(custom);
                    }
                });
            });
            self.work.preferences = open;
        }
    }

    pub fn tabs(&mut self, ui: &mut egui::Ui) {
        ui.horizontal_wrapped(|ui| {
            for (tab, label) in [
                (Tab::Keys, tr("\u{f025}  Reproductor")),
                (Tab::Roll, tr("\u{f550}  Rollo")),
                (Tab::Editor, tr("\u{f303}  Estudio")),
                (Tab::Mixer, tr("\u{f1de}  Mezcla")),
                (Tab::Learn, tr("\u{f19d}  Academia")),
                (Tab::Registers, tr("\u{f2db}  Laboratorio")),
            ] {
                if chip(ui, self.tab == tab, label, self.accent()) {
                    self.tab = tab;
                }
            }
        });
    }
    pub fn mixer(&mut self, ui: &mut egui::Ui, vis: &VisState) {
        egui::ScrollArea::vertical().show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.strong(tr("\u{f1de}  Mezcla de ocho canales"));
                if ui.button(tr("\u{f0e2}  Restablecer")).clicked() {
                    self.engine.update_settings(|s| {
                        s.pan = [0.; 8];
                        s.levels = [1.; 8];
                        s.mute_mask = 0;
                        s.solo = None;
                    });
                }
                ui.weak(tr("Monitor y exportación de audio"));
            });
            ui.add_space(8.);
            let mut s = self.engine.settings.clone();
            let mut changed = false;
            let mut mix_change = false;
            let width = ui.available_width();
            let columns = if width >= 736. {
                8
            } else if width >= 384. {
                4
            } else {
                2
            };
            ui.spacing_mut().item_spacing.x = 6.;
            for group in (0..8).step_by(columns) {
                ui.columns(columns, |cols| {
                    for (i, col) in cols.iter_mut().enumerate() {
                        let v = group + i;
                        let color = CHANNELS[v];
                        egui::Frame::new().fill(CARD).stroke(Stroke::new(1., LINE)).corner_radius(9.).inner_margin(5).show(col, |ui| {
                            ui.vertical_centered(|ui| {
                                ui.label(RichText::new(format!("\u{f51f}  {:02}", v + 1)).color(color).strong());
                                let name = if vis.voices[v].noise {
                                    tr("Percusión").into()
                                } else {
                                    spcdeck_engine::instrument_label(self.engine.analysis.as_deref(), vis.voices[v].srcn)
                                        .unwrap_or_else(|| format!("SRC {:02X}", vis.voices[v].srcn))
                                };
                                ui.add(egui::Label::new(RichText::new(name).size(11.).color(MUTED)).truncate());
                                ui.spacing_mut().slider_width = 137.;
                                ui.horizontal(|ui| {
                                    ui.add_space(((ui.available_width() - 43.) / 2.).max(0.));
                                    let (r, _) = ui.allocate_exact_size(vec2(7., 137.), egui::Sense::hover());
                                    for j in 0..26 {
                                        let y = r.bottom() - j as f32 * 5.2;
                                        let col = if vis.voice_levels[v] * s.levels[v] * 26. > j as f32 && s.effective_mute() & (1 << v) == 0 {
                                            if j > 22 {
                                                RED
                                            } else {
                                                color
                                            }
                                        } else {
                                            LINE
                                        };
                                        ui.painter().rect_filled(egui::Rect::from_min_size(pos2(r.left(), y - 4.), vec2(7., 3.)), 1., col);
                                    }
                                    mix_change |= ui
                                        .add(egui::Slider::new(&mut s.levels[v], 0.0..=2.0).vertical().show_value(false))
                                        .on_hover_text(tr("Volumen"))
                                        .changed();
                                });
                                ui.monospace(format!("{:.0}%", s.levels[v] * 100.));
                                ui.spacing_mut().slider_width = (ui.available_width() - 4.).max(44.);
                                mix_change |= ui
                                    .add(egui::Slider::new(&mut s.pan[v], -1.0..=1.0).show_value(false))
                                    .on_hover_text(tr("Panorámica · izquierda / derecha"))
                                    .changed();
                                ui.weak(if s.pan[v].abs() < 0.015 {
                                    tr("Centro").into()
                                } else {
                                    format!("{} {:.0}", if s.pan[v] < 0. { "I" } else { "D" }, s.pan[v].abs() * 100.)
                                });
                                ui.horizontal(|ui| {
                                    if ui.selectable_label(s.mute_mask & (1 << v) != 0, "M").on_hover_text(tr("Silenciar")).clicked() {
                                        s.solo = None;
                                        s.mute_mask ^= 1 << v;
                                        changed = true;
                                    }
                                    if ui.selectable_label(s.solo == Some(v as u8), "S").on_hover_text(tr("Solo")).clicked() {
                                        s.solo = if s.solo.is_some_and(|n| n == v as u8) { None } else { Some(v as u8) };
                                        changed = true;
                                    }
                                });
                            });
                        });
                    }
                });
                ui.add_space(6.);
            }
            if changed || mix_change {
                self.engine.update_settings(|out| *out = s);
            }
            let active = self.editor.as_mut().filter(|ed| self.engine.song.as_ref().is_some_and(|song| ed.belongs(song)));
            let mut message = None;
            if let Some(ed) = active {
                ed.capture_mix(&self.engine.settings);
                ui.horizontal_wrapped(|ui| {
                    let ready = ed.mix != crate::editor::Mix::UNITY && !ed.arr.notes.is_empty();
                    let btn = egui::Button::new(tr("\u{f019}  Fijar mezcla en las notas"));
                    if ui
                        .add_enabled(ready, btn)
                        .on_hover_text(tr("Aplica nivel y panorama una vez, y restablece los controles. Ctrl+Z en Estudio lo revierte."))
                        .clicked()
                    {
                        message = Some(match ed.bake() {
                            Ok(0) => tr("Mezcla fijada · controles restablecidos").into(),
                            Ok(n) => trf!("Mezcla fijada · {n} notas alcanzaron el límite de volumen del SPC", n),
                            Err(e) => e,
                        });
                    }
                    ui.weak(tr("M y S son controles de escucha y de la mezcla exportada."));
                });
            } else {
                ui.weak(tr("Abre esta pista en Estudio para fijar la mezcla en sus notas."));
            }
            if let Some(text) = message {
                self.flash(text);
            }
            ui.columns(2, |cols| {
                for (i, label) in [tr("\u{f201}  Onda · salida estéreo"), tr("\u{f080}  Espectro · 62 Hz a 16 kHz")].iter().enumerate() {
                    cols[i].label(RichText::new(*label).color(MUTED));
                    scope(&mut cols[i], &vis.wave, i == 1, self.accent());
                }
            });
        });
    }
}

fn scope(ui: &mut egui::Ui, data: &[f32], spectrum: bool, color: Color32) {
    let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 112.), egui::Sense::hover());
    let p = ui.painter();
    p.rect_filled(rect, 8., CARD);
    let r = rect.shrink(8.);
    for j in 1..4 {
        p.hline(r.x_range(), r.top() + r.height() * j as f32 / 4., Stroke::new(1., LINE));
    }
    if data.len() < 2 {
        return;
    }
    if !spectrum {
        p.add(egui::Shape::line(
            data.iter()
                .enumerate()
                .map(|(i, s)| pos2(r.left() + i as f32 * r.width() / data.len() as f32, r.center().y - s.clamp(-1., 1.) * r.height() * 0.5))
                .collect(),
            Stroke::new(1.5, color),
        ));
    } else {
        for i in 0..48 {
            let k = 2f32.powf(i as f32 * 8. / 47.).round();
            let a = 2. * (std::f32::consts::TAU * k / data.len() as f32).cos();
            let (mut x, mut y) = (0., 0.);
            for &v in data {
                (x, y) = (v + a * x - y, x);
            }
            let mag = ((x * x + y * y - a * x * y).max(0.).sqrt() / data.len() as f32).max(1e-5);
            let h = ((mag.log10() + 4.) / 4.).clamp(0., 1.) * r.height();
            let w = r.width() / 48.;
            p.rect_filled(
                egui::Rect::from_min_size(pos2(r.left() + w * i as f32, r.bottom() - h), vec2((w - 2.).max(1.), h)),
                1.,
                if i < 32 { color } else { GREEN },
            );
        }
    }
}
