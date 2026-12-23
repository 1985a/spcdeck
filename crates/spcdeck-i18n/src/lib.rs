//! Translations of the interface.
//!
//! The text in the code is Spanish, the language SPC Deck is written in.
//! `tr("Abrir")` returns it in the language in use, and `trf!` does the same
//! for text with values (`trf!("{n} canciones", n)`). Anything without a
//! translation stays in Spanish, so a missing entry never breaks a window.
//!
//! The English catalogue is `en.json`, built into the program:
//! `{"texto en español": "translated text"}`. Placeholders are `{name}` or
//! `{}` (in order); a translation may reorder named ones.
//!
//! The language can change while the program runs: the graphical interface
//! asks for every label on each frame, so switching takes effect at once.

use std::collections::HashMap;
use std::fmt::{Display, Write};
use std::sync::atomic::{AtomicU8, Ordering};
use std::sync::OnceLock;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Language {
    Spanish,
    English,
}

impl Language {
    pub const ALL: [Language; 2] = [Language::Spanish, Language::English];

    /// Key stored in the configuration.
    pub fn code(self) -> &'static str {
        match self {
            Language::Spanish => "es",
            Language::English => "en",
        }
    }

    /// The language's own name, the same in every language.
    pub fn name(self) -> &'static str {
        match self {
            Language::Spanish => "Español",
            Language::English => "English",
        }
    }

    pub fn from_code(code: &str) -> Option<Language> {
        match code.get(..2).map(|c| c.to_ascii_lowercase()).as_deref() {
            Some("es") => Some(Language::Spanish),
            Some("en") => Some(Language::English),
            _ => None,
        }
    }
}

static CURRENT: AtomicU8 = AtomicU8::new(0);
static ENGLISH: OnceLock<HashMap<&'static str, &'static str>> = OnceLock::new();

/// The English catalogue as shipped.
pub const ENGLISH_JSON: &str = include_str!("../en.json");

pub fn set_language(language: Language) {
    CURRENT.store(language as u8, Ordering::Relaxed);
}

pub fn language() -> Language {
    if CURRENT.load(Ordering::Relaxed) == Language::English as u8 {
        Language::English
    } else {
        Language::Spanish
    }
}

/// The language for a configured value: "es", "en", or "auto" for the
/// system's (LC_ALL, LC_MESSAGES, LANG), English when it is another one.
pub fn pick(configured: &str, env: impl Fn(&str) -> Option<String>) -> Language {
    if let Some(l) = Language::from_code(configured) {
        return l;
    }
    if configured != "auto" {
        return Language::Spanish;
    }
    for name in ["LC_ALL", "LC_MESSAGES", "LANG"] {
        let value = env(name).unwrap_or_default();
        if value.is_empty() {
            continue;
        }
        return Language::from_code(&value).unwrap_or(Language::English);
    }
    Language::English
}

/// Choose the language from a configured value and the environment;
/// `SPCDECK_LANG` (es, en or auto) wins over the configuration.
pub fn setup(configured: &str) -> Language {
    let wanted = std::env::var("SPCDECK_LANG").unwrap_or_else(|_| configured.to_string());
    let l = pick(&wanted, |n| std::env::var(n).ok());
    set_language(l);
    l
}

fn english() -> &'static HashMap<&'static str, &'static str> {
    ENGLISH.get_or_init(|| parse_catalog(ENGLISH_JSON).unwrap_or_default())
}

/// `text` (Spanish) in the language in use.
pub fn tr(text: &'static str) -> &'static str {
    match language() {
        Language::Spanish => text,
        Language::English => english().get(text).copied().unwrap_or(text),
    }
}

/// Marks text to translate where it is shown, not here (constants, values
/// stored in files). Returns it untouched; it is there for the catalogue.
pub const fn tk(text: &'static str) -> &'static str {
    text
}

/// Like `tr` for text that is not `'static` (labels read from tables).
pub fn tr_owned(text: &str) -> String {
    match language() {
        Language::Spanish => text.to_string(),
        Language::English => english().get(text).copied().unwrap_or(text).to_string(),
    }
}

/// Puts `args` into `template`: `{name}` takes the argument of that name,
/// `{}` the next unnamed one; `{{` and `}}` are literal braces.
pub fn fill(template: &str, args: &[(&str, &dyn Display)]) -> String {
    let mut out = String::with_capacity(template.len() + 16);
    let mut next = 0;
    let mut rest = template;
    while let Some(i) = rest.find(['{', '}']) {
        out.push_str(&rest[..i]);
        let tail = &rest[i..];
        if tail.starts_with("{{") || tail.starts_with("}}") {
            out.push(tail.as_bytes()[0] as char);
            rest = &tail[2..];
            continue;
        }
        if tail.starts_with('}') {
            out.push('}');
            rest = &tail[1..];
            continue;
        }
        let Some(end) = tail.find('}') else {
            out.push_str(tail);
            return out;
        };
        let name = &tail[1..end];
        let value = if name.is_empty() {
            // `{}` takes the next value not called for by name, so that
            // `trf!("Canal {}", n)` works although `n` arrives named.
            let v = args.iter().filter(|(n, _)| n.is_empty() || !names_in(template, n)).nth(next);
            next += 1;
            v
        } else {
            args.iter().find(|(n, _)| *n == name)
        };
        match value {
            Some((_, v)) => {
                let _ = write!(out, "{v}");
            }
            None => out.push_str(&tail[..=end]),
        }
        rest = &tail[end + 1..];
    }
    out.push_str(rest);
    out
}

fn names_in(template: &str, name: &str) -> bool {
    template.match_indices('{').any(|(i, _)| template[i + 1..].strip_prefix(name).is_some_and(|r| r.starts_with('}')))
}

/// Translate a template and fill it: `trf!("{n} notas", n)`,
/// `trf!("{total} · {x}", total = a, x = format!("{b:.1}"))`, or with
/// unnamed values `trf!("Canal {}", ch + 1)`.
#[macro_export]
macro_rules! trf {
    ($s:literal $(, $($arg:tt)+)?) => {
        $crate::fill($crate::tr($s), &$crate::__trf_args!([] $($($arg)+)?))
    };
}

#[doc(hidden)]
#[macro_export]
macro_rules! __trf_args {
    ([$($done:tt)*]) => { [$($done)*] };
    ([$($done:tt)*] $name:ident = $v:expr $(, $($rest:tt)*)?) => {
        $crate::__trf_args!([$($done)* (stringify!($name), &$v as &dyn ::std::fmt::Display),] $($($rest)*)?)
    };
    ([$($done:tt)*] $name:ident $(, $($rest:tt)*)?) => {
        $crate::__trf_args!([$($done)* (stringify!($name), &$name as &dyn ::std::fmt::Display),] $($($rest)*)?)
    };
    ([$($done:tt)*] $v:expr $(, $($rest:tt)*)?) => {
        $crate::__trf_args!([$($done)* ("", &$v as &dyn ::std::fmt::Display),] $($($rest)*)?)
    };
}

/// Reads a flat JSON object of strings. Keys and values are leaked: the
/// catalogue lives for the whole run.
pub fn parse_catalog(text: &str) -> Result<HashMap<&'static str, &'static str>, String> {
    let mut p = Parser { s: text.as_bytes(), i: 0 };
    let mut map = HashMap::new();
    p.ws();
    p.expect(b'{')?;
    p.ws();
    if p.peek() == Some(b'}') {
        return Ok(map);
    }
    loop {
        p.ws();
        let k = p.string()?;
        p.ws();
        p.expect(b':')?;
        p.ws();
        let v = p.string()?;
        if !v.is_empty() {
            map.insert(&*Box::leak(k.into_boxed_str()), &*Box::leak(v.into_boxed_str()));
        }
        p.ws();
        match p.next() {
            Some(b',') => continue,
            Some(b'}') => return Ok(map),
            _ => return Err(format!("se esperaba «,» o «}}» en el byte {}", p.i)),
        }
    }
}

struct Parser<'a> {
    s: &'a [u8],
    i: usize,
}

impl Parser<'_> {
    fn peek(&self) -> Option<u8> {
        self.s.get(self.i).copied()
    }
    fn next(&mut self) -> Option<u8> {
        let c = self.peek();
        self.i += 1;
        c
    }
    fn ws(&mut self) {
        while matches!(self.peek(), Some(b' ' | b'\n' | b'\r' | b'\t')) {
            self.i += 1;
        }
    }
    fn expect(&mut self, c: u8) -> Result<(), String> {
        if self.next() == Some(c) {
            Ok(())
        } else {
            Err(format!("se esperaba «{}» en el byte {}", c as char, self.i - 1))
        }
    }
    fn hex4(&mut self) -> Result<u32, String> {
        let h = self.s.get(self.i..self.i + 4).ok_or("escape \\u incompleto")?;
        self.i += 4;
        u32::from_str_radix(std::str::from_utf8(h).map_err(|e| e.to_string())?, 16).map_err(|e| e.to_string())
    }
    fn string(&mut self) -> Result<String, String> {
        self.expect(b'"')?;
        let mut out = Vec::new();
        loop {
            match self.next().ok_or("cadena sin cerrar")? {
                b'"' => return String::from_utf8(out).map_err(|e| e.to_string()),
                b'\\' => {
                    let c = self.next().ok_or("escape incompleto")?;
                    let ch = match c {
                        b'n' => '\n',
                        b't' => '\t',
                        b'r' => '\r',
                        b'b' => '\u{8}',
                        b'f' => '\u{c}',
                        b'/' => '/',
                        b'\\' => '\\',
                        b'"' => '"',
                        b'u' => {
                            let mut code = self.hex4()?;
                            if (0xD800..0xDC00).contains(&code) && self.s.get(self.i..self.i + 2) == Some(b"\\u") {
                                self.i += 2;
                                let low = self.hex4()?;
                                code = 0x10000 + ((code - 0xD800) << 10) + (low.wrapping_sub(0xDC00) & 0x3FF);
                            }
                            char::from_u32(code).ok_or("carácter no válido")?
                        }
                        _ => return Err(format!("escape desconocido en el byte {}", self.i)),
                    };
                    let mut buf = [0; 4];
                    out.extend_from_slice(ch.encode_utf8(&mut buf).as_bytes());
                }
                c => out.push(c),
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fills_named_and_unnamed() {
        assert_eq!(fill("{a} y {} de {b}, {}", &[("a", &1), ("", &"x"), ("b", &2.5), ("", &'z')]), "1 y x de 2.5, z");
        assert_eq!(fill("{{literal}} {falta}", &[]), "{literal} {falta}");
    }

    #[test]
    fn macro_forms() {
        let n = 3;
        set_language(Language::Spanish);
        assert_eq!(trf!("{n} notas", n), "3 notas");
        assert_eq!(trf!("Canal {}", n + 1), "Canal 4");
        assert_eq!(trf!("{x} · {}", x = format!("{:.1}", 1.25), n), "1.2 · 3");
    }

    #[test]
    fn picks_language() {
        let env = |v: &'static str| move |n: &str| (n == "LANG").then(|| v.to_string());
        assert_eq!(pick("en", env("es_DO.UTF-8")), Language::English);
        assert_eq!(pick("auto", env("es_DO.UTF-8")), Language::Spanish);
        assert_eq!(pick("auto", env("fr_FR.UTF-8")), Language::English);
        assert_eq!(pick("", env("en_US.UTF-8")), Language::Spanish);
    }

    #[test]
    fn parses_escapes() {
        let m = parse_catalog(r#"{"a\"b": "c\\d\n", "é": "\u00e9\ud83c\udfb5", "vacío": ""}"#).unwrap();
        assert_eq!(m["a\"b"], "c\\d\n");
        assert_eq!(m["é"], "é🎵");
        assert!(!m.contains_key("vacío"));
    }

    #[test]
    fn shipped_catalog_is_valid() {
        parse_catalog(ENGLISH_JSON).expect("en.json");
    }
}
