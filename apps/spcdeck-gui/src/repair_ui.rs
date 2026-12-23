//! "Corregir": complete the timing tags of every song in the list, in the
//! background, with a report and an undo.
use spcdeck_i18n::{tr, trf};
use crate::theme::*;
use eframe::egui::{self, RichText};
use parking_lot::Mutex;
use spcdeck_engine::repair::{self, Backup, Outcome};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::Arc;

/// One song to look at: its file and the name shown in the list.
pub type Job = (PathBuf, String);

pub enum Stage {
    /// Asking before touching any file.
    Confirm { jobs: Vec<Job>, in_archives: usize },
    Running(Run),
    Report(Report),
}

pub struct Run {
    total: usize,
    done: Arc<AtomicUsize>,
    /// Workers still running.
    alive: Arc<AtomicUsize>,
    cancel: Arc<AtomicBool>,
    results: Arc<Mutex<Vec<(Job, Outcome)>>>,
    backup: Arc<Mutex<Backup>>,
    in_archives: usize,
}

pub struct Report {
    results: Vec<(Job, Outcome)>,
    backup_dir: Option<PathBuf>,
    in_archives: usize,
    cancelled: bool,
    undone: Option<Result<usize, String>>,
}

/// What the app has to do after a frame of the window.
pub enum RepairAction {
    None,
    Close,
    /// These files changed on disk: refresh them in the list.
    Changed(Vec<PathBuf>),
}

impl Run {
    pub(crate) fn start(jobs: Vec<Job>, in_archives: usize) -> Result<Run, String> {
        let root = repair::backups_root().ok_or(tr("no se encontró la carpeta de datos del usuario"))?;
        let backup = Arc::new(Mutex::new(Backup::new_in(&root).map_err(|e| format!("{}: {e}", root.display()))?));
        let jobs = Arc::new(jobs);
        let next = Arc::new(AtomicUsize::new(0));
        let run = Run {
            total: jobs.len(),
            done: Arc::new(AtomicUsize::new(0)),
            alive: Arc::new(AtomicUsize::new(0)),
            cancel: Arc::new(AtomicBool::new(false)),
            results: Arc::new(Mutex::new(Vec::new())),
            backup,
            in_archives,
        };
        // Leave one core for the interface and the audio.
        let workers = std::thread::available_parallelism().map(|n| n.get().saturating_sub(1)).unwrap_or(1).clamp(1, 16);
        run.alive.store(workers, Ordering::Relaxed);
        for _ in 0..workers {
            let (jobs, next, done, alive, cancel, results, backup) =
                (jobs.clone(), next.clone(), run.done.clone(), run.alive.clone(), run.cancel.clone(), run.results.clone(), run.backup.clone());
            std::thread::spawn(move || {
                while !cancel.load(Ordering::Relaxed) {
                    let i = next.fetch_add(1, Ordering::Relaxed);
                    let Some(job) = jobs.get(i) else { break };
                    let out = repair::repair_file(&job.0, &backup);
                    results.lock().push((job.clone(), out));
                    done.fetch_add(1, Ordering::Relaxed);
                }
                alive.fetch_sub(1, Ordering::Relaxed);
            });
        }
        Ok(run)
    }

    fn finished(&self) -> bool {
        self.alive.load(Ordering::Relaxed) == 0
    }
}

pub fn show(stage: &mut Stage, ctx: &egui::Context) -> RepairAction {
    let mut action = RepairAction::None;
    let mut next: Option<Stage> = None;
    match stage {
        Stage::Confirm { jobs, in_archives } => {
            let resp = egui::Modal::new(egui::Id::unique("repair_confirm")).show(ctx, |ui| {
                ui.set_width(460.0);
                ui.label(RichText::new(tr("\u{f0ad}  Corregir intro, bucle y duración")).size(18.0).strong());
                ui.add_space(6.0);
                ui.label(trf!("Se analizarán las {} canciones de la lista. A las que les falte la intro, el bucle o la duración se les añade lo que falta, \
                     medido por el análisis. Las que ya lo traen no se tocan, y una duración que ya exista se conserva.", jobs.len()));
                ui.add_space(4.0);
                let root = repair::backups_root().map(|p| p.display().to_string()).unwrap_or_default();
                ui.label(RichText::new(trf!("Antes de cambiar un archivo se guarda una copia del original en {root}, y al final puedes deshacerlo.", root)).color(MUTED));
                if *in_archives > 0 {
                    ui.label(RichText::new(trf!("{in_archives} canción(es) dentro de archivos comprimidos se saltan: no se pueden escribir.", in_archives)).color(MUTED));
                }
                ui.add_space(12.0);
                ui.horizontal(|ui| {
                    let go = egui::Button::new(RichText::new(tr("\u{f0ad}  Corregir")).strong().color(BG)).fill(ACCENT);
                    if ui.add_enabled(!jobs.is_empty(), go).clicked() {
                        match Run::start(std::mem::take(jobs), *in_archives) {
                            Ok(run) => next = Some(Stage::Running(run)),
                            Err(e) => {
                                next = Some(Stage::Report(Report {
                                    results: vec![((PathBuf::new(), tr("Copia de seguridad").into()), Outcome::Failed(e))],
                                    backup_dir: None,
                                    in_archives: *in_archives,
                                    cancelled: true,
                                    undone: None,
                                }))
                            }
                        }
                    }
                    if ui.button(tr("Cancelar")).clicked() || ui.input(|i| i.key_pressed(egui::Key::Escape)) {
                        action = RepairAction::Close;
                    }
                });
            });
            if resp.should_close() {
                action = RepairAction::Close;
            }
        }
        Stage::Running(run) => {
            let done = run.done.load(Ordering::Relaxed);
            egui::Modal::new(egui::Id::unique("repair_run")).show(ctx, |ui| {
                ui.set_width(420.0);
                ui.label(RichText::new(tr("\u{f0ad}  Corrigiendo…")).size(18.0).strong());
                ui.add_space(6.0);
                ui.add(egui::ProgressBar::new(done as f32 / run.total.max(1) as f32).text(trf!("{done} de {}", done, run.total)));
                ui.label(RichText::new(tr("Cada canción nueva se analiza unos segundos; las ya analizadas van al instante.")).size(12.0).color(MUTED));
                ui.add_space(8.0);
                if ui.button(tr("Detener")).on_hover_text(tr("Lo ya corregido se queda, y se puede deshacer")).clicked() {
                    run.cancel.store(true, Ordering::Relaxed);
                }
            });
            ctx.request_repaint_after(std::time::Duration::from_millis(100));
            if run.finished() {
                let results = std::mem::take(&mut *run.results.lock());
                let backup = run.backup.lock();
                let changed: Vec<PathBuf> = results.iter().filter(|(_, o)| matches!(o, Outcome::Fixed { .. })).map(|((p, _), _)| p.clone()).collect();
                if !changed.is_empty() {
                    action = RepairAction::Changed(changed);
                }
                next = Some(Stage::Report(Report {
                    results,
                    backup_dir: (!backup.is_empty()).then(|| backup.dir.clone()),
                    in_archives: run.in_archives,
                    cancelled: run.cancel.load(Ordering::Relaxed),
                    undone: None,
                }));
                if backup.is_empty() {
                    let _ = std::fs::remove_dir(&backup.dir);
                }
            }
        }
        Stage::Report(r) => {
            let mut open = true;
            egui::Window::new(tr("\u{f0ad}  Corrección de intro, bucle y duración"))
                .open(&mut open)
                .default_width(620.0)
                .default_height(460.0)
                .anchor(egui::Align2::CENTER_CENTER, egui::Vec2::ZERO)
                .collapsible(false)
                .show(ctx, |ui| {
                    let count = |f: fn(&Outcome) -> bool| r.results.iter().filter(|(_, o)| f(o)).count();
                    let fixed = count(|o| matches!(o, Outcome::Fixed { .. }));
                    let complete = count(|o| matches!(o, Outcome::Complete));
                    let unchanged = count(|o| matches!(o, Outcome::Unchanged(_)));
                    let failed = count(|o| matches!(o, Outcome::Failed(_)));
                    if r.cancelled {
                        ui.label(RichText::new(tr("Detenido antes de terminar.")).color(YELLOW));
                    }
                    ui.horizontal_wrapped(|ui| {
                        ui.label(RichText::new(trf!("{fixed} corregida(s)", fixed)).strong().color(GREEN));
                        ui.label(RichText::new(trf!("· {complete} ya completa(s) · {unchanged} sin cambios · {failed} con error", complete, unchanged, failed)).color(MUTED));
                        if r.in_archives > 0 {
                            ui.label(RichText::new(trf!("· {} en comprimidos", r.in_archives)).color(MUTED));
                        }
                    });
                    ui.add_space(6.0);
                    egui::ScrollArea::vertical().max_height(320.0).auto_shrink([false, true]).show(ui, |ui| {
                        for ((_, name), o) in &r.results {
                            let (icon, col, text) = match o {
                                Outcome::Fixed { before, after } => ("\u{f00c}", GREEN, trf!("{after}\n    antes: {before}", after, before)),
                                Outcome::Unchanged(why) => ("\u{f05a}", MUTED, why.clone()),
                                Outcome::Failed(e) => ("\u{f071}", RED, e.clone()),
                                Outcome::Complete => continue,
                            };
                            ui.horizontal_top(|ui| {
                                ui.label(RichText::new(icon).color(col));
                                ui.vertical(|ui| {
                                    ui.label(RichText::new(name).strong());
                                    ui.label(RichText::new(text).size(12.0).color(MUTED));
                                });
                            });
                        }
                    });
                    ui.add_space(8.0);
                    if let Some(dir) = &r.backup_dir {
                        ui.label(RichText::new(trf!("Originales en {}", dir.display())).size(12.0).color(MUTED));
                    }
                    match &r.undone {
                        Some(Ok(n)) => {
                            ui.label(RichText::new(trf!("Deshecho: {n} archivo(s) vuelven a estar como antes.", n)).color(GREEN));
                        }
                        Some(Err(e)) => {
                            ui.label(RichText::new(trf!("No se pudo deshacer: {e}", e)).color(RED));
                        }
                        None => {}
                    }
                    ui.horizontal(|ui| {
                        let can_undo = r.backup_dir.is_some() && r.undone.is_none();
                        if ui.add_enabled(can_undo, egui::Button::new(tr("\u{f0e2}  Deshacer"))).on_hover_text(tr("Devolver los archivos corregidos a como estaban")).clicked() {
                            if let Some(dir) = &r.backup_dir {
                                match repair::restore(dir) {
                                    Ok(paths) => {
                                        r.undone = Some(Ok(paths.len()));
                                        action = RepairAction::Changed(paths);
                                    }
                                    Err(e) => r.undone = Some(Err(e)),
                                }
                            }
                        }
                        if ui.button(tr("Cerrar")).clicked() {
                            action = RepairAction::Close;
                        }
                    });
                });
            if !open {
                action = RepairAction::Close;
            }
        }
    }
    if let Some(s) = next {
        *stage = s;
    }
    action
}

impl Stage {
    /// Songs reported as corrected (for tests).
    #[cfg(test)]
    pub fn fixed(&self) -> Option<usize> {
        match self {
            Stage::Report(r) => Some(r.results.iter().filter(|(_, o)| matches!(o, Outcome::Fixed { .. })).count()),
            _ => None,
        }
    }
}
