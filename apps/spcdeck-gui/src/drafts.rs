//! Per-window recovery. A separate lock survives atomic replacement of the project file.
//! The OS releases it on a crash, so stale PID checks and timeouts are unnecessary.
use spcdeck_i18n::tr;
use serde::Deserialize;
use std::{
    fs::{self, File},
    io::Read,
    path::{Path, PathBuf},
    time::{SystemTime, UNIX_EPOCH},
};

#[cfg(not(test))]
pub fn directory() -> Option<PathBuf> {
    dirs::state_dir().or_else(dirs::data_local_dir).map(|p| p.join("spcdeck"))
}
#[cfg(test)]
pub fn directory() -> Option<PathBuf> {
    Some(std::env::temp_dir().join(format!("deck-{}-{:?}", std::process::id(), std::thread::current().id())))
}

fn reserved(name: &str) -> bool {
    name == "autoguardado.spcdeck" || (name.starts_with("autoguardado-") && name.ends_with(".spcdeck"))
}
pub fn is_draft(path: &Path) -> bool {
    path.file_name().and_then(|n| n.to_str()).is_some_and(reserved)
        && directory().is_some_and(|dir| path.parent().is_some_and(|p| p == dir || p.canonicalize().ok().is_some_and(|d| d == dir)))
}

pub struct Draft {
    pub path: PathBuf,
    _lock: File,
}
impl Drop for Draft {
    fn drop(&mut self) {
        // Release immediately even if a concurrently spawned process has not yet exec'd.
        let _ = self._lock.unlock();
    }
}
impl Draft {
    pub fn new() -> Result<Self, String> {
        let dir = directory().ok_or(tr("Carpeta de recuperación no disponible"))?;
        fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
        let stamp = SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default().as_nanos();
        let path = dir.join(format!("autoguardado-{}-{stamp}.spcdeck", std::process::id()));
        if path.try_exists().map_err(|e| e.to_string())? {
            return Err(tr("Ya existe este borrador").into());
        }
        Self::lock(path)
    }
    fn lock(path: PathBuf) -> Result<Self, String> {
        let lock =
            File::options().create(true).truncate(false).read(true).write(true).open(path.with_extension("lock")).map_err(|e| e.to_string())?;
        lock.try_lock().map_err(|_| tr("El borrador está en uso en otra ventana"))?;
        Ok(Self { path, _lock: lock })
    }
    pub fn recover(path: &Path) -> Result<Self, String> {
        if !is_draft(path) {
            return Err(tr("Ruta de recuperación no válida").into());
        }
        let draft = Self::lock(path.into())?;
        if !path.symlink_metadata().is_ok_and(|m| m.is_file()) {
            return Err(tr("El borrador ya no está disponible").into());
        }
        Ok(draft)
    }
    pub fn discard(self) -> Result<(), String> {
        if let Err(e) = fs::remove_file(&self.path) {
            if e.kind() != std::io::ErrorKind::NotFound {
                return Err(e.to_string());
            }
        }
        let _ = fs::remove_file(self.path.with_extension("lock"));
        Ok(())
    }
}

pub struct Candidate {
    pub path: PathBuf,
    pub title: String,
    pub date: String,
}

pub fn available() -> Vec<Candidate> {
    let Some(files) = directory().and_then(|d| fs::read_dir(d).ok()) else { return Vec::new() };
    let mut candidates = Vec::new();
    for entry in files.flatten() {
        let path = entry.path();
        if !entry.file_name().to_str().is_some_and(reserved) {
            continue;
        }
        let Ok(_guard) = Draft::recover(&path) else { continue };
        // The project name precedes the embedded bank. Do not load every bank into memory.
        let mut header = Vec::new();
        let _ = File::open(&path).and_then(|f| f.take(4096).read_to_end(&mut header));
        let prefix = String::from_utf8_lossy(&header);
        let title = prefix
            .split_once("\"name\":")
            .and_then(|(_, tail)| String::deserialize(&mut serde_json::Deserializer::from_str(tail)).ok())
            .unwrap_or_else(|| tr("Proyecto recuperable").into());
        let modified = entry.metadata().and_then(|m| m.modified()).unwrap_or(UNIX_EPOCH);
        let d = time::OffsetDateTime::from(modified);
        let date = format!("{}  {:02}:{:02}:{:02} UTC", d.date(), d.hour(), d.minute(), d.second());
        candidates.push((modified, Candidate { path, title, date }));
    }
    candidates.sort_by_key(|(t, _)| std::cmp::Reverse(*t));
    candidates.into_iter().map(|(_, c)| c).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn two_crashed_processes_release_their_drafts() {
        const VAR: &str = "SPCDECK_TEST_CRASH_FILE";
        if let Some(path) = std::env::var_os(VAR) {
            let d = Draft::lock(path.into()).unwrap();
            fs::write(&d.path, br#"{"name":"Ventana"}"#).unwrap();
            std::thread::sleep(std::time::Duration::from_secs(15));
            return;
        }
        let dir = directory().unwrap();
        fs::create_dir_all(&dir).unwrap();
        let mut children: Vec<_> = (0..2)
            .map(|n| {
                let path = dir.join(format!("autoguardado-{n}.spcdeck"));
                let proc = std::process::Command::new(std::env::current_exe().unwrap())
                    .args(["--exact", "drafts::tests::two_crashed_processes_release_their_drafts"])
                    .env(VAR, &path)
                    .stdout(std::process::Stdio::null())
                    .spawn()
                    .unwrap();
                (proc, path)
            })
            .collect();
        let start = std::time::Instant::now();
        while !children.iter().all(|(_, p)| fs::metadata(p).is_ok_and(|m| m.len() > 0)) {
            assert!(start.elapsed().as_secs() < 10);
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        assert!(available().is_empty());
        for (n, (proc, _)) in children.iter_mut().enumerate() {
            proc.kill().unwrap();
            proc.wait().unwrap();
            assert_eq!(available().len(), n + 1);
        }
        for (_, path) in children {
            Draft::recover(&path).unwrap().discard().unwrap();
        }
        fs::remove_dir(dir).unwrap();
    }

    #[test]
    fn two_live_windows_and_legacy_draft_are_independent() {
        let a = Draft::new().unwrap();
        let b = Draft::new().unwrap();
        let paths = [a.path.clone(), b.path.clone()];
        for (i, path) in paths.iter().enumerate() {
            fs::write(path, format!("{{\"name\":\"Tema {i}\"}}")).unwrap();
        }
        assert_ne!(paths[0], paths[1]);
        assert!(available().is_empty());
        assert!(Draft::recover(&paths[0]).is_err());
        drop(a);
        assert_eq!(available()[0].title, "Tema 0");
        drop(b);
        assert_eq!(available().len(), 2);
        let first = Draft::recover(&paths[0]).unwrap();
        let second = Draft::recover(&paths[1]).unwrap();
        first.discard().unwrap();
        assert!(paths[1].exists());
        second.discard().unwrap();
        let legacy = directory().unwrap().join("autoguardado.spcdeck");
        fs::write(&legacy, b"{}").unwrap();
        assert_eq!(available()[0].path, legacy);
        Draft::recover(&legacy).unwrap().discard().unwrap();
        fs::remove_dir(directory().unwrap()).unwrap();
    }
}
