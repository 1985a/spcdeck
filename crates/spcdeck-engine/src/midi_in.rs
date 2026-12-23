//! MIDI keyboard input (ALSA sequencer through `midir`), with hot-plug: when no
//! keyboard is connected the ports are scanned again every couple of seconds.

use spcdeck_i18n::tr;
use midir::{Ignore, MidiInput, MidiInputConnection};
use std::sync::mpsc::{channel, Receiver, Sender};
use std::time::{Duration, Instant};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct KeyEvent {
    /// MIDI note number (60 = middle C).
    pub key: i32,
    pub down: bool,
    pub velocity: u8,
}

pub struct MidiKeyboard {
    conn: Option<(MidiInputConnection<()>, String)>,
    tx: Sender<KeyEvent>,
    rx: Receiver<KeyEvent>,
    held: std::collections::BTreeSet<i32>,
    releases: Vec<KeyEvent>,
    /// Port chosen by the user; `None` = the first keyboard found.
    pub wanted: Option<String>,
    last_scan: Instant,
    pub error: Option<String>,
}

/// "Midi Through" and similar software ports are not keyboards.
fn is_software_port(name: &str) -> bool {
    let n = name.to_lowercase();
    n.contains("midi through") || n.contains("spc deck")
}

// ALSA can assign a new client number after unplugging the same keyboard.
fn port_identity(name: &str) -> &str {
    if let Some((prefix, addr)) = name.rsplit_once(' ') {
        if addr.split_once(':').is_some_and(|(c, p)| c.parse::<u16>().is_ok() && p.parse::<u16>().is_ok()) {
            return prefix;
        }
    }
    name
}
fn choose_port(names: &[String], wanted: Option<&str>) -> Option<usize> {
    let Some(w) = wanted else { return names.iter().position(|n| !is_software_port(n)) };
    if let Some(i) = names.iter().position(|n| n == w) {
        return Some(i);
    }
    let mut same = names.iter().enumerate().filter(|(_, n)| port_identity(n) == port_identity(w));
    let (i, _) = same.next()?;
    same.next().is_none().then_some(i)
}
fn parse(msg: &[u8]) -> Option<KeyEvent> {
    let status = *msg.first()?;
    let key = *msg.get(1)? as i32;
    let vel = *msg.get(2)?;
    if key > 127 || vel > 127 {
        return None;
    }
    match status & 0xF0 {
        0x90 if vel > 0 => Some(KeyEvent { key, down: true, velocity: vel }),
        0x90 | 0x80 => Some(KeyEvent { key, down: false, velocity: 0 }),
        _ => None,
    }
}

impl Default for MidiKeyboard {
    fn default() -> Self {
        Self::new()
    }
}

impl MidiKeyboard {
    pub fn new() -> Self {
        let (tx, rx) = channel();
        MidiKeyboard {
            conn: None,
            tx,
            rx,
            held: Default::default(),
            releases: Vec::new(),
            wanted: None,
            last_scan: Instant::now() - Duration::from_secs(10),
            error: None,
        }
    }

    /// Names of the MIDI inputs available now.
    pub fn ports() -> Result<Vec<String>, String> {
        let input = MidiInput::new(tr("SPC Deck")).map_err(|e| e.to_string())?;
        Ok(input.ports().iter().filter_map(|p| input.port_name(p).ok()).collect())
    }

    /// Name of the connected keyboard.
    pub fn connected(&self) -> Option<&str> {
        self.conn.as_ref().map(|c| c.1.as_str())
    }

    pub fn disconnect(&mut self) {
        if let Some((c, _)) = self.conn.take() {
            c.close();
        }
        self.rx.try_iter().for_each(drop);
        for key in std::mem::take(&mut self.held) {
            self.releases.push(KeyEvent { key, down: false, velocity: 0 });
        }
    }

    /// Connect to `wanted` (or the first keyboard). Returns the port name.
    pub fn connect(&mut self) -> Result<String, String> {
        self.disconnect();
        let mut input = MidiInput::new(tr("SPC Deck")).map_err(|e| e.to_string())?;
        input.ignore(Ignore::All);
        let ports = input.ports();
        let names = ports.iter().map(|p| input.port_name(p).unwrap_or_default()).collect::<Vec<_>>();
        let index = choose_port(&names, self.wanted.as_deref()).ok_or(tr("no hay ningún teclado MIDI conectado"))?;
        let port = ports[index].clone();
        let name = input.port_name(&port).unwrap_or_else(|_| "MIDI".into());
        let tx = self.tx.clone();
        let conn = input
            .connect(
                &port,
                "spcdeck-practica",
                move |_, msg, _| {
                    if matches!(msg,[s,120|123,..] if s&0xf0==0xb0) {
                        for key in 0..128 {
                            let _ = tx.send(KeyEvent { key, down: false, velocity: 0 });
                        }
                    } else if let Some(e) = parse(msg) {
                        let _ = tx.send(e);
                    }
                },
                (),
            )
            .map_err(|e| e.to_string())?;
        self.conn = Some((conn, name.clone()));
        self.error = None;
        Ok(name)
    }

    /// Key events since the last call. While nothing is connected, looks for a
    /// keyboard every 2 seconds; drops the connection when its port disappears.
    pub fn poll(&mut self) -> Vec<KeyEvent> {
        if self.last_scan.elapsed() >= Duration::from_secs(2) {
            self.last_scan = Instant::now();
            match &self.conn {
                None => {
                    if let Err(e) = self.connect() {
                        self.error = Some(e);
                    }
                }
                Some((_, name)) => {
                    let name = name.clone();
                    if !Self::ports().is_ok_and(|list| list.contains(&name)) {
                        self.disconnect();
                        self.error = Some(tr("Teclado MIDI desconectado").into());
                    }
                }
            }
        }
        let mut events = std::mem::take(&mut self.releases);
        for e in self.rx.try_iter() {
            if e.down {
                self.held.insert(e.key);
            } else {
                self.held.remove(&e.key);
            }
            events.push(e);
        }
        events
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn disconnect_releases_keys_and_reconnects_only_to_an_unambiguous_name() {
        let mut midi = MidiKeyboard::new();
        midi.last_scan = Instant::now();
        midi.tx.send(parse(&[0x90, 64, 100]).unwrap()).unwrap();
        assert!(midi.poll()[0].down);
        midi.disconnect();
        assert_eq!(midi.poll(), vec![KeyEvent { key: 64, down: false, velocity: 0 }]);
        assert!(midi.poll().is_empty());
        let ports = vec!["Midi Through 10:0".into(), "Piano 23:0".into(), "Piano 24:0".into()];
        assert_eq!(choose_port(&ports[..2], Some("Piano 22:0")), Some(1));
        assert_eq!(choose_port(&ports, Some("Piano 22:0")), None);
        assert_eq!(choose_port(&ports, Some("Piano 24:0")), Some(2));
    }
    #[test]
    fn messages() {
        assert_eq!(parse(&[0x90, 60, 100]), Some(KeyEvent { key: 60, down: true, velocity: 100 }));
        assert_eq!(parse(&[0x93, 61, 0]), Some(KeyEvent { key: 61, down: false, velocity: 0 }));
        assert_eq!(parse(&[0x80, 62, 40]), Some(KeyEvent { key: 62, down: false, velocity: 0 }));
        assert_eq!(parse(&[0xB0, 64, 127]), None);
        assert!(is_software_port("Midi Through:Midi Through Port-0 14:0"));
        assert!(!is_software_port("Arturia KeyStep 37:Arturia KeyStep 37 MIDI 1 20:0"));
    }
}
