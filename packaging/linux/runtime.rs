//! Minimal Linux x86-64 type 2 launcher. Extract to a private directory without
//! FUSE and preserve the caller's working directory for relative song paths.
use std::env;
use std::fs::{self, DirBuilder, File};
use std::io::{self, Read};
use std::os::unix::fs::DirBuilderExt;
use std::path::{Path, PathBuf};
use std::process::Command;

struct Scratch(PathBuf);
impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}
fn extract(image: &Path, offset: u64, dir: &Path) -> io::Result<()> {
    if dir.try_exists()? {
        return Err(io::Error::other("El destino de extracción ya existe"));
    }
    let status = Command::new("unsquashfs")
        .args(["-quiet", "-no-progress", "-processors", "2", "-offset"])
        .arg(offset.to_string())
        .arg("-d")
        .arg(dir)
        .arg(image)
        .status()
        .map_err(|e| io::Error::other(format!("Se necesita unsquashfs (squashfs-tools) · {e}")))?;
    if !status.success() {
        return Err(io::Error::other("No se pudo extraer la AppImage"));
    }
    Ok(())
}
fn run() -> io::Result<i32> {
    let image = env::current_exe()?;
    let mut header = [0u8; 64];
    File::open(&image)?.read_exact(&mut header)?;
    let off = u64::from_le_bytes(header[40..48].try_into().unwrap())
        + u16::from_le_bytes([header[58], header[59]]) as u64 * u16::from_le_bytes([header[60], header[61]]) as u64;
    let mut args = env::args_os().skip(1).peekable();
    match args.peek().and_then(|s| s.to_str()) {
        Some("--appimage-offset") => {
            println!("{off}");
            return Ok(0);
        }
        Some("--appimage-version") => {
            println!("SPC Deck · AppImage tipo 2 · extracción con squashfs-tools");
            return Ok(0);
        }
        Some("--appimage-extract") => {
            extract(&image, off, Path::new("squashfs-root"))?;
            return Ok(0);
        }
        Some("--appimage-extract-and-run") => {
            args.next();
        }
        _ => {}
    }
    let tmp = env::temp_dir().canonicalize()?.join(format!(
        "spcdeck-{}-{}",
        std::process::id(),
        std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap_or_default().as_nanos()
    ));
    DirBuilder::new().mode(0o700).create(&tmp)?;
    let guard = Scratch(tmp);
    let appdir = guard.0.join("AppDir");
    extract(&image, off, &appdir)?;
    let status = Command::new(appdir.join("AppRun")).args(args).env("APPDIR", &appdir).env("APPIMAGE", image).status()?;
    Ok(status.code().unwrap_or(1))
}
fn main() {
    match run() {
        Ok(code) => std::process::exit(code),
        Err(e) => {
            eprintln!("SPC Deck · {e}");
            std::process::exit(1)
        }
    }
}
