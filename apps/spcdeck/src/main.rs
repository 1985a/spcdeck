//! `spcdeck` — terminal SPC player: interactive TUI plus scriptable commands.

mod cli;
mod tui;

use clap::{Args, CommandFactory, FromArgMatches, Parser, Subcommand};
use std::path::PathBuf;

#[derive(Parser)]
#[command(name = "spcdeck", version, about = "Reproductor de música SPC (SNES) para la terminal de Linux")]
struct Cli {
    #[command(subcommand)]
    command: Option<Command>,
    /// Archivos, carpetas, .zip, .rsn o .7z para abrir en la interfaz de terminal.
    files: Vec<PathBuf>,
    /// Sin salida de audio (solo visualización).
    #[arg(long)]
    no_audio: bool,
}

#[derive(Args, Clone, Debug, Default)]
pub struct SoundArgs {
    /// Interpolación: linear, cubic, gaussian, sinc.
    #[arg(long, default_value = "gaussian")]
    pub interp: String,
    /// Transponer en semitonos (-6..6).
    #[arg(long, default_value_t = 0, allow_hyphen_values = true)]
    pub pitch: i32,
    /// Velocidad en % (cambia también el tono), 1..800.
    #[arg(long, default_value_t = 100.0)]
    pub speed: f64,
    /// Tempo en % sin cambiar el tono (para practicar), 25..200.
    #[arg(long, default_value_t = 100.0)]
    pub tempo: f64,
    /// Volumen 0..100 (escala de volumen percibido; 100 = nivel normal de la consola).
    #[arg(long, default_value_t = 100.0)]
    pub volume: f64,
    /// Canales a silenciar, p. ej. 1,3,8.
    #[arg(long, value_delimiter = ',')]
    pub mute: Vec<u8>,
    /// Escuchar solo este canal (1-8).
    #[arg(long)]
    pub solo: Option<u8>,
    /// Veces que se repite el bucle antes del fundido.
    #[arg(long, default_value_t = 2)]
    pub loops: u32,
    /// Repetir para siempre.
    #[arg(long)]
    pub infinite: bool,
    /// Usar la duración de las etiquetas ID666 en vez de detectar el bucle.
    #[arg(long)]
    pub tag_length: bool,
    /// Duración del fundido en segundos.
    #[arg(long)]
    pub fade: Option<f64>,
    /// Refuerzo de graves.
    #[arg(long)]
    pub bass: bool,
    /// Quitar el filtro paso bajo analógico de la consola (activado por defecto).
    #[arg(long)]
    pub no_lowpass: bool,
}

#[derive(Subcommand)]
enum Command {
    /// Interfaz de terminal (lo mismo que sin subcomando).
    Tui {
        files: Vec<PathBuf>,
        #[arg(long)]
        no_audio: bool,
    },
    /// Reproducir sin interfaz.
    Play {
        file: PathBuf,
        #[command(flatten)]
        sound: SoundArgs,
    },
    /// Grabar a WAV, FLAC u OGG y separar los canales en WAV.
    Render {
        files: Vec<PathBuf>,
        /// Salida .wav, .flac, .ogg (un solo SPC) o carpeta de WAV.
        #[arg(short, long)]
        output: Option<PathBuf>,
        /// Frecuencia de muestreo de salida.
        #[arg(long, default_value_t = 48000, value_parser=clap::value_parser!(u32).range(8000..=192000))]
        rate: u32,
        /// Además de la mezcla, una pista WAV por canal.
        #[arg(long)]
        stems: bool,
        #[command(flatten)]
        sound: SoundArgs,
    },
    /// Exportar MIDI, Impulse Tracker, muestras, MusicXML o PDF.
    Export {
        file: PathBuf,
        /// Carpeta de salida.
        #[arg(short, long)]
        output: Option<PathBuf>,
        /// Archivo MIDI con una pista por canal.
        #[arg(long)]
        midi: bool,
        /// Módulo Impulse Tracker (.it) con los samples, envolventes y notas (OpenMPT, Schism…).
        #[arg(long)]
        it: bool,
        /// Instrumentos BRR como WAV (con punto de bucle y nota raíz).
        #[arg(long)]
        samples: bool,
        /// Partitura por canales en MusicXML.
        #[arg(long)]
        musicxml: bool,
        /// Partitura de estudio para piano.
        #[arg(long)]
        pdf: bool,
        /// Vueltas del bucle a escribir en el MIDI.
        #[arg(long, default_value_t = 1)]
        loops: u32,
        /// Transponer el MIDI en semitonos.
        #[arg(long, default_value_t = 0, allow_hyphen_values = true)]
        transpose: i32,
    },
    /// Paquete para DAW: pistas por canal sin eco, eco, mezcla, MIDI, SoundFont, SFZ y guía.
    Daw {
        file: PathBuf,
        /// Carpeta donde crear el paquete (dentro va una carpeta con el nombre de la canción).
        #[arg(short, long)]
        output: Option<PathBuf>,
        /// Frecuencia de los WAV (32000 = la del chip, sin convertir).
        #[arg(long, default_value_t = 48000, value_parser=clap::value_parser!(u32).range(8000..=192000))]
        rate: u32,
        /// Bits de los WAV: 32 (coma flotante) o 24.
        #[arg(long, default_value = "32", value_parser = ["24", "32"])]
        bits: String,
        /// Vueltas del bucle.
        #[arg(long, default_value_t = 2, value_parser=clap::value_parser!(u32).range(1..=16))]
        loops: u32,
    },
    /// Etiquetas y análisis: bucle, BPM, afinación de los samples.
    Info {
        file: PathBuf,
        /// Listar las primeras notas de cada canal.
        #[arg(long)]
        notes: bool,
    },
    /// Depurador simple: puntos de ruptura, trucos DSP, escritura a puertos.
    Debug {
        file: PathBuf,
        /// Detener cuando PC llegue a esta dirección (hex, p. ej. 0A3F).
        #[arg(long = "break")]
        breakpoint: Option<String>,
        /// Forzar un registro DSP: REG=VAL en hex, p. ej. 5C=00. Repetible.
        #[arg(long = "dsp-cheat")]
        dsp_cheat: Vec<String>,
        /// Escribir a un puerto del SPC700: N=VAL, p. ej. 0=14. Repetible.
        #[arg(long)]
        port: Vec<String>,
        /// Mostrar las primeras N instrucciones ejecutadas.
        #[arg(long, default_value_t = 0)]
        trace: usize,
        /// Segundos a emular.
        #[arg(long, default_value_t = 10.0)]
        seconds: f64,
    },
    /// Ver o cambiar las etiquetas ID666 (sin tocar la música).
    Tags {
        file: PathBuf,
        /// Guardar en otro archivo en vez de sobrescribir.
        #[arg(short, long)]
        output: Option<PathBuf>,
        #[arg(long)]
        title: Option<String>,
        #[arg(long)]
        game: Option<String>,
        #[arg(long)]
        artist: Option<String>,
        #[arg(long)]
        dumper: Option<String>,
        #[arg(long)]
        comment: Option<String>,
        #[arg(long)]
        date: Option<String>,
        /// Duración en segundos antes del fundido.
        #[arg(long)]
        seconds: Option<u32>,
        /// Fundido en milisegundos.
        #[arg(long)]
        fade: Option<u32>,
        /// Poner intro y bucle detectados (duración = intro + 2 vueltas).
        #[arg(long)]
        detect_loop: bool,
    },
    /// Ediciones al SPC: reemplazar instrumentos, recortar la intro, reconstruir.
    Edit {
        #[command(subcommand)]
        action: EditCmd,
    },
    /// Guardar la canción de demostración incluida como .spc.
    Demo {
        #[arg(short, long, default_value = "demo.spc")]
        output: PathBuf,
    },
}

#[derive(Subcommand)]
pub enum EditCmd {
    /// Reemplazar un instrumento por un WAV (afinado para que la canción no desafine).
    ReplaceSample {
        file: PathBuf,
        /// Número de instrumento (SRC) en hex, p. ej. 03. Mira `spcdeck info`.
        #[arg(long)]
        srcn: String,
        #[arg(long)]
        wav: PathBuf,
        #[arg(short, long)]
        output: PathBuf,
    },
    /// Guardar la canción desde un punto (quita la intro o lo que haya antes).
    Trim {
        file: PathBuf,
        /// Segundo desde el que empieza la nueva canción.
        #[arg(long)]
        from: f64,
        #[arg(short, long)]
        output: PathBuf,
    },
    /// Reescribir la canción con el reproductor de SPC Deck (opcionalmente sin
    /// algunos canales o transpuesta): el mismo formato que guarda el editor.
    Rebuild {
        file: PathBuf,
        /// Canales a quitar, p. ej. 3,8.
        #[arg(long, value_delimiter = ',')]
        drop: Vec<u8>,
        /// Transponer todo en semitonos.
        #[arg(long, default_value_t = 0, allow_hyphen_values = true)]
        transpose: i32,
        #[arg(short, long)]
        output: PathBuf,
    },
}

/// The command line with its help in the language in use. The help is
/// written in Spanish in the doc comments; each text is looked up in the
/// catalogue (clap's own headings stay as clap writes them).
pub fn localized_command() -> clap::Command {
    fn translate(mut c: clap::Command) -> clap::Command {
        if let Some(a) = c.get_about().map(|s| s.to_string()) {
            c = c.about(spcdeck_i18n::tr_owned(&a));
        }
        if let Some(a) = c.get_long_about().map(|s| s.to_string()) {
            c = c.long_about(spcdeck_i18n::tr_owned(&a));
        }
        c = c.mut_args(|a| {
            let a = match a.get_help().map(|h| h.to_string()) {
                Some(h) => a.clone().help(spcdeck_i18n::tr_owned(&h)),
                None => a,
            };
            match a.get_long_help().map(|h| h.to_string()) {
                Some(h) => a.clone().long_help(spcdeck_i18n::tr_owned(&h)),
                None => a,
            }
        });
        let names: Vec<String> = c.get_subcommands().map(|s| s.get_name().to_string()).collect();
        for n in names {
            c = c.mut_subcommand(n, translate);
        }
        c
    }
    translate(Cli::command())
}

fn main() {
    spcdeck_i18n::setup(&spcdeck_engine::config::Config::load().language);
    let cli = Cli::from_arg_matches(&localized_command().get_matches()).unwrap_or_else(|e| e.exit());
    let result = match cli.command {
        None => tui::run(cli.files, !cli.no_audio),
        Some(Command::Tui { files, no_audio }) => tui::run(files, !no_audio),
        Some(Command::Play { file, sound }) => cli::play(&file, &sound),
        Some(Command::Render { files, output, rate, stems, sound }) => cli::render(&files, output.as_deref(), rate, stems, &sound),
        Some(Command::Export { file, output, midi, it, samples, loops, transpose, musicxml, pdf }) => {
            cli::export(&file, output.as_deref(), midi, it, samples, loops, transpose, (musicxml, pdf))
        }
        Some(Command::Daw { file, output, rate, bits, loops }) => cli::daw(&file, output.as_deref(), rate, bits == "24", loops),
        Some(Command::Info { file, notes }) => cli::info(&file, notes),
        Some(Command::Debug { file, breakpoint, dsp_cheat, port, trace, seconds }) => {
            cli::debug(&file, breakpoint, &dsp_cheat, &port, trace, seconds)
        }
        Some(Command::Demo { output }) => cli::demo(&output),
        Some(Command::Edit { action }) => cli::edit(action),
        Some(Command::Tags { file, output, title, game, artist, dumper, comment, date, seconds, fade, detect_loop }) => {
            cli::tags(&file, output.as_deref(), cli::TagChanges { title, game, artist, dumper, comment, date, seconds, fade, detect_loop })
        }
    };
    if let Err(e) = result {
        eprintln!("spcdeck: {e}");
        std::process::exit(1);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn help_texts(c: &clap::Command, out: &mut Vec<String>) {
        out.extend(c.get_about().map(|s| s.to_string()));
        out.extend(c.get_long_about().map(|s| s.to_string()));
        for a in c.get_arguments() {
            out.extend(a.get_help().map(|s| s.to_string()));
            out.extend(a.get_long_help().map(|s| s.to_string()));
        }
        for s in c.get_subcommands() {
            help_texts(s, out);
        }
    }

    #[test]
    fn command_help_is_translated() {
        let mut texts = Vec::new();
        help_texts(&Cli::command(), &mut texts);
        let catalog = spcdeck_i18n::parse_catalog(spcdeck_i18n::ENGLISH_JSON).unwrap();
        let missing: Vec<_> = texts.iter().filter(|t| !catalog.contains_key(t.as_str())).collect();
        if !missing.is_empty() {
            if let Ok(path) = std::env::var("SPCDECK_MISSING_HELP") {
                std::fs::write(path, missing.iter().map(|t| format!("{t:?}\n")).collect::<String>()).unwrap();
            }
            panic!("{} help texts without English translation: {missing:#?}", missing.len());
        }
    }
}
