//! Standard MIDI files (types 0 and 1, PPQN). Tempo events are merged before
//! allocating monophonic voices. The target SPC supplies the instruments.
use spcdeck_i18n::tr;
use crate::{notes::midi_to_hz, Analysis, NoteEvent};
use std::collections::BTreeMap;

struct Reader<'a>(&'a [u8]);
type Res<T> = Result<T, String>;
impl<'a> Reader<'a> {
    fn take(&mut self, n: usize) -> Res<&'a [u8]> {
        let (a, b) = self.0.split_at_checked(n).ok_or(tr("MIDI truncado"))?;
        self.0 = b;
        Ok(a)
    }
    fn byte(&mut self) -> Res<u8> {
        Ok(self.take(1)?[0])
    }
    fn vlq(&mut self) -> Res<u64> {
        let mut n = 0;
        for _ in 0..4 {
            let b = self.byte()?;
            n = n * 128 + (b & 127) as u64;
            if b < 128 {
                return Ok(n);
            }
        }
        Err(tr("Duración MIDI no válida").into())
    }
    fn chunk(&mut self, id: &[u8]) -> Res<Reader<'a>> {
        if self.take(4)? != id {
            return Err(tr("Se esperaba una cabecera MIDI estándar").into());
        }
        let len = u32::from_be_bytes(self.take(4)?.try_into().unwrap());
        Ok(Reader(self.take(len as usize)?))
    }
}

/// An instrument is an attack captured from the bank. DSP noise may use the
/// same SRCN as a pitched sample, so the two are kept separate.
#[derive(Clone, Debug)]
pub struct Instrument {
    pub attack: NoteEvent,
    pub percussion: bool,
    pub label: String,
    voices: u8,
}

pub fn instruments(bank: &Analysis) -> Vec<Instrument> {
    let mut seen = BTreeMap::new();
    for n in bank.notes.iter().filter(|n| n.keyed) {
        let entry = seen.entry((n.srcn, n.noise)).or_insert_with(|| {
            let name =
                if n.noise { tr("Ruido").to_string() } else { bank.instrument_of(n.srcn).map(|g| g.short_label()).unwrap_or_else(|| tr("Muestra").into()) };
            Instrument { attack: n.clone(), percussion: bank.is_percussive(n), label: format!("{:02X} · {name}", n.srcn), voices: 0 }
        });
        entry.voices |= 1 << n.voice;
    }
    seen.into_values().collect()
}

/// Unlike clamping, rejecting an impossible pitch lets the user choose a
/// different sample or octave before changing the arrangement.
pub fn pitch_for_hz(hz: f64, base: f64) -> Option<u16> {
    let p = (4096. * hz / base).round();
    (1.0..=16383.).contains(&p).then_some(p as u16)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Route {
    /// Zero based. Percussion on channel 10 has one row per drum key.
    pub channel: u8,
    pub drum: Option<u8>,
    pub count: usize,
    pub instrument: Option<usize>,
    pub first_voice: u8,
    pub fixed: bool,
    pub priority: bool,
    pub enabled: bool,
    pub octave: i8,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Reason {
    Disabled,
    Missing,
    Pitch,
    Full,
    Busy,
}

#[derive(Debug)]
pub struct Omission {
    pub start: u64,
    pub channel: u8,
    pub key: u8,
    pub reason: Reason,
}

#[derive(Debug)]
pub struct Import {
    pub notes: Vec<NoteEvent>,
    pub bpm: f64,
    pub skipped: usize,
    pub omissions: Vec<Omission>,
    pub accepted: Vec<usize>,
}

#[derive(Debug)]
struct Strike {
    start: u64,
    end: u64,
    route: usize,
    key: u8,
    velocity: u8,
}

#[derive(Debug)]
pub struct Plan {
    pub bpm: f64,
    pub closed: usize,
    pub routes: Vec<Route>,
    pub instruments: Vec<Instrument>,
    strikes: Vec<Strike>,
}

#[derive(Clone, Copy)]
enum Event {
    Tempo(u32),
    Key(u8, u8, u8),
    End,
}

fn events(data: &[u8]) -> Res<(u16, Vec<(u64, u16, Event)>)> {
    let mut file = Reader(data);
    let mut header = file.chunk(b"MThd")?;
    let mut word = || header.take(2).map(|b| u16::from_be_bytes([b[0], b[1]]));
    let (format, tracks, ppq) = (word()?, word()?, word()?);
    if format > 1 || ppq == 0 || ppq >= 32768 || !(1..=512).contains(&tracks) || (format == 0 && tracks != 1) {
        return Err(tr("Se admiten MIDI 0 y 1 con división PPQN y entre 1 y 512 pistas").into());
    }
    let mut events = Vec::new();
    let mut total = 0;
    for track in 0..tracks {
        let mut r = file.chunk(b"MTrk")?;
        let (mut tick, mut status) = (0u64, 0u8);
        loop {
            total += 1;
            if total > 500_000 {
                return Err(tr("Demasiados eventos MIDI").into());
            }
            tick += r.vlq()?;
            let first = *r.0.first().ok_or(tr("Evento incompleto"))?;
            if first >= 128 {
                status = r.byte()?;
            }
            match status {
                0xff => {
                    let kind = r.byte()?;
                    let size = r.vlq()?;
                    let d = r.take(size as usize)?;
                    if kind == 0x2f {
                        if !d.is_empty() {
                            return Err(tr("Fin de pista MIDI no válido").into());
                        }
                        events.push((tick, track, Event::End));
                        break;
                    }
                    if kind == 0x51 {
                        let [a, b, c] = *d else {
                            return Err(tr("Tempo MIDI incompleto").into());
                        };
                        let us = u32::from_be_bytes([0, a, b, c]);
                        if us == 0 {
                            return Err(tr("Tempo MIDI no válido").into());
                        }
                        events.push((tick, track, Event::Tempo(us)));
                    }
                    status = 0;
                }
                0xf0 | 0xf7 => {
                    let n = r.vlq()?;
                    r.take(n as usize)?;
                    status = 0;
                }
                0xc0..=0xdf => {
                    if r.byte()? > 127 {
                        return Err(tr("Valor MIDI fuera de rango").into());
                    }
                }
                0x80..=0xef => {
                    let key = r.byte()?;
                    let vel = r.byte()?;
                    if key > 127 || vel > 127 {
                        return Err(tr("Valor MIDI fuera de rango").into());
                    }
                    if status < 0xa0 {
                        events.push((tick, track, Event::Key(status & 15, key, if status < 0x90 { 0 } else { vel })));
                    }
                }
                _ => return Err(tr("Evento MIDI no admitido").into()),
            }
        }
    }
    events.sort_by_key(|e| e.0);
    Ok((ppq, events))
}

/// Convert ticks just once. Each tempo applies to subsequent intervals on all
/// tracks. A missing note-off ends at its own track's end, not the longest one.
pub fn plan(data: &[u8], bank: &Analysis) -> Res<Plan> {
    let (ppq, events) = events(data)?;
    let mut active = BTreeMap::new();
    let mut pending = Vec::new();
    let mut closed = 0;
    let (mut prev, mut pos, mut tempo, mut initial) = (0u64, 0f64, 500_000, 120.);
    for (tick, track, e) in events {
        pos += (tick - prev) as f64 * tempo as f64 * 0.032 / ppq as f64;
        if pos > 32000. * 7200. {
            return Err(tr("La duración excede dos horas").into());
        }
        let now = pos.round() as u64;
        prev = tick;
        match e {
            Event::Tempo(us) => {
                tempo = us;
                if tick == 0 {
                    initial = 60_000_000. / us as f64;
                }
            }
            Event::Key(ch, k, v) => {
                if let Some((start, vel)) = active.remove(&(track, ch, k)) {
                    pending.push((start, now.max(start + 128), ch, k, vel));
                    closed += usize::from(v != 0);
                }
                if v != 0 {
                    active.insert((track, ch, k), (now, v));
                }
            }
            Event::End => {
                while let Some((&id, &(start, vel))) = active.range((track, 0, 0)..=(track, 15, 127)).next() {
                    pending.push((start, if now > start { now.max(start + 128) } else { start + 4000 }, id.1, id.2, vel));
                    active.remove(&id);
                    closed += 1;
                }
            }
        }
    }
    if pending.is_empty() {
        return Err(tr("El MIDI no contiene notas").into());
    }
    let instruments = instruments(bank);
    let mut counts = BTreeMap::new();
    let row = |ch, key| (ch, (ch == 9).then_some(key));
    for &(_, _, ch, key, _) in &pending {
        *counts.entry(row(ch, key)).or_insert(0usize) += 1;
    }
    let mut routes = Vec::new();
    let mut lookup = BTreeMap::new();
    for ((channel, drum), count) in counts {
        let first_voice = channel % 8;
        let instrument = instruments
            .iter()
            .enumerate()
            .filter(|(_, t)| t.percussion == drum.is_some())
            .min_by_key(|(_, t)| {
                let matches_key =
                    drum.is_some_and(|key| bank.instrument_of(t.attack.srcn).is_some_and(|g| g.kind.is_drum() && g.kind.gm_drum_key() == key));
                (!matches_key, t.voices & (1 << first_voice) == 0)
            })
            .map(|(i, _)| i);
        lookup.insert((channel, drum), routes.len());
        routes.push(Route { channel, drum, count, instrument, first_voice, fixed: false, priority: false, enabled: true, octave: 0 });
    }
    pending.sort_by_key(|n| n.0);
    let strikes =
        pending.into_iter().map(|(start, end, ch, key, velocity)| Strike { start, end, route: lookup[&row(ch, key)], key, velocity }).collect();
    Ok(Plan { bpm: initial.clamp(25., 360.), closed, routes, instruments, strikes })
}

impl Plan {
    /// Recalculate only when a routing control changes. Never interrupt a
    /// sustained voice. Priority breaks ties at the same start time.
    pub fn preview(&self, bank: &Analysis) -> Import {
        let mut out = Import { notes: Vec::new(), bpm: self.bpm, skipped: 0, omissions: Vec::new(), accepted: vec![0; self.routes.len()] };
        let mut free = [0; 8];
        let mut ordered: Vec<_> = self.strikes.iter().collect();
        ordered.sort_by_key(|s| {
            let r = &self.routes[s.route];
            (s.start, !r.priority, !r.fixed, std::cmp::Reverse(s.velocity))
        });
        for s in ordered {
            let r = &self.routes[s.route];
            let mut omit = |reason| out.omissions.push(Omission { start: s.start, channel: r.channel, key: s.key, reason });
            if !r.enabled {
                omit(Reason::Disabled);
                continue;
            }
            let Some(inst) = r.instrument.and_then(|i| self.instruments.get(i)) else {
                omit(Reason::Missing);
                continue;
            };
            let t = &inst.attack;
            let pitch = if inst.percussion || r.drum.is_some() {
                t.pitch
            } else {
                let hz = midi_to_hz(s.key as f64 + 12. * r.octave as f64);
                let Some(p) = pitch_for_hz(hz, bank.base_hz(t.srcn)) else {
                    omit(Reason::Pitch);
                    continue;
                };
                p
            };
            let voices = if r.fixed { 1 } else { 8 };
            let Some(v) = (0..voices).map(|i| (r.first_voice as usize + i) % 8).find(|&i| free[i] <= s.start) else {
                omit(if r.fixed { Reason::Busy } else { Reason::Full });
                continue;
            };
            free[v] = s.end;
            out.notes.push(NoteEvent {
                start: s.start,
                end: s.end,
                voice: v as u8,
                volume: s.velocity,
                vol_l: s.velocity as i8,
                vol_r: s.velocity as i8,
                pitch,
                keyed: true,
                drum_key: r.drum,
                ..t.clone()
            });
            out.accepted[s.route] += 1;
        }
        out.skipped = out.omissions.len();
        out.notes.sort_by_key(|n| (n.start, n.voice));
        out
    }
}

pub fn midi(data: &[u8], bank: &Analysis) -> Res<Import> {
    let out = plan(data, bank)?.preview(bank);
    if out.notes.is_empty() {
        return Err(tr("Sin notas compatibles con este banco SPC").into());
    }
    Ok(out)
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn demo_midi_roundtrip() {
        let s = spc_core::demo::demo_spc();
        let a = crate::analyze(&s, &Default::default());
        let bytes = crate::midi::export_midi(&a, &s.tags, &Default::default());
        let i = midi(&bytes, &a).unwrap();
        assert_eq!(i.notes.len(), 90);
        assert_eq!(i.skipped, 0);
        assert_eq!(i.bpm, 120.);
        assert!(midi(&bytes[..30], &a).is_err());
        let mut arr = crate::arrange::Arrangement::from_analysis(&s, &a);
        arr.notes = i.notes;
        assert!(crate::arrange::build_spc(&s, &arr).is_ok());
    }
}

#[cfg(test)]
mod mapping_tests {
    use super::*;

    fn smf(format: u16, tracks: &[&[u8]]) -> Vec<u8> {
        let mut out = b"MThd\0\0\0\x06".to_vec();
        for word in [format, tracks.len() as u16, 96] {
            out.extend(word.to_be_bytes());
        }
        for body in tracks {
            out.extend(b"MTrk");
            out.extend((body.len() as u32).to_be_bytes());
            out.extend(*body);
        }
        out
    }

    fn bank() -> Analysis {
        let note = NoteEvent { keyed: true, pitch: 4096, end: 8000, ..Default::default() };
        Analysis::from_notes(vec![note.clone(), NoteEvent { voice: 2, noise: true, ..note }], Default::default(), Default::default())
    }

    #[test]
    fn tempo_map_across_tracks_running_status_and_missing_note_off() {
        let tempo = [0, 0xff, 0x51, 3, 7, 0xa1, 0x20, 96, 0xff, 0x51, 3, 15, 0x42, 0x40, 96, 0xff, 0x2f, 0];
        let lead = [0, 0x90, 60, 99, 96, 62, 100, 96, 60, 0, 0, 62, 0, 0, 0xff, 0x2f, 0];
        let second = [0, 0x90, 60, 90, 48, 0xff, 0x2f, 0];
        let a = bank();
        let p = plan(&smf(1, &[&tempo, &lead, &second]), &a).unwrap();
        assert_eq!(p.closed, 1);
        let x = p.preview(&a);
        assert_eq!(x.bpm, 120.);
        assert_eq!(x.notes.iter().map(|n| (n.start, n.end)).collect::<Vec<_>>(), [(0, 48000), (0, 8000), (16000, 48000)]);
        assert_eq!(x.skipped, 0);
    }

    #[test]
    fn format_zero_drums_pitch_and_omission_reasons() {
        let b = smf(0, &[&[0, 0x99, 36, 70, 0, 38, 80, 0, 0x90, 127, 80, 96, 0xff, 0x2f, 0]]);
        let a = bank();
        let mut p = plan(&b, &a).unwrap();
        assert_eq!(p.closed, 3);
        assert_eq!(p.routes.iter().map(|r| r.drum).collect::<Vec<_>>(), [None, Some(36), Some(38)]);
        let x = p.preview(&a);
        assert_eq!(x.notes.len(), 2);
        assert!(x.notes.iter().all(|n| n.noise));
        let drums = Analysis::from_notes(x.notes.clone(), Default::default(), Default::default());
        let bytes = crate::midi::export_midi(&drums, &Default::default(), &Default::default());
        let mut keys = midi(&bytes, &a).unwrap().notes.iter().map(|n| n.drum_key.unwrap()).collect::<Vec<_>>();
        keys.sort();
        assert_eq!(keys, [36, 38]);
        assert_eq!(x.omissions[0].reason, Reason::Pitch);
        p.routes[0].octave = -3;
        p.routes[1].instrument = p.routes[0].instrument;
        p.routes[2].enabled = false;
        let x = p.preview(&a);
        assert_eq!(x.accepted, [1, 1, 0]);
        assert!(x.notes.iter().all(|n| !n.noise));
        assert_eq!(x.omissions[0].reason, Reason::Disabled);
        p.routes[1].instrument = None;
        let out = p.preview(&a);
        assert!(out.omissions.iter().any(|n| n.key == 36 && n.reason == Reason::Missing));
        assert_eq!(out.skipped, 2);
    }

    #[test]
    fn polyphony_priority_and_fixed_voices_do_not_steal_sustains() {
        let mut track = Vec::new();
        for channel in 0..9 {
            track.extend([0, 0x90 + channel, 60 + channel, 100 - channel]);
        }
        track.extend([96, 0xff, 0x2f, 0]);
        let a = bank();
        let mut p = plan(&smf(0, &[&track]), &a).unwrap();
        let x = p.preview(&a);
        assert_eq!(x.notes.len(), 8);
        assert_eq!(x.omissions[0].channel, 8);
        assert_eq!(x.omissions[0].reason, Reason::Full);
        p.routes[8].priority = true;
        p.routes[8].first_voice = 3;
        let x = p.preview(&a);
        assert_eq!(x.omissions[0].channel, 7);
        assert_eq!(x.notes[3].volume, 92);
        p.routes[3].fixed = true;
        let x = p.preview(&a);
        assert_eq!(x.omissions[0].reason, Reason::Busy);
        let mut p = plan(&smf(0, &[&[0, 0x90, 60, 90, 48, 0x91, 62, 100, 48, 0xff, 0x2f, 0]]), &a).unwrap();
        p.routes[1].fixed = true;
        p.routes[1].priority = true;
        p.routes[1].first_voice = 0;
        let x = p.preview(&a);
        assert_eq!(x.omissions[0].start, 8000);
        assert_eq!(x.notes[0].end, 16000);
    }

    #[test]
    fn malformed_or_unsupported_midi_fails_before_import() {
        let a = bank();
        for bad in [
            &[0, 0x90, 60][..],
            &[0, 0xc1, 0x80],
            &[0, 0x90, 60, 90],
            &[0, 0xff, 0x51, 2, 0, 0],
            &[0, 0xff, 0x51, 3, 0, 0, 0],
            &[0x80, 0x80, 0x80, 0x80],
        ] {
            assert!(plan(&smf(0, &[bad]), &a).is_err());
        }
        let ok = [0, 0x90, 65, 89, 1, 0xff, 0x2f, 0];
        for mut bytes in [smf(0, &[&ok, &ok]), smf(2, &[&ok]), smf(0, &[])] {
            assert!(plan(&bytes, &a).is_err());
            bytes[12] = 0x80;
            assert!(plan(&bytes, &a).is_err());
        }
        let mut valid = smf(0, &[&ok]);
        assert_eq!(midi(&valid, &a).unwrap().notes.len(), 1);
        valid[12] = 0x80;
        assert!(plan(&valid, &a).is_err());
    }
}
