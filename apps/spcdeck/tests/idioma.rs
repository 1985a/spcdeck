//! The language is chosen per run: SPCDECK_LANG=en gives the English help.

use std::process::Command;

fn help(lang: &str) -> String {
    let out = Command::new(env!("CARGO_BIN_EXE_spcdeck"))
        .args(["daw", "--help"])
        .env("SPCDECK_LANG", lang)
        .env("XDG_CONFIG_HOME", std::env::temp_dir().join("spcdeck-test-sin-config"))
        .output()
        .expect("spcdeck");
    String::from_utf8_lossy(&out.stdout).into_owned()
}

#[test]
fn help_in_both_languages() {
    let es = help("es");
    let en = help("en");
    assert!(es.contains("Paquete para DAW"), "{es}");
    assert!(en.contains("DAW package: dry tracks per channel"), "{en}");
    assert!(en.contains("Sample rate of the WAVs"), "{en}");
}

#[test]
fn render_errors_in_english() {
    let out = Command::new(env!("CARGO_BIN_EXE_spcdeck"))
        .args(["render", "--infinite", "nada.spc"])
        .env("SPCDECK_LANG", "en")
        .output()
        .expect("spcdeck");
    let err = String::from_utf8_lossy(&out.stderr);
    assert!(err.contains("makes no sense when recording") || err.contains("No such file"), "{err}");
}
