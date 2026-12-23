//! `spcdeck-gui` — graphical SPC player.

use spcdeck_i18n::tr;
mod app;
mod drafts;
mod editor;
mod engine_slot;
mod history;
mod inspector;
mod laboratory;
mod practice_ui;
mod project;
mod repair_ui;
mod tags;
mod theme;
mod views;
mod widgets;
mod workbench;

use std::path::PathBuf;

fn egui_icon(image: image::RgbaImage) -> eframe::egui::IconData {
    eframe::egui::IconData { width: image.width(), height: image.height(), rgba: image.into_raw() }
}
fn main() -> eframe::Result {
    spcdeck_i18n::setup(&spcdeck_engine::Config::load().language);
    let mut files: Vec<PathBuf> = Vec::new();
    let mut audio = true;
    let mut screenshot: Option<String> = None;
    for a in std::env::args().skip(1) {
        if a == "--no-audio" {
            audio = false;
        } else if let Some(s) = a.strip_prefix("--screenshot=") {
            screenshot = Some(s.to_string());
        } else if a == "--help" || a == "-h" {
            println!("{}", tr("spcdeck-gui [archivos .spc, .spcdeck, .zip, .7z, .rsn | carpetas] [--no-audio]"));
            return Ok(());
        } else if a == "--version" || a == "-V" {
            println!("spcdeck-gui {}", env!("CARGO_PKG_VERSION"));
            return Ok(());
        } else {
            files.push(PathBuf::from(a));
        }
    }
    let icon = image::load_from_memory(include_bytes!("../assets/spcdeck.png")).expect("icono").into_rgba8();
    let options = eframe::NativeOptions {
        viewport: eframe::egui::ViewportBuilder::default()
            .with_title(tr("SPC Deck"))
            .with_app_id("spcdeck")
            .with_icon(egui_icon(icon))
            .with_inner_size([1440.0, 940.0])
            .with_min_inner_size([960.0, 640.0]),
        ..Default::default()
    };
    eframe::run_native(tr("SPC Deck"), options, Box::new(move |cc| Ok(Box::new(app::DeckApp::new(cc, files, audio, screenshot)))))
}

#[cfg(test)]
mod headless;
