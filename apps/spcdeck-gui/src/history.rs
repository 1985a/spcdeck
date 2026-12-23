//! Comparable practice sessions. Older versions stored an array of plain strings.
use spcdeck_i18n::{tr, trf};
use crate::theme::*;
use eframe::egui::{self, RichText};
use serde::{Deserialize, Serialize};
use spcdeck_engine::practice::PracticeStats;
use std::{
    fs,
    io::{self, Write},
    path::{Path, PathBuf},
};

#[derive(Clone, PartialEq, Eq, Serialize, Deserialize, Debug)]
pub struct Conditions {
    pub song: u64,
    pub hand: String,
    pub voices: Vec<u8>,
    pub level: String,
    pub mode: String,
    pub tempo: u16,
    pub speed: u16,
    pub transpose: i32,
    pub range: Option<(u64, u64)>,
    pub any_octave: bool,
}

#[derive(Serialize, Deserialize, Debug)]
struct Session {
    title: String,
    conditions: Conditions,
    when: String,
    hits: u32,
    wrong: u32,
    missed: u32,
    best: u32,
    accuracy: f64,
    timing: Option<f64>,
}
#[derive(Serialize, Deserialize, Debug)]
#[serde(untagged)]
enum Entry {
    Old(String),
    Result(Session),
}

pub struct History {
    rows: Vec<Entry>,
    path: Option<PathBuf>,
    pub filter: Option<Conditions>,
    pub open: bool,
    pub error: Option<String>,
}

fn read(p: &Path) -> io::Result<Vec<Entry>> {
    match fs::read(p) {
        Ok(d) => Ok(serde_json::from_slice(&d)?),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(Vec::new()),
        Err(e) => Err(e),
    }
}
impl Default for History {
    fn default() -> Self {
        #[cfg(not(test))]
        let path = dirs::state_dir().or_else(dirs::data_local_dir).map(|p| p.join("spcdeck/practice.json"));
        #[cfg(test)]
        let path = None;
        Self::load(path)
    }
}
impl History {
    pub fn load(path: Option<PathBuf>) -> Self {
        let mut error = None;
        let mut rows = path
            .as_deref()
            .map(read)
            .transpose()
            .unwrap_or_else(|e| {
                error = Some(e.to_string());
                None
            })
            .unwrap_or_default();
        rows.truncate(100);
        Self { path, rows, filter: None, open: false, error }
    }

    pub fn log(&mut self, title: &str, conditions: Conditions, stats: &PracticeStats) -> io::Result<()> {
        let Some(accuracy) = stats.accuracy() else { return Ok(()) };
        let t = time::OffsetDateTime::now_utc();
        let item = Entry::Result(Session {
            title: title.to_string(),
            conditions,
            when: format!("{}  {:02}:{:02} UTC", t.date(), t.hour(), t.minute()),
            hits: stats.hits,
            wrong: stats.wrong,
            missed: stats.missed,
            best: stats.best_streak,
            accuracy,
            timing: stats.mean_timing_ms(),
        });
        if let Some(p) = &self.path {
            if let Some(parent) = p.parent() {
                fs::create_dir_all(parent)?;
            }
            let lock = fs::File::options().create(true).truncate(false).read(true).write(true).open(p.with_extension("lock"))?;
            lock.lock()?;
            // Merge other windows' updates. A malformed file must never be replaced by an empty list.
            let mut rows = read(p)?;
            rows.insert(0, item);
            rows.truncate(100);
            let tmp = p.with_extension(format!("{}.tmp", std::process::id()));
            let mut f = fs::File::options().create_new(true).write(true).open(&tmp)?;
            let result = (|| -> io::Result<()> {
                f.write_all(&serde_json::to_vec(&rows)?)?;
                f.sync_all()?;
                drop(f);
                fs::rename(&tmp, p)
            })();
            if result.is_err() {
                let _ = fs::remove_file(tmp);
            }
            result?;
            self.rows = rows;
        } else {
            self.rows.insert(0, item);
            self.rows.truncate(100);
        }
        self.error = None;
        Ok(())
    }

    fn previous(rows: &[Entry], i: usize, c: &Conditions) -> Option<f64> {
        rows[i + 1..].iter().find_map(|e| match e {
            Entry::Result(s) if &s.conditions == c => Some(s.accuracy),
            _ => None,
        })
    }

    pub fn show(&mut self, ctx: &egui::Context) {
        if !self.open {
            return;
        }
        egui::Window::new(tr("\u{f1da}  Historial de práctica"))
            .open(&mut self.open)
            .fade_in(false)
            .default_pos(ctx.content_rect().center() - egui::vec2(270., 180.))
            .default_width(532.)
            .resizable(true)
            .show(ctx, |ui| {
                if let Some(e) = &self.error {
                    ui.colored_label(RED, trf!("No se pudo guardar o leer el historial · {e}", e));
                }
                ui.horizontal_wrapped(|ui| {
                    if self.filter.is_some() && ui.button(tr("\u{f060}  Ver todas")).clicked() {
                        self.filter = None;
                    }
                    ui.weak(tr("Compara el mismo pasaje, mano, nivel, modo y tempo."));
                });
                if self.rows.is_empty() {
                    ui.label(tr("Termina un ejercicio para registrar tus resultados."));
                }
                let mut filter = None;
                egui::ScrollArea::vertical().max_height(400.).show(ui, |ui| {
                    for (i, row) in self.rows.iter().enumerate() {
                        match row {
                            Entry::Old(text) if self.filter.is_none() => {
                                ui.separator();
                                ui.weak(text);
                            }
                            Entry::Result(s) if self.filter.as_ref().is_none_or(|c| c == &s.conditions) => {
                                let c = &s.conditions;
                                ui.separator();
                                ui.horizontal_wrapped(|ui| {
                                    ui.strong(&s.title);
                                    ui.label(RichText::new(format!("{:.1} %", s.accuracy)).strong().color(ACCENT));
                                    if let Some(old) = Self::previous(&self.rows, i, c) {
                                        let d = s.accuracy - old;
                                        ui.colored_label(if d >= 0. { GREEN } else { YELLOW }, trf!("{d} puntos", d = format!("{d:+.1}")))
                                            .on_hover_text(tr("Cambio frente a tu práctica anterior con los mismos ajustes"));
                                    }
                                    if self.filter.is_none() && ui.small_button(tr("\u{f0b0}  Comparar")).clicked() {
                                        filter = Some(c.clone());
                                    }
                                });
                                let range = c.range.map_or(String::new(), |(a, b)| {
                                    format!(" · {}–{}", spcdeck_engine::format_time(a), spcdeck_engine::format_time(b))
                                });
                                ui.label(format!("{} · {} · {} · {} %{}", shown(&c.hand), shown(&c.level), shown(&c.mode), c.tempo, range));
                                let timing = s.timing.map_or(String::new(), |v| trf!(" · ±{v} ms", v = format!("{:.0}", v)));
                                ui.label(trf!("Aciertos {} · Errores {} · Omitidas {} · Mejor racha {}{timing}", s.hits, s.wrong, s.missed, s.best, timing));
                                ui.weak(&s.when);
                            }
                            _ => {}
                        }
                    }
                });
                if filter.is_some() {
                    self.filter = filter;
                }
            });
    }
}

/// A stored condition (kept in Spanish so sessions compare across languages)
/// in the language in use.
fn shown(stored: &str) -> String {
    match stored.strip_prefix("Canal ") {
        Some(n) => trf!("Canal {}", n),
        None => spcdeck_i18n::tr_owned(stored),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn compare_only_matching_sessions_across_restarts() {
        let dir = crate::drafts::directory().unwrap();
        fs::create_dir_all(&dir).unwrap();
        let p = dir.join("practice.json");
        fs::write(&p, br#"["Anterior"]"#).unwrap();
        let mut one = History::load(Some(p.clone()));
        let mut two = History::load(Some(p.clone()));
        let c = Conditions {
            song: 1,
            hand: "Ambas".into(),
            level: "Inicial".into(),
            mode: "Ritmo".into(),
            tempo: 50,
            speed: 100,
            transpose: 0,
            voices: vec![0, 1],
            range: Some((1000, 2000)),
            any_octave: false,
        };
        let mut stats = PracticeStats { hits: 3, wrong: 1, ..Default::default() };
        one.log("Demo", c.clone(), &stats).unwrap();
        stats.hits = 4;
        for other in [
            Conditions { level: "Otro".into(), ..c.clone() },
            Conditions { tempo: 75, ..c.clone() },
            Conditions { song: 2, ..c.clone() },
            Conditions { hand: "Izquierda".into(), ..c.clone() },
            Conditions { range: None, ..c.clone() },
        ] {
            two.log("Demo", other, &stats).unwrap();
        }
        one.log("Demo", c.clone(), &stats).unwrap();
        let h = History::load(Some(p.clone()));
        assert_eq!(h.rows.len(), 8);
        assert!(matches!(h.rows.last(),Some(Entry::Old(x)) if x=="Anterior"));
        assert_eq!(History::previous(&h.rows, 0, &c), Some(75.));
        fs::write(&p, b"broken").unwrap();
        assert!(one.log("Demo", c, &stats).is_err());
        assert_eq!(fs::read(&p).unwrap(), b"broken");
        fs::remove_dir_all(dir).unwrap();
    }
}
