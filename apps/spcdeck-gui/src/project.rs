//! Self-contained projects. A project never needs a working SPC export to save.
use spcdeck_i18n::{tr, trf};
use crate::{
    app::{DeckApp, Tab},
    drafts::{self, Draft},
    editor::{CopiedNote, Editor},
};
use eframe::egui;
use serde::{Deserialize, Serialize};
use spcdeck_engine::{
    spc_core::SpcFile,
    spc_tools::{self, arrange::Arrangement, Analysis},
    Song,
};
use std::{
    fs,
    path::{Path, PathBuf},
    sync::Arc,
    time::{Duration, Instant},
};

#[derive(Serialize, Deserialize)]
struct Project {
    version: u32,
    name: String,
    bank: Vec<u8>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    original_bank: Option<Vec<u8>>,
    #[serde(default)]
    script: Option<String>,
    arrangement: Arrangement,
    analysis: Analysis,
    pan: [f32; 8],
    levels: [f32; 8],
}
impl Project {
    fn capture(editor: &Editor) -> Self {
        Self {
            version: 1,
            name: editor.base.display_name.clone(),
            bank: editor.base.spc.to_bytes(),
            original_bank: (!Arc::ptr_eq(&editor.original, &editor.base)).then(|| editor.original.spc.to_bytes()),
            script: editor.base.spc.script.as_ref().map(|s| s.text.clone()),
            arrangement: editor.arr.clone(),
            analysis: (*editor.analysis).clone(),
            pan: editor.mix.pan,
            levels: editor.mix.levels,
        }
    }
    fn write(&self, path: &Path) -> Result<(), String> {
        self.validate()?;
        let data = serde_json::to_vec(self).map_err(|e| e.to_string())?;
        if data.len() > 96 * 1024 * 1024 {
            return Err(tr("Proyecto mayor de 96 MiB").into());
        }
        let tmp = path.with_extension(format!("spcdeck.{}.tmp", std::process::id()));
        use std::io::Write;
        let mut file = fs::OpenOptions::new().create_new(true).write(true).open(&tmp).map_err(|e| e.to_string())?;
        let result = file.write_all(&data).and_then(|_| file.sync_all());
        drop(file);
        let result = result.and_then(|_| fs::rename(&tmp, path));
        if result.is_err() {
            let _ = fs::remove_file(&tmp);
        }
        result.map_err(|e| e.to_string())
    }
    fn read(path: &Path) -> Result<Self, String> {
        if fs::metadata(path).map_err(|e| e.to_string())?.len() > 96 * 1024 * 1024 {
            return Err(tr("Proyecto demasiado grande").into());
        }
        let p: Self =
            serde_json::from_reader(std::io::BufReader::new(fs::File::open(path).map_err(|e| e.to_string())?)).map_err(|e| e.to_string())?;
        p.validate()?;
        Ok(p)
    }
    fn validate(&self) -> Result<(), String> {
        let p = self;
        let arr = &p.arrangement;
        if p.version != 1
            || p.script.as_ref().is_some_and(|s| s.len() > 1024 * 1024)
            || p.pan.iter().any(|p| p.abs() > 1.)
            || p.levels.iter().any(|l| !(0.0..=2.0).contains(l))
            || !p.analysis.complete
            || p.analysis.song_loop.is_some_and(|l| l.length == 0 || l.start.saturating_add(l.length) > 32000 * 7201)
            || arr.end == 0
            || arr.end > 32000 * 7201
            || arr.globals.edl > 15
            || arr.loop_start.is_some_and(|l| l >= arr.end)
            || p.analysis.bpm.is_some_and(|x| !(1.0..=1000.).contains(&x))
            || arr
                .notes
                .iter()
                .chain(p.analysis.notes.iter())
                .any(|n| n.voice >= 8 || n.start > n.end || n.end > 32000 * 7201 || n.pitch > 0x3fff || n.drum_key.is_some_and(|key| key > 127))
        {
            return Err(tr("Versión o datos de proyecto no válidos").into());
        }
        SpcFile::parse(&p.bank).map_err(|e| e.to_string())?;
        if let Some(bank) = &p.original_bank {
            SpcFile::parse(bank).map_err(|e| e.to_string())?;
        }
        Ok(())
    }
}

type Bank = (Arc<Song>, Arc<Analysis>);

fn read_bank(path: PathBuf, cancelled: impl Fn() -> bool) -> Result<Bank, String> {
    use spcdeck_engine::playlist::{load_source, Source};
    if fs::metadata(&path).map_err(|e| e.to_string())?.len() > 1024 * 1024 {
        return Err(tr("El banco SPC supera 1 MiB").into());
    }
    let mut song = load_source(&Source::File(path))?;
    let a = spc_tools::analyze_with_progress(&song.spc, &Default::default(), &mut |_| !cancelled());
    if !a.complete || !a.notes.iter().any(|n| n.keyed) {
        return Err(tr("No se encontraron instrumentos en este SPC").into());
    }
    song.path = None;
    song.display_name = trf!("Composición · {}", song.title());
    song.spc.tags.title = song.display_name.clone();
    Ok((Arc::new(song), Arc::new(a)))
}

pub enum Intent {
    New,
    Bank(Bank),
    Open(PathBuf),
    Current,
    Quit,
}
#[derive(Default)]
pub struct Projects {
    pub clipboard: Vec<CopiedNote>,
    loading: Option<(std::sync::mpsc::Receiver<Result<Bank, String>>, Arc<std::sync::atomic::AtomicBool>)>,
    pub pending: Option<Intent>,
    pub current: Option<PathBuf>,
    last_save: Option<Instant>,
    pub recover: bool,
    draft: Option<Draft>,
    candidates: Vec<drafts::Candidate>,
    confirm_discard: Option<PathBuf>,
    pub closing: bool,
    pub loaded: Option<PathBuf>,
}
impl Projects {
    pub fn busy(&self) -> bool {
        self.pending.is_some() || self.recover || self.loading.is_some()
    }
    fn start_bank(&mut self, path: PathBuf) {
        let (tx, rx) = std::sync::mpsc::channel();
        let cancel = Arc::new(std::sync::atomic::AtomicBool::new(false));
        self.loading = Some((rx, cancel.clone()));
        std::thread::spawn(move || {
            let _ = tx.send(read_bank(path, || cancel.load(std::sync::atomic::Ordering::Relaxed)));
        });
    }
    pub fn find_drafts(&mut self) {
        self.confirm_discard = None;
        self.candidates = drafts::available();
        self.recover = !self.candidates.is_empty();
    }
    fn autosave(&mut self, project: &Project) -> Result<(), String> {
        if self.draft.is_none() {
            self.draft = Some(Draft::new()?);
        }
        project.write(&self.draft.as_ref().unwrap().path)
    }
}
impl DeckApp {
    fn save_document(&mut self, save_as: bool) -> bool {
        let Some(ed) = self.editor.as_ref() else {
            self.flash(tr("Abre una canción en Estudio"));
            return false;
        };
        let path = match self.work.projects.current.clone().filter(|_| !save_as) {
            Some(p) => p,
            None => {
                let Some(p) = rfd::FileDialog::new().add_filter(tr("Proyecto SPC Deck"), &["spcdeck"]).set_file_name("arreglo.spcdeck").save_file()
                else {
                    return false;
                };
                if !p.extension().is_some_and(|e| e.eq_ignore_ascii_case("spcdeck")) {
                    self.flash(tr("Usa la extensión .spcdeck"));
                    return false;
                }
                p
            }
        };
        if drafts::is_draft(&path) {
            self.flash(tr("Elige un nombre fuera de los borradores automáticos"));
            return false;
        }
        match Project::capture(ed).write(&path) {
            Ok(()) => {
                self.editor.as_mut().unwrap().modified = false;
                self.flash(trf!("Guardado en {}", path.display()));
                self.work.projects.current = Some(path);
                self.clear_draft();
                true
            }
            Err(e) => {
                self.flash(trf!("No se pudo guardar · {e}", e));
                false
            }
        }
    }
    fn clear_draft(&mut self) {
        if let Some(d) = self.work.projects.draft.take() {
            if let Err(e) = d.discard() {
                self.flash(trf!("No se pudo retirar el borrador · {e}", e));
            }
        }
        self.work.projects.recover = false;
    }
    fn perform(&mut self, intent: Intent) -> Result<(), String> {
        let mut restored = None;
        let mut path = None;
        let mut ed = match intent {
            Intent::Quit => {
                self.work.projects.closing = true;
                self.clear_draft();
                self.editor = None;
                return Ok(());
            }
            Intent::Current => {
                let a = self.engine.analysis.clone().filter(|a| a.complete).ok_or(tr("Análisis en curso"))?;
                Editor::new(self.engine.song.clone().ok_or(tr("No hay canción"))?, a)
            }
            Intent::New | Intent::Bank(_) => {
                let (song, a) = if let Intent::Bank(bank) = intent {
                    bank
                } else {
                    let mut spc = spcdeck_engine::spc_core::demo::demo_spc();
                    spc.tags.title = tr("Nueva composición").into();
                    let song = Arc::new(Song { path: None, display_name: spc.tags.title.clone(), spc });
                    let a = Arc::new(spc_tools::analyze(&song.spc, &Default::default()));
                    (song, a)
                };
                let mut editor = Editor::new(song, a);
                editor.arr.notes.clear();
                editor.arr.end = 32000 * 16;
                editor.status = tr("Elige un instrumento para dibujar notas o importa un MIDI").into();
                editor.arr.loop_start = None;
                editor.modified = true;
                editor
            }
            Intent::Open(p) => {
                if drafts::is_draft(&p) {
                    restored = Some(Draft::recover(&p)?);
                }
                let project = Project::read(&p)?;
                let mut spc = SpcFile::parse(&project.bank).map_err(|e| e.to_string())?;
                spc.script = project.script.map(spcdeck_engine::spc_core::script700::Program::parse).transpose()?;
                let base = Arc::new(Song { path: None, display_name: project.name, spc });
                let mut editor = Editor::new(base, Arc::new(project.analysis));
                if let Some(bytes) = project.original_bank {
                    let mut original = SpcFile::parse(&bytes).map_err(|e| e.to_string())?;
                    original.script = editor.base.spc.script.clone();
                    editor.original = Arc::new(Song { path: None, display_name: editor.base.display_name.clone(), spc: original });
                }
                editor.arr = project.arrangement;
                editor.arr.sort();
                self.engine.update_settings(|s| {
                    s.pan = project.pan;
                    s.levels = project.levels;
                });
                editor.modified = restored.is_some();
                if restored.is_none() {
                    path = Some(p);
                }
                editor
            }
        };
        self.clear_draft();
        self.work.projects.draft = restored;
        self.work.projects.current = path;
        self.work.projects.last_save = None;
        self.engine.load_unlisted(ed.original.clone(), 0, true);
        ed.mix = crate::editor::Mix::read(&self.engine.settings);
        self.editor = Some(ed);
        self.tab = Tab::Editor;
        self.work.projects.recover = false;
        Ok(())
    }
    pub fn intent(&mut self, action: Intent) {
        if self.editor.as_ref().is_some_and(|e| e.modified) {
            self.work.projects.pending = Some(action);
        } else if let Err(e) = self.perform(action) {
            self.flash(e);
        }
    }
    pub fn project_menu(&mut self, ui: &mut egui::Ui) {
        ui.menu_button(tr("\u{f0c7}  Proyecto"), |ui| {
            if ui
                .button(tr("\u{f51f}  Nuevo con banco de un SPC…"))
                .on_hover_text(tr("Crea un arreglo vacío con las muestras y la afinación del archivo elegido"))
                .clicked()
            {
                ui.close();
                if let Some(p) = rfd::FileDialog::new().add_filter(tr("Banco de instrumentos SPC"), &["spc"]).pick_file() {
                    self.work.projects.start_bank(p);
                }
            }
            if ui.button(tr("\u{f15b}  Nuevo con instrumentos de demo")).clicked() {
                ui.close();
                self.intent(Intent::New);
            }
            if ui.button(tr("\u{f07c}  Abrir proyecto…")).clicked() {
                ui.close();
                if let Some(p) = rfd::FileDialog::new().add_filter(tr("SPC Deck"), &["spcdeck"]).pick_file() {
                    self.intent(Intent::Open(p));
                }
            }
            if ui.button(tr("\u{f0c7}  Guardar     Ctrl+S")).clicked() {
                ui.close();
                self.save_document(false);
            }
            if ui.button(tr("\u{f56e}  Guardar como…")).clicked() {
                ui.close();
                self.save_document(true);
            }
            if ui.button(tr("\u{f1da}  Recuperar borradores…")).clicked() {
                ui.close();
                self.work.projects.find_drafts();
                if !self.work.projects.recover {
                    self.flash(tr("No hay borradores pendientes de recuperar"));
                }
            }
        });
    }
    pub fn project_frame(&mut self, ctx: &egui::Context) {
        if let (Some(ed), Some(song)) = (&mut self.editor, &self.engine.song) {
            if ed.belongs(song) {
                ed.capture_mix(&self.engine.settings);
            }
        }
        if self.work.projects.closing {
            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
            return;
        }
        if !self.work.projects.recover {
            if let Some(p) = self.work.projects.loaded.take() {
                self.intent(Intent::Open(p));
            }
        }
        let dirty = self.editor.as_ref().is_some_and(|e| e.modified);
        if ctx.input(|i| i.viewport().close_requested()) && dirty {
            ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
            self.work.projects.pending = Some(Intent::Quit);
        }
        if dirty && self.work.projects.last_save.is_none_or(|t| t.elapsed() > Duration::from_secs(12)) {
            self.work.projects.last_save = Some(Instant::now());
            let project = Project::capture(self.editor.as_ref().unwrap());
            if let Err(e) = self.work.projects.autosave(&project) {
                self.flash(trf!("Error en autoguardado · {e}", e));
            }
        }
        if let Some((rx, cancel)) = &self.work.projects.loading {
            let response = egui::Modal::new(egui::Id::unique("read-bank")).show(ctx, |ui| {
                ui.horizontal(|ui| {
                    ui.spinner();
                    ui.label(tr("Analizando instrumentos del SPC…"));
                    ui.button(tr("Cancelar")).clicked()
                })
                .inner
            });
            let result = rx.try_recv();
            if response.inner || response.should_close() || self.work.projects.pending.is_some() {
                cancel.store(true, std::sync::atomic::Ordering::Relaxed);
                self.work.projects.loading = None;
            } else if matches!(result, Err(std::sync::mpsc::TryRecvError::Empty)) {
                ctx.request_repaint_after(Duration::from_millis(50));
            } else {
                self.work.projects.loading = None;
                match result {
                    Ok(Ok(bank)) => self.intent(Intent::Bank(bank)),
                    Ok(Err(e)) => self.flash(e),
                    Err(_) => self.flash(tr("Se interrumpió la lectura del banco")),
                }
            }
            return;
        }
        if self.work.projects.recover {
            let mut choice = None;
            let mut later = false;
            egui::Modal::new(egui::Id::unique("recover")).show(ctx, |ui| {
                ui.set_width(460.);
                ui.heading(tr("\u{f1da}  Borradores recuperables"));
                ui.weak(tr("Al recuperar uno, los demás siguen disponibles en Proyecto."));
                egui::ScrollArea::vertical().max_height(320.).show(ui, |ui| {
                    for draft in &self.work.projects.candidates {
                        ui.separator();
                        ui.strong(&draft.title);
                        ui.horizontal(|ui| {
                            ui.weak(&draft.date);
                            if ui.button(tr("\u{f07c}  Recuperar")).clicked() {
                                choice = Some((draft.path.clone(), true));
                            }
                            let confirm = &mut self.work.projects.confirm_discard;
                            if confirm.as_ref() == Some(&draft.path) {
                                if ui.button(egui::RichText::new(tr("Eliminar")).color(crate::theme::RED)).clicked() {
                                    choice = Some((draft.path.clone(), false));
                                }
                                if ui.button(tr("Cancelar")).clicked() {
                                    *confirm = None;
                                }
                            } else if ui.button(tr("\u{f2ed}  Descartar")).clicked() {
                                *confirm = Some(draft.path.clone());
                            }
                        });
                    }
                });
                if ui.button(tr("Más tarde")).clicked() {
                    later = true;
                }
            });
            if later {
                self.work.projects.recover = false;
            }
            if let Some((path, open)) = choice {
                if open {
                    self.work.projects.recover = false;
                    self.intent(Intent::Open(path));
                } else {
                    if let Err(e) = Draft::recover(&path).and_then(Draft::discard) {
                        self.flash(e);
                    }
                    self.work.projects.find_drafts();
                }
            }
            return;
        }
        if self.work.projects.pending.is_some() {
            egui::Modal::new(egui::Id::unique("changes")).show(ctx, |ui| {
                ui.heading(tr("Hay cambios en el proyecto"));
                ui.label(tr("Guarda el proyecto para conservar las notas y los instrumentos."));
                ui.horizontal(|ui| {
                    let save = ui.button(tr("\u{f0c7}  Guardar")).clicked();
                    let discard = ui.button(tr("Descartar")).clicked();
                    if discard || (save && self.save_document(false)) {
                        let action = self.work.projects.pending.take().unwrap();
                        if let Err(e) = self.perform(action) {
                            self.flash(e);
                        }
                    }
                    if ui.button(tr("Cancelar")).clicked() {
                        self.work.projects.pending = None;
                    }
                });
            });
        } else if let Some(ed) = self.editor.as_mut().filter(|e| e.midi_preview.is_some()) {
            ed.midi_dialog(ctx);
        } else if ctx.input(|i| i.modifiers.command && i.key_pressed(egui::Key::S)) {
            self.save_document(false);
        }
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn recover_before_opening_another_project() {
        let ctx = egui::Context::default();
        let mut app = DeckApp::create(&ctx, vec![], false, Some("keys:0:test".into()));
        app.engine.acquire();
        app.intent(Intent::New);
        app.engine.update_settings(|s| s.pan[4] = 0.375);
        ctx.run_ui(Default::default(), |_| app.project_frame(&ctx)).textures_delta.clear();
        let draft = app.work.projects.draft.take().unwrap().path.clone();
        let file = draft.with_file_name("prueba.spcdeck");
        let saved = Project::read(&draft).unwrap();
        assert_eq!(saved.pan[4], 0.375);
        saved.write(&file).unwrap();
        // A new launch with a command-line path must not erase an unreviewed draft.
        app.editor = None;
        app.work.projects.find_drafts();
        assert!(app.work.projects.recover);
        app.work.projects.loaded = Some(file.clone());
        ctx.run_ui(Default::default(), |_| app.project_frame(&ctx)).textures_delta.clear();
        assert!(app.editor.is_none() && draft.exists());
        app.intent(Intent::Open(draft.clone()));
        assert!(app.editor.as_ref().unwrap().modified);
        ctx.run_ui(Default::default(), |_| app.project_frame(&ctx)).textures_delta.clear();
        assert!(matches!(app.work.projects.pending, Some(Intent::Open(_))));
        assert!(draft.exists());
        app.work.projects.pending = None;
        app.work.projects.current = Some(file.clone());
        assert!(app.save_document(false));
        assert!(!draft.exists());
        assert_eq!(Project::read(&file).unwrap().pan[4], 0.375);
        fs::remove_file(&file).unwrap();
        fs::remove_dir(file.parent().unwrap()).unwrap();
    }
    #[test]
    fn shared_brr_survives_undo_and_reopen() {
        use crate::inspector::Inspector;
        use spcdeck_engine::spc_core::brr;
        let mut spc = spcdeck_engine::spc_core::demo::demo_spc();
        let dir = spc.dsp[0x5d] as usize * 256;
        spc.ram.copy_within(dir + 4..dir + 8, dir);
        let before = spc.ram.clone();
        let addr = u16::from_le_bytes([before[dir], before[dir + 1]]);
        let pcm = brr::decode_sample(&before, addr, addr, 4096).pcm;
        let reversed: Vec<i16> = pcm[..16].iter().rev().map(|s| s / 2).collect();
        let expected = brr::encode(&reversed, Some(0)).0;
        let a = Arc::new(spc_tools::analyze(&spc, &Default::default()));
        let mut ed = Editor::new(Arc::new(Song { path: None, display_name: "Banco compartido".into(), spc }), a);
        Inspector::test_recode(&mut ed).unwrap();
        let after = ed.base.spc.ram.clone();
        let new = u16::from_le_bytes([after[dir], after[dir + 1]]) as usize;
        assert_ne!(new, addr as usize);
        let mut wanted = before.clone();
        wanted[new..new + 9].copy_from_slice(&expected);
        wanted[dir..dir + 4].copy_from_slice(&(new as u16).to_le_bytes().repeat(2));
        assert!(after == wanted);
        assert!(ed.original.spc.ram == before);
        assert_eq!(ed.analysis.samples[&0].length, 16);
        assert!(ed.analysis.samples[&0].looped);
        assert_eq!(ed.analysis.samples[&1].length, 32);
        ed.undo();
        assert!(ed.base.spc.ram == before);
        ed.redo();
        assert!(ed.base.spc.ram == after);
        let dir = drafts::directory().unwrap();
        fs::create_dir_all(&dir).unwrap();
        let file = dir.join("banco.spcdeck");
        Project::capture(&ed).write(&file).unwrap();
        let saved = Project::read(&file).unwrap();
        assert!(SpcFile::parse(&saved.bank).unwrap().ram == after);
        assert_eq!(saved.analysis.samples[&0].length, 16);
        let ctx = egui::Context::default();
        let mut app = DeckApp::create(&ctx, vec![], false, Some("keys:0:test".into()));
        app.engine.acquire();
        app.perform(Intent::Open(file.clone())).unwrap();
        let reopened = app.editor.as_ref().unwrap();
        assert!(reopened.original.spc.ram == before && reopened.base.spc.ram == after);
        assert!(reopened.belongs(app.engine.song.as_ref().unwrap()));
        fs::remove_file(&file).unwrap();
        fs::remove_dir(dir).unwrap();

        ed.undo();
        for b in &mut Arc::make_mut(&mut ed.base).spc.ram[..] {
            if *b == 0 {
                *b = 1;
            }
        }
        let before = ed.base.spc.ram.clone();
        assert!(Inspector::test_recode(&mut ed).is_err());
        assert!(ed.base.spc.ram == before);
    }

    #[test]
    fn export_uses_the_chosen_revision_even_after_saving() {
        use crate::editor::ExportSource::*;
        let spc = spcdeck_engine::spc_core::demo::demo_spc();
        let a = Arc::new(spc_tools::analyze(&spc, &Default::default()));
        let mut ed = Editor::new(Arc::new(Song { path: None, display_name: "Revisiones".into(), spc }), a);
        let first = ed.listen();
        let n = ed.arr.notes.len();
        ed.checkpoint();
        ed.arr.notes.remove(0);
        ed.modified = false;
        assert!(ed.stale && ed.source == Project);
        let (current, a) = ed.export_input();
        assert!(!Arc::ptr_eq(&first, &current));
        assert_eq!(a.unwrap().notes.len(), n - 1);
        ed.source = LastPreview;
        let (old, a) = ed.export_input();
        assert!(Arc::ptr_eq(&first, &old));
        assert_eq!(a.unwrap().notes.len(), n);
        ed.source = Original;
        assert!(Arc::ptr_eq(&ed.export_input().0, &ed.original));
        ed.undo();
        assert!(ed.source == Project);
        assert_eq!(ed.export_input().1.unwrap().notes.len(), n);
    }
    #[test]
    fn mix_save_reopen_bake_and_render() {
        use crate::editor::Mix;
        use spcdeck_engine::{export::export_wav, LoopMode, PlaybackSettings};
        // The built-in demo always runs. Optionally exercise a local SPC without bundling it.
        let ctx = egui::Context::default();
        let mut app = DeckApp::create(&ctx, vec![], false, Some("keys:0:test".into()));
        app.engine.acquire();
        let dir = drafts::directory().unwrap();
        fs::create_dir_all(&dir).unwrap();
        let mut songs = vec![spcdeck_engine::spc_core::demo::demo_spc()];
        if let Some(file) = std::env::var_os("SPCDECK_TEST_SONG") {
            songs.push(SpcFile::parse(&fs::read(file).unwrap()).unwrap());
        }
        for (i, spc) in songs.into_iter().enumerate() {
            let a = Arc::new(spc_tools::analyze(&spc, &Default::default()));
            let title = spc.tags.title.clone();
            let mut ed = Editor::new(Arc::new(Song { path: None, display_name: title.clone(), spc }), a);
            ed.mix.pan[0] = -1.;
            ed.mix.levels[1] = 0.5;
            let mix = ed.mix;
            let path = dir.join("mezcla.spcdeck");
            let render = |ed: &Editor, tag: &str| {
                let mut settings = PlaybackSettings { loop_mode: LoopMode::Count(1), fade_seconds: Some(0.), ..Default::default() };
                ed.mix.apply(&mut settings);
                let (song, a) = ed.export_input();
                let file = dir.join(format!("{tag}.wav"));
                export_wav(&file, &song, a, &settings, 32000).unwrap();
                let bytes = fs::read(file).unwrap();
                assert_eq!(&bytes[..4], b"RIFF");
                let mut energy = [0f64; 2];
                for pair in bytes[44..].as_chunks::<4>().0 {
                    for ch in 0..2 {
                        energy[ch] += (i16::from_le_bytes([pair[ch * 2], pair[ch * 2 + 1]]) as f64).powi(2);
                    }
                }
                assert!(energy.iter().all(|&x| x > 0.));
                energy
            };
            let before = render(&ed, "antes");
            Project::capture(&ed).write(&path).unwrap();
            app.perform(Intent::Open(path.clone())).unwrap();
            let ed = app.editor.as_mut().unwrap();
            assert_eq!(ed.mix, mix);
            assert_eq!(Mix::read(&app.engine.settings), mix);
            assert_eq!(render(ed, "reabierto"), before);
            let orig = ed.arr.notes.clone();
            ed.bake().unwrap();
            assert_eq!(ed.mix, Mix::UNITY);
            assert!(ed.bake().is_err());
            assert!(ed.arr.notes.iter().filter(|n| n.voice == 0).all(|n| n.vol_r == 0));
            for (a, b) in orig.iter().zip(&ed.arr.notes).filter(|(n, _)| n.voice == 1) {
                assert_eq!((a.vol_l as f32 * 0.5).round() as i8, b.vol_l);
            }
            let fixed = ed.arr.notes.clone();
            ed.undo();
            assert_eq!(ed.mix, mix);
            assert_eq!(ed.arr.notes, orig);
            ed.redo();
            assert_eq!(ed.mix, Mix::UNITY);
            assert_eq!(ed.arr.notes, fixed);
            app.apply_mix_change();
            assert_eq!(Mix::read(&app.engine.settings), Mix::UNITY);
            let ed = app.editor.as_ref().unwrap();
            let after = render(ed, "fijado");
            Project::capture(ed).write(&path).unwrap();
            app.perform(Intent::Open(path.clone())).unwrap();
            assert_eq!(render(app.editor.as_ref().unwrap(), "final"), after);
            let ratios = [(after[0] / before[0]).sqrt(), (after[1] / before[1]).sqrt()];
            println!("Mezcla {title} · relación RMS tras fijar {ratios:?}");
            if i == 0 {
                assert!(ratios.iter().all(|x| (x - 1.).abs() < 0.015));
            }
        }
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn blank_and_midi_projects_survive_without_bank() {
        use spcdeck_engine::{export::render_song, PlaybackSettings};
        let ctx = egui::Context::default();
        let mut app = DeckApp::create(&ctx, vec![], false, Some("keys:0:test".into()));
        app.engine.acquire();
        let dir = std::env::temp_dir().join(format!("componer-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        let path = dir.join("base.spc");
        let song = spcdeck_engine::spc_core::demo::demo_spc();
        fs::write(&path, song.to_bytes()).unwrap();
        let bank = read_bank(path.clone(), || false).unwrap();
        let midi = spc_tools::midi::export_midi(&bank.1, &song.tags, &Default::default());
        app.perform(Intent::Bank(bank)).unwrap();
        fs::remove_file(&path).unwrap();
        let filename = dir.join("test.spcdeck");
        let ed = app.editor.as_mut().unwrap();
        assert!(ed.arr.notes.is_empty());
        ed.add_note(0, 60, 0.);
        ed.add_note(0, 62, 8000.);
        ed.add_note(1, 55, 16000.);
        assert_eq!(ed.arr.notes.len(), 3);
        let original = ed.arr.notes.clone();
        let exported = |ed: &Editor| {
            let (song, a) = ed.export_input();
            let notes = a.as_ref().unwrap();
            let bytes = spc_tools::midi::export_midi(notes, &song.spc.tags, &Default::default());
            let back = spc_tools::import::midi(&bytes, &ed.analysis).unwrap();
            assert_eq!(back.notes.len(), ed.arr.notes.len());
            for (n, m) in ed.arr.notes.iter().zip(&back.notes) {
                assert!(n.start.abs_diff(m.start) <= 18 && n.end.abs_diff(m.end) <= 18);
                assert_eq!(ed.analysis.is_percussive(n), ed.analysis.is_percussive(m));
                if !ed.analysis.is_percussive(n) {
                    assert_eq!(ed.analysis.note_number(n), ed.analysis.note_number(m));
                }
            }
            let pcm = render_song(&song, a, &PlaybackSettings { fade_seconds: Some(0.), ..Default::default() }, 32000);
            assert!(pcm.iter().any(|v| v.unsigned_abs() > 100));
            (bytes, pcm)
        };
        for case in ["blank", "midi"] {
            let ed = app.editor.as_mut().unwrap();
            if case == "midi" {
                assert!(ed.prepare_midi(&midi[..9], "fallo.mid".into()).is_err());
                assert!(!ed.modified);
                ed.prepare_midi(&midi, "prueba.mid".into()).unwrap();
                assert_eq!(ed.arr.notes, original);
                assert!(!ed.modified);
                ed.midi_preview = None;
                assert_eq!(ed.arr.notes, original);
                ed.prepare_midi(&midi, "prueba.mid".into()).unwrap();
                let previous_end = ed.arr.end;
                let previous_bpm = ed.analysis.bpm;
                ed.accept_midi();
                assert_eq!(ed.arr.notes.len(), 90);
                ed.undo();
                assert_eq!(ed.arr.notes, original);
                assert_eq!((ed.arr.end, ed.analysis.bpm), (previous_end, previous_bpm));
                ed.redo();
                assert_eq!(ed.arr.notes.len(), 90);
            }
            let before = exported(ed);
            let spc = ed.build().unwrap().to_bytes();
            assert!(SpcFile::parse(&spc).is_ok());
            if let Some(out) = std::env::var_os("SPCDECK_COMPOSITION_DIR") {
                fs::write(PathBuf::from(out).join(format!("{case}.spc")), spc).unwrap();
            }
            let notes = ed.arr.notes.clone();
            Project::capture(ed).write(&filename).unwrap();
            app.perform(Intent::Open(filename.clone())).unwrap();
            let ed = app.editor.as_ref().unwrap();
            assert_eq!(notes, ed.arr.notes);
            assert!(before == exported(ed));
        }
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn roundtrip_without_original_file() {
        let s = spcdeck_engine::spc_core::demo::demo_spc();
        let a = Arc::new(spc_tools::analyze(&s, &Default::default()));
        let mut ed = Editor::new(Arc::new(Song { path: None, display_name: "Original".into(), spc: s }), a);
        ed.arr.notes[0].vol_l = -15;
        let p = std::env::temp_dir().join(format!("prueba-{}.spcdeck", std::process::id()));
        Project::capture(&ed).write(&p).unwrap();
        let back = Project::read(&p).unwrap();
        assert_eq!(ed.arr.notes, back.arrangement.notes);
        let mut broken = back;
        broken.arrangement.notes[0].voice = 8;
        assert!(broken.write(&p).is_err());
        assert_eq!(ed.arr.notes, Project::read(&p).unwrap().arrangement.notes);
        fs::remove_file(p).unwrap();
    }
}
