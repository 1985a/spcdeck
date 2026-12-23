//! ID666 / xid6 tag editor window.

use spcdeck_i18n::{tr, trf};
use crate::theme::*;
use eframe::egui::{self, RichText};
use spcdeck_engine::spc_core::spc_file::XID6_TICKS_PER_SECOND;
use spcdeck_engine::spc_core::Tags;
use spcdeck_engine::spc_tools::Analysis;

/// The form keeps text as typed; numbers are parsed when saving.
pub struct TagForm {
    pub title: String,
    pub game: String,
    pub artist: String,
    pub dumper: String,
    pub comments: String,
    pub date: String,
    pub seconds: String,
    pub fade_ms: String,
    pub official_title: String,
    pub publisher: String,
    pub year: String,
    pub disc: String,
    pub track: String,
    pub intro: String,
    pub loop_len: String,
    pub loop_count: String,
    base: Tags,
    pub error: Option<String>,
}

fn num<T: ToString>(v: Option<T>) -> String {
    v.map(|x| x.to_string()).unwrap_or_default()
}

fn secs(ticks: Option<u32>) -> String {
    ticks.map(|t| format!("{:.2}", t as f64 / XID6_TICKS_PER_SECOND as f64)).unwrap_or_default()
}

pub enum TagAction {
    None,
    Cancel,
    Save,
    SaveAs,
}

impl TagForm {
    pub fn new(t: &Tags) -> Self {
        TagForm {
            title: t.title.clone(),
            game: t.game.clone(),
            artist: t.artist.clone(),
            dumper: t.dumper.clone(),
            comments: t.comments.clone(),
            date: t.date.clone(),
            seconds: num(t.play_seconds),
            fade_ms: num(t.fade_ms),
            official_title: t.official_title.clone(),
            publisher: t.publisher.clone(),
            year: num(t.copyright_year),
            disc: num(t.ost_disc),
            track: num(t.ost_track),
            intro: secs(t.intro_ticks),
            loop_len: secs(t.loop_ticks),
            loop_count: num(t.loop_count),
            base: t.clone(),
            error: None,
        }
    }

    /// Fill duration fields from the detected loop: intro + 2 loops, 10 s fade.
    pub fn use_detected_loop(&mut self, a: &Analysis) {
        if let Some(l) = a.song_loop {
            let intro = l.start as f64 / 32000.0;
            let lp = l.length as f64 / 32000.0;
            self.intro = format!("{intro:.2}");
            self.loop_len = format!("{lp:.2}");
            self.loop_count = "2".into();
            self.seconds = format!("{:.0}", (intro + 2.0 * lp).ceil());
            self.fade_ms = "10000".into();
        } else if let Some(e) = a.end {
            self.seconds = format!("{:.0}", (e as f64 / 32000.0).ceil());
            self.fade_ms = "1000".into();
        }
    }

    /// The tags as they would be written, or what is wrong with the form.
    pub fn to_tags(&self) -> Result<Tags, String> {
        fn parse<T: std::str::FromStr>(s: &str, what: &str) -> Result<Option<T>, String> {
            let s = s.trim();
            if s.is_empty() {
                return Ok(None);
            }
            s.parse().map(Some).map_err(|_| trf!("«{s}» no es un número válido para {what}", s, what))
        }
        let ticks = |s: &str, what: &str| -> Result<Option<u32>, String> {
            Ok(parse::<f64>(s, what)?.map(|v| (v.max(0.0) * XID6_TICKS_PER_SECOND as f64).round() as u32))
        };
        let mut t = self.base.clone();
        t.title = self.title.trim().into();
        t.game = self.game.trim().into();
        t.artist = self.artist.trim().into();
        t.dumper = self.dumper.trim().into();
        t.comments = self.comments.trim().into();
        t.date = self.date.trim().into();
        t.play_seconds = parse(&self.seconds, tr("la duración"))?;
        t.fade_ms = parse(&self.fade_ms, tr("el fundido"))?;
        t.official_title = self.official_title.trim().into();
        t.publisher = self.publisher.trim().into();
        t.copyright_year = parse(&self.year, tr("el año"))?;
        t.ost_disc = parse(&self.disc, tr("el disco"))?;
        t.ost_track = parse(&self.track, tr("la pista"))?;
        t.intro_ticks = ticks(&self.intro, tr("la intro"))?;
        t.loop_ticks = ticks(&self.loop_len, tr("el bucle"))?;
        t.loop_count = parse(&self.loop_count, tr("las vueltas"))?;
        if t.intro_ticks.is_some() != t.loop_ticks.is_some() {
            return Err(tr("Para usar intro y bucle hay que llenar los dos").into());
        }
        Ok(t)
    }

    /// Draw the window. `can_overwrite` = the song is a plain file.
    pub fn show(&mut self, ctx: &egui::Context, analysis: Option<&Analysis>, can_overwrite: bool, file_label: &str) -> TagAction {
        let mut action = TagAction::None;
        let mut open = true;
        egui::Window::new(tr("\u{f02b}  Editar etiquetas ID666"))
            .open(&mut open)
            .collapsible(false)
            .resizable(false)
            .default_width(520.0)
            .anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0])
            .show(ctx, |ui| {
                ui.label(RichText::new(file_label).size(12.0).color(MUTED));
                ui.add_space(4.0);
                let field = |ui: &mut egui::Ui, label: &str, v: &mut String, hint: &str| {
                    ui.label(label);
                    ui.add(egui::TextEdit::singleline(v).hint_text(hint).desired_width(340.0));
                    ui.end_row();
                };
                egui::Grid::new("tags_main").num_columns(2).spacing([12.0, 6.0]).show(ui, |ui| {
                    field(ui, tr("Título"), &mut self.title, "");
                    field(ui, tr("Juego"), &mut self.game, "");
                    field(ui, tr("Artista"), &mut self.artist, tr("compositor"));
                    field(ui, tr("Dump"), &mut self.dumper, tr("quién lo extrajo"));
                    field(ui, tr("Comentario"), &mut self.comments, "");
                    field(ui, tr("Fecha"), &mut self.date, tr("MM/DD/AAAA"));
                });
                ui.add_space(6.0);
                ui.label(RichText::new(tr("Duración")).strong());
                egui::Grid::new("tags_len").num_columns(4).spacing([12.0, 6.0]).show(ui, |ui| {
                    ui.label(tr("Segundos"));
                    ui.add(egui::TextEdit::singleline(&mut self.seconds).desired_width(80.0));
                    ui.label(tr("Fundido (ms)"));
                    ui.add(egui::TextEdit::singleline(&mut self.fade_ms).desired_width(80.0));
                    ui.end_row();
                    ui.label(tr("Intro (s)"));
                    ui.add(egui::TextEdit::singleline(&mut self.intro).desired_width(80.0));
                    ui.label(tr("Bucle (s)"));
                    ui.add(egui::TextEdit::singleline(&mut self.loop_len).desired_width(80.0));
                    ui.end_row();
                    ui.label(tr("Vueltas"));
                    ui.add(egui::TextEdit::singleline(&mut self.loop_count).desired_width(80.0));
                    ui.end_row();
                });
                if let Some(a) = analysis {
                    if (a.song_loop.is_some() || a.end.is_some())
                        && ui
                            .button(tr("Usar el bucle detectado"))
                            .on_hover_text(tr("Intro y bucle medidos por el análisis; duración = intro + 2 vueltas"))
                            .clicked()
                    {
                        self.use_detected_loop(a);
                    }
                }
                ui.add_space(6.0);
                egui::CollapsingHeader::new(tr("Más (xid6)")).show(ui, |ui| {
                    egui::Grid::new("tags_more").num_columns(2).spacing([12.0, 6.0]).show(ui, |ui| {
                        field(ui, tr("Título OST"), &mut self.official_title, "");
                        field(ui, tr("Editora"), &mut self.publisher, "");
                        field(ui, tr("Año ©"), &mut self.year, "");
                        field(ui, tr("Disco OST"), &mut self.disc, "");
                        field(ui, tr("Pista OST"), &mut self.track, "");
                    });
                });
                if let Some(e) = &self.error {
                    ui.colored_label(RED, e);
                }
                ui.add_space(8.0);
                ui.horizontal(|ui| {
                    let save = egui::Button::new(RichText::new(tr("\u{f0c7}  Guardar")).strong().color(BG)).fill(ACCENT);
                    if ui
                        .add_enabled(can_overwrite, save)
                        .on_disabled_hover_text(tr("Usa «Guardar como» para sacar una copia del archivo comprimido"))
                        .on_hover_text(tr("Sobrescribe el archivo (la música no se toca)"))
                        .clicked()
                    {
                        action = TagAction::Save;
                    }
                    if ui.button(tr("\u{f56e}  Guardar como…")).clicked() {
                        action = TagAction::SaveAs;
                    }
                    if ui.button(tr("\u{f00d}  Cancelar")).clicked() {
                        action = TagAction::Cancel;
                    }
                });
            });
        if !open {
            action = TagAction::Cancel;
        }
        action
    }
}
