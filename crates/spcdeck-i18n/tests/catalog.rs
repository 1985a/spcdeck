//! Every text the code marks for translation (`tr`, `tk`, `trf!`) is in the
//! English catalogue, with the same values to fill in.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

fn sources(dir: &Path, out: &mut Vec<PathBuf>) {
    for entry in std::fs::read_dir(dir).unwrap().flatten() {
        let p = entry.path();
        let name = p.file_name().unwrap().to_string_lossy().into_owned();
        if p.is_dir() {
            if name != "target" && name != "spcdeck-i18n" {
                sources(&p, out);
            }
        } else if name.ends_with(".rs") {
            out.push(p);
        }
    }
}

/// Decodes the Rust string literal starting at `s[0]` (`"` or `r#"`);
/// returns the text and the length of the literal.
fn literal(s: &str) -> Option<(String, usize)> {
    if let Some(rest) = s.strip_prefix('r') {
        let hashes = rest.chars().take_while(|&c| c == '#').count();
        let body = rest[hashes..].strip_prefix('"')?;
        let end = body.find(&format!("\"{}", "#".repeat(hashes)))?;
        return Some((body[..end].to_string(), 1 + hashes + 1 + end + 1 + hashes));
    }
    let body = s.strip_prefix('"')?;
    let mut out = String::new();
    let mut chars = body.char_indices();
    while let Some((i, c)) = chars.next() {
        match c {
            '"' => return Some((out, i + 2)),
            '\\' => match chars.next()?.1 {
                'n' => out.push('\n'),
                't' => out.push('\t'),
                'r' => out.push('\r'),
                '0' => out.push('\0'),
                '\\' => out.push('\\'),
                '"' => out.push('"'),
                '\'' => out.push('\''),
                'u' => {
                    let mut hex = String::new();
                    for (_, h) in chars.by_ref() {
                        if h == '}' {
                            break;
                        }
                        if h != '{' {
                            hex.push(h);
                        }
                    }
                    out.push(char::from_u32(u32::from_str_radix(&hex, 16).ok()?)?);
                }
                '\n' => {
                    let rest = &body[i..];
                    let skip = rest[2..].len() - rest[2..].trim_start().len();
                    for _ in 0..skip {
                        chars.next();
                    }
                }
                _ => return None,
            },
            c => out.push(c),
        }
    }
    None
}

fn marked_texts() -> BTreeSet<String> {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let mut files = Vec::new();
    sources(&root.join("apps"), &mut files);
    sources(&root.join("crates"), &mut files);
    let mut keys = BTreeSet::new();
    for f in files {
        let src = std::fs::read_to_string(&f).unwrap();
        for call in ["tr(", "tk(", "trf!("] {
            for (i, _) in src.match_indices(call) {
                if src[..i].chars().next_back().is_some_and(|c| c.is_alphanumeric() || c == '_') {
                    continue;
                }
                let rest = src[i + call.len()..].trim_start();
                if let Some((text, _)) = literal(rest) {
                    keys.insert(text);
                }
            }
        }
    }
    keys
}

fn placeholders(s: &str) -> (BTreeSet<String>, usize) {
    let mut named = BTreeSet::new();
    let mut unnamed = 0;
    let s = s.replace("{{", "").replace("}}", "");
    let mut rest = s.as_str();
    while let Some(i) = rest.find('{') {
        let Some(end) = rest[i..].find('}') else { break };
        let name = &rest[i + 1..i + end];
        if name.is_empty() {
            unnamed += 1;
        } else if name.chars().all(|c| c.is_alphanumeric() || c == '_') {
            named.insert(name.to_string());
        }
        rest = &rest[i + end + 1..];
    }
    (named, unnamed)
}

#[test]
fn every_marked_text_is_translated() {
    let catalog = spcdeck_i18n::parse_catalog(spcdeck_i18n::ENGLISH_JSON).unwrap();
    let keys = marked_texts();
    assert!(keys.len() > 500, "only {} texts found: is the scanner broken?", keys.len());
    let missing: Vec<_> = keys.iter().filter(|k| !catalog.contains_key(k.as_str())).collect();
    assert!(missing.is_empty(), "{} texts without English translation:\n{missing:#?}", missing.len());
}

#[test]
fn translations_keep_the_values() {
    let catalog = spcdeck_i18n::parse_catalog(spcdeck_i18n::ENGLISH_JSON).unwrap();
    let wrong: Vec<_> = catalog.iter().filter(|(k, v)| placeholders(k) != placeholders(v)).collect();
    assert!(wrong.is_empty(), "translations with other values to fill in:\n{wrong:#?}");
}

#[test]
fn switching_language_changes_the_text_at_once() {
    use spcdeck_i18n::{set_language, tr, trf, Language};
    set_language(Language::English);
    assert_eq!(tr("Cancelar"), "Cancel");
    assert_eq!(trf!("Canal {}", 3), "Channel 3");
    assert_eq!(tr("texto que no está en el catálogo"), "texto que no está en el catálogo");
    set_language(Language::Spanish);
    assert_eq!(tr("Cancelar"), "Cancelar");
    assert_eq!(trf!("Canal {}", 3), "Canal 3");
}
