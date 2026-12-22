//! Preview assignments without changing the document or its undo stack.
use super::*;
use import::{Import, Plan, Reason, Route};
use std::path::Path;

pub(crate) struct Preview {
    file: String,
    plan: Plan,
    defaults: Vec<Route>,
    result: Import,
}

impl Editor {
    pub(crate) fn open_midi(&mut self, path: &Path) -> Result<(), String> {
        if path.metadata().map_err(|e| e.to_string())?.len() > 32 * 1024 * 1024 {
            return Err("El archivo MIDI supera 32 MiB".into());
        }
        let bytes = std::fs::read(path).map_err(|e| e.to_string())?;
        self.prepare_midi(&bytes, path.file_name().unwrap_or_default().to_string_lossy().into_owned())
    }

    pub(crate) fn prepare_midi(&mut self, bytes: &[u8], file: String) -> Result<(), String> {
        let plan = import::plan(bytes, &self.analysis)?;
        let result = plan.preview(&self.analysis);
        self.midi_preview = Some(Preview { file, defaults: plan.routes.clone(), plan, result });
        Ok(())
    }

    pub(crate) fn accept_midi(&mut self) {
        let Some(preview) = self.midi_preview.take() else { return };
        let x = preview.result;
        if x.notes.is_empty() {
            return;
        }
        self.checkpoint();
        self.arr.notes = x.notes;
        self.arr.loop_start = None;
        self.arr.end = self.arr.notes.iter().map(|n| n.end).max().unwrap_or(32000);
        Arc::make_mut(&mut self.analysis).bpm = Some(x.bpm);
        self.view_start = 0.;
        self.filter = None;
        self.selected.clear();
        self.status = format!("{} notas importadas · {} omitidas · Ctrl+Z para deshacer", self.arr.notes.len(), x.skipped);
    }

    pub(crate) fn midi_dialog(&mut self, ctx: &egui::Context) {
        let Some(preview) = self.midi_preview.as_mut() else { return };
        let mut apply = false;
        let mut cancel = false;
        let response = egui::Modal::new(egui::Id::unique("midi-routing")).show(ctx, |ui| {
            let size = ctx.content_rect().size();
            ui.set_width((size.x - 56.).clamp(300., 710.));
            ui.horizontal_wrapped(|ui| {
                ui.heading("\u{f56f}  Importar MIDI");
                ui.separator();
                ui.colored_label(ACCENT, format!("{:.1} BPM iniciales", preview.plan.bpm));
            });
            ui.add(egui::Label::new(format!("{}   ·   Banco de {}", preview.file, self.base.title())).truncate());
            ui.separator();
            let h = (size.y - 225.).clamp(140., 465.);
            egui::ScrollArea::vertical().id_salt("midi-body").max_height(h).show(ui, |ui| {
                ui.label("Elige una muestra y la primera voz que se intentará usar. Con Fija solo se usa esa voz.");
                ui.weak("Prioridad da preferencia al empezar varias notas a la vez. El canal 10 se reparte por tecla.");
                let mut changed = false;
                egui::ScrollArea::both().id_salt("midi-rows").max_height((h * 0.54).max(125.)).show(ui, |ui| {
                    egui::Grid::new("midi-inputs").striped(true).min_col_width(22.).spacing(vec2(13., 5.)).show(ui, |ui| {
                        for label in ["Usar", "Canal MIDI", "Notas", "Muestra SPC", "Voz", "Fija", "Prioridad", "Octava"] {
                            ui.strong(label);
                        }
                        ui.end_row();
                        for (i, r) in preview.plan.routes.iter_mut().enumerate() {
                            let before = *r;
                            ui.checkbox(&mut r.enabled, "").on_hover_text("Incluir esta parte");
                            let ch = r.drum.map_or_else(|| format!("{}", r.channel + 1), |key| format!("10 · {key}"));
                            ui.colored_label(if r.enabled { CHANNELS[r.first_voice as usize] } else { MUTED }, ch);
                            let n = preview.result.accepted[i];
                            ui.colored_label(if n == r.count { GREEN } else { YELLOW }, format!("{n}/{}", r.count));
                            let instruments = &preview.plan.instruments;
                            let label = r.instrument.map_or("Sin asignar", |idx| instruments[idx].label.as_str());
                            egui::ComboBox::from_id_salt(("patch", i))
                                .selected_text(label)
                                .width(166.)
                                .show_ui(ui, |ui| {
                                    ui.selectable_value(&mut r.instrument, None, "Sin asignar");
                                    for (idx, inst) in instruments.iter().enumerate() {
                                        if r.drum.is_some() || !inst.percussion {
                                            ui.selectable_value(&mut r.instrument, Some(idx), &inst.label);
                                        }
                                    }
                                })
                                .response
                                .on_hover_text(if r.drum.is_some() {
                                    "Cada golpe usa la altura original de la muestra."
                                } else {
                                    "Número de muestra en hexadecimal e instrumento estimado."
                                });
                            egui::ComboBox::from_id_salt(("voice", i)).selected_text(format!("{}", r.first_voice + 1)).width(54.).show_ui(ui, |ui| {
                                for v in 0..8 {
                                    ui.selectable_value(&mut r.first_voice, v, RichText::new((v + 1).to_string()).color(CHANNELS[v as usize]));
                                }
                            });
                            ui.checkbox(&mut r.fixed, "").on_hover_text("Omitir la nota si esta voz ya está ocupada");
                            ui.checkbox(&mut r.priority, "").on_hover_text("Preferir esta parte en ataques simultáneos");
                            if r.drum.is_some() {
                                ui.weak("—");
                            } else {
                                ui.add(egui::DragValue::new(&mut r.octave).range(-4..=4).speed(0.1))
                                    .on_hover_text("Subir o bajar octavas para ajustar la altura al rango del SPC");
                            }
                            changed |= before != *r;
                            ui.end_row();
                        }
                    });
                });
                if ui.small_button("\u{f2ea}  Reparto automático").clicked() {
                    preview.plan.routes.clone_from(&preview.defaults);
                    changed = true;
                }
                if changed {
                    preview.result = preview.plan.preview(&self.analysis);
                    ui.ctx().request_repaint();
                }
                if preview.plan.closed > 0 {
                    ui.colored_label(YELLOW, format!("Se cerraron {} notas sin final explícito.", preview.plan.closed));
                }
                let omissions = &preview.result.omissions;
                if !omissions.is_empty() {
                    ui.separator();
                    ui.strong("Notas que quedarán fuera");
                    egui::ScrollArea::vertical().id_salt("omissions").max_height(90.).show_rows(ui, 18., omissions.len(), |ui, rows| {
                        for j in rows {
                            let n = &omissions[j];
                            let reason = match n.reason {
                                Reason::Disabled => "Parte desactivada",
                                Reason::Missing => "Elige una muestra del banco",
                                Reason::Pitch => "Altura fuera de rango · cambia la octava o la muestra",
                                Reason::Busy => "Voz fija ocupada",
                                Reason::Full => "Ocho voces ocupadas",
                            };
                            ui.add(
                                egui::Label::new(format!(
                                    "{:07.3} s   ·   Canal {}   ·   Tecla {}   ·   {reason}",
                                    n.start as f64 / SR,
                                    n.channel + 1,
                                    n.key
                                ))
                                .truncate(),
                            );
                        }
                    });
                }
            });
            ui.separator();
            ui.horizontal_wrapped(|ui| {
                ui.colored_label(GREEN, format!("{} notas listas", preview.result.notes.len()));
                ui.colored_label(if preview.result.skipped > 0 { YELLOW } else { MUTED }, format!("{} omitidas", preview.result.skipped));
                ui.weak(format!("Se sustituirán {} notas del arreglo. Puedes deshacer.", self.arr.notes.len()));
            });
            ui.horizontal(|ui| {
                apply = ui
                    .add_enabled(
                        !preview.result.notes.is_empty(),
                        egui::Button::new(RichText::new("\u{f00c}  Importar al proyecto").color(BG).strong()).fill(GREEN),
                    )
                    .clicked();
                cancel = ui.button("Cancelar").clicked();
            });
        });
        if apply {
            self.accept_midi();
        } else if cancel || response.should_close() {
            self.midi_preview = None;
        }
    }
}
