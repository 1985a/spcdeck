//! Editable arrangements and building a new SPC from them.
//!
//! Notes inside an SPC are stored in each game's own sequence format, so they
//! can't be edited in place. Instead the detected notes become an
//! [`Arrangement`] that can be changed freely, and [`build_spc`] writes a new
//! SPC: the game's instruments (BRR samples and their directory) stay in RAM, and
//! a small player program written here replaces the game's driver. It plays a
//! stream of DSP register writes and waits, with a 4 ms time grid.

use spcdeck_i18n::{tr, trf};
use crate::analysis::{Analysis, NoteEvent};
use spc_core::brr::decode_sample;
use spc_core::{Apu, CpuRegs, SpcFile, Tags, SAMPLE_RATE};
use std::collections::BTreeMap;

/// Song samples per driver tick (timer 0 at 8 kHz / 32 = 250 Hz).
pub const TICK: u64 = 128;
const TIMER_TARGET: u8 = 32;

/// Global DSP settings of an arrangement (echo, master volume…).
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
#[derive(Clone, Debug, PartialEq)]
pub struct Globals {
    pub mvol_l: i8,
    pub mvol_r: i8,
    pub evol_l: i8,
    pub evol_r: i8,
    pub efb: i8,
    /// Echo delay, 0-15 (×16 ms).
    pub edl: u8,
    pub esa: u8,
    pub dir: u8,
    pub fir: [i8; 8],
    /// Noise clock (FLG bits 0-4).
    pub noise_rate: u8,
    pub echo_enabled: bool,
}

impl Globals {
    pub fn from_regs(r: &[u8; 128]) -> Globals {
        let mut fir = [0i8; 8];
        for (i, f) in fir.iter_mut().enumerate() {
            *f = r[0x0F + i * 0x10] as i8;
        }
        Globals {
            mvol_l: r[0x0C] as i8,
            mvol_r: r[0x1C] as i8,
            evol_l: r[0x2C] as i8,
            evol_r: r[0x3C] as i8,
            efb: r[0x0D] as i8,
            edl: r[0x7D] & 0x0F,
            esa: r[0x6D],
            dir: r[0x5D],
            fir,
            noise_rate: r[0x6C] & 0x1F,
            echo_enabled: r[0x6C] & 0x20 == 0,
        }
    }

    fn writes(&self) -> Vec<(u8, u8)> {
        let mut w = vec![
            (0x6C, (if self.echo_enabled { 0 } else { 0x20 }) | (self.noise_rate & 0x1F)),
            (0x0C, self.mvol_l as u8),
            (0x1C, self.mvol_r as u8),
            (0x2C, self.evol_l as u8),
            (0x3C, self.evol_r as u8),
            (0x0D, self.efb as u8),
            (0x6D, self.esa),
            (0x7D, self.edl),
            (0x5D, self.dir),
            (0x2D, 0),
            (0x3D, 0),
            (0x4D, 0),
            (0x5C, 0),
        ];
        for (i, f) in self.fir.iter().enumerate() {
            w.push((0x0F + (i as u8) * 0x10, *f as u8));
        }
        w
    }
}

/// An editable song: notes on the 8 DSP voices plus global settings.
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
#[derive(Clone, Debug)]
pub struct Arrangement {
    /// Sorted by start.
    pub notes: Vec<NoteEvent>,
    /// Where playback jumps back to after `end` (None = the song stops).
    pub loop_start: Option<u64>,
    /// Song length in song samples.
    pub end: u64,
    pub globals: Globals,
}

impl Arrangement {
    /// Take the analyzed notes: the intro and one pass of the loop, or the whole song.
    pub fn from_analysis(spc: &SpcFile, a: &Analysis) -> Arrangement {
        let (end, loop_start) = match a.song_loop {
            Some(l) => (l.start + l.length, Some(l.start)),
            None => {
                let tagged = spc.tagged_length().map(|(p, _)| (p * SAMPLE_RATE as f64) as u64).filter(|&x| x > 0).unwrap_or(a.analyzed);
                (a.end.unwrap_or(tagged.min(a.analyzed)).max(SAMPLE_RATE as u64), None)
            }
        };
        let mut notes: Vec<NoteEvent> =
            a.notes.iter().filter(|n| n.start < end).map(|n| NoteEvent { end: n.end.min(end).max(n.start + 1), ..n.clone() }).collect();
        notes.sort_by_key(|n| (n.start, n.voice));
        // Global DSP state as the song sets it up: a moment after the first note.
        let first = notes.first().map(|n| n.start).unwrap_or(0);
        let globals = Globals::from_regs(&dsp_state_at(spc, first + 1600));
        Arrangement { notes, loop_start, end, globals }
    }

    pub fn sort(&mut self) {
        self.notes.sort_by_key(|n| (n.start, n.voice));
    }
}

/// DSP registers after emulating the original song up to `t`.
pub fn dsp_state_at(spc: &SpcFile, t: u64) -> [u8; 128] {
    let mut apu = Apu::from_spc(spc);
    apu.dsp.fast = true;
    for _ in 0..t {
        apu.run_sample();
    }
    apu.dsp.regs
}

// ------------------------------------------------------------------ free RAM

/// Which bytes of APU RAM the music needs (zero page, stack, sample
/// directory, samples, echo buffer, IPL area); the rest can be reused.
pub struct RamMap {
    used: Vec<bool>,
}

impl RamMap {
    /// `srcns`: the instruments that must be kept. Echo region from `g`.
    pub fn new(ram: &[u8; 0x10000], g: &Globals, srcns: &[u8]) -> RamMap {
        let mut used = vec![false; 0x10000];
        let mut mark = |from: usize, len: usize| {
            for i in from..from + len {
                used[i & 0xFFFF] = true;
            }
        };
        mark(0x0000, 0x200);
        mark(0xFFC0, 0x40);
        let dir = g.dir as usize * 0x100;
        let max = srcns.iter().copied().max().map(|m| m as usize + 1).unwrap_or(0);
        mark(dir, max * 4);
        for &s in srcns {
            let at = (dir + s as usize * 4) & 0xFFFF;
            let start = u16::from_le_bytes([ram[at], ram[(at + 1) & 0xFFFF]]);
            let lp = u16::from_le_bytes([ram[(at + 2) & 0xFFFF], ram[(at + 3) & 0xFFFF]]);
            for addr in [start, lp] {
                let d = decode_sample(ram, addr, 0xFFFF, 4096);
                mark(addr as usize, d.pcm.len() / 16 * 9);
            }
        }
        let echo_len = if g.edl == 0 { 4 } else { g.edl as usize * 2048 };
        mark(g.esa as usize * 0x100, echo_len);
        RamMap { used }
    }

    pub fn reserve(&mut self, from: usize, len: usize) {
        for i in from..from + len {
            self.used[i & 0xFFFF] = true;
        }
    }

    /// Does not allow the range to wrap into low RAM.
    pub fn is_free(&self, start: usize, len: usize) -> bool {
        self.used.get(start..start.saturating_add(len)).is_some_and(|span| !span.contains(&true))
    }

    /// For bank edits preserve nonzero bytes, including data belonging to the original driver.
    pub fn reserve_nonzero(&mut self, ram: &[u8; 65536]) {
        for (used, byte) in self.used.iter_mut().zip(ram) {
            *used |= *byte != 0;
        }
    }

    /// Start of the largest free block and its length.
    pub fn largest_free(&self) -> (usize, usize) {
        let mut best = (0, 0);
        let mut i = 0x200;
        while i < 0xFFC0 {
            if self.used[i] {
                i += 1;
                continue;
            }
            let s = i;
            while i < 0xFFC0 && !self.used[i] {
                i += 1;
            }
            if i - s > best.1 {
                best = (s, i - s);
            }
        }
        best
    }

    pub fn free_bytes(&self) -> usize {
        (0x200..0xFFC0).filter(|&i| !self.used[i]).count()
    }
}

// ------------------------------------------------------------------ driver

struct Asm {
    org: u16,
    code: Vec<u8>,
    labels: BTreeMap<&'static str, u16>,
    fixups: Vec<(usize, &'static str)>,
}

impl Asm {
    fn new(org: u16) -> Self {
        Asm { org, code: Vec::new(), labels: BTreeMap::new(), fixups: Vec::new() }
    }
    fn label(&mut self, name: &'static str) {
        self.labels.insert(name, self.org + self.code.len() as u16);
    }
    fn b(&mut self, bytes: &[u8]) {
        self.code.extend_from_slice(bytes);
    }
    /// Branch opcode with an 8-bit relative target.
    fn br(&mut self, op: u8, target: &'static str) {
        self.code.push(op);
        self.fixups.push((self.code.len(), target));
        self.code.push(0);
    }
    fn finish(mut self) -> Result<Vec<u8>, String> {
        for (at, name) in &self.fixups {
            let target = *self.labels.get(name).ok_or(tr("etiqueta desconocida"))? as i32;
            let next = self.org as i32 + *at as i32 + 1;
            let rel = target - next;
            if !(-128..=127).contains(&rel) {
                return Err(trf!("salto fuera de rango a {name}", name));
            }
            self.code[*at] = rel as i8 as u8;
        }
        Ok(self.code)
    }
}

/// The player program. Zero page: $00/$01 stream pointer, $02/$03 ticks left
/// (signed), $04 scratch. Stream bytes: `reg value` (reg < $80) writes a DSP
/// register; `$80|n` waits n ticks; `$FE lo hi` waits a 16-bit count; `$FD`
/// jumps to the loop point; `$FF` keys everything off and stops.
fn driver(org: u16, stream: u16, loop_at: u16) -> Result<Vec<u8>, String> {
    let lo = |v: u16| v as u8;
    let hi = |v: u16| (v >> 8) as u8;
    let mut a = Asm::new(org);
    a.b(&[0x8F, 0x00, 0xF1]); // MOV $F1,#0  (timers off, IPL ROM off)
    a.b(&[0x8F, lo(stream), 0x00, 0x8F, hi(stream), 0x01]);
    a.b(&[0x8F, 0x00, 0x02, 0x8F, 0x00, 0x03]);
    a.b(&[0x8F, TIMER_TARGET, 0xFA]); // timer 0 target
    a.b(&[0x8F, 0x01, 0xF1]); // start timer 0
    a.b(&[0x8D, 0x00]); // MOV Y,#0
                        // $FC ptr calls a shared pattern; $80 returns. Patterns never nest.
    a.br(0x2F, "next");
    a.label("call");
    a.b(&[
        0xF7, 0x00, 0x3A, 0x00, 0xC4, 0x07, // low byte
        0xF7, 0x00, 0x3A, 0x00, // A = high byte
        0xFA, 0x00, 0x05, 0xFA, 0x01, 0x06, // save return pointer
        0xC4, 0x01, 0xFA, 0x07, 0x00,
    ]);
    a.br(0x2F, "next");
    a.label("return");
    a.b(&[0xFA, 0x05, 0x00, 0xFA, 0x06, 0x01]);
    a.label("next");
    a.b(&[0xF7, 0x00, 0x3A, 0x00]); // MOV A,[$00]+Y ; INCW $00 (INCW changes N, so…)
    a.b(&[0x68, 0x80]); // CMP A,#$80
    a.br(0xB0, "cmd"); // BCS cmd: A >= $80 is a command
    a.b(&[0xC4, 0xF2, 0xF7, 0x00, 0x3A, 0x00, 0xC4, 0xF3]); // write DSP register
    a.br(0x2F, "next");
    a.label("cmd");
    a.b(&[0x68, 0xFC]);
    a.br(0xF0, "call");
    a.b(&[0x68, 0x80]);
    a.br(0xF0, "return");
    a.b(&[0x68, 0xFD]); // CMP A,#$FD
    a.br(0xF0, "jloop");
    a.br(0xB0, "special"); // A >= $FE
    a.b(&[0x28, 0x7F, 0x60, 0x84, 0x02, 0xC4, 0x02, 0xE4, 0x03, 0x88, 0x00, 0xC4, 0x03]); // left += n
    a.br(0x2F, "wait");
    a.label("special");
    a.b(&[0x68, 0xFE]);
    a.br(0xD0, "end"); // BNE end
    a.b(&[0xF7, 0x00, 0x3A, 0x00, 0x60, 0x84, 0x02, 0xC4, 0x02]); // left.lo += lo
    a.b(&[0xF7, 0x00, 0x3A, 0x00, 0x84, 0x03, 0xC4, 0x03]); // left.hi += hi (+carry)
    a.label("wait");
    a.b(&[0xE4, 0x03]); // MOV A,$03
    a.br(0x30, "next"); // negative: done
    a.b(&[0x04, 0x02]); // OR A,$02
    a.br(0xF0, "next"); // zero: done
    a.label("tick");
    a.b(&[0xE4, 0xFD]); // MOV A,$FD (timer 0 output, cleared on read)
    a.br(0xF0, "tick");
    a.b(&[0xC4, 0x04, 0xE4, 0x02, 0x80, 0xA4, 0x04, 0xC4, 0x02, 0xE4, 0x03, 0xA8, 0x00, 0xC4, 0x03]); // left -= A
    a.br(0x2F, "wait");
    a.label("jloop");
    a.b(&[0x8F, lo(loop_at), 0x00, 0x8F, hi(loop_at), 0x01]);
    a.br(0x2F, "next");
    a.label("end");
    a.b(&[0x8F, 0x5C, 0xF2, 0x8F, 0xFF, 0xF3]); // KOFF all
    a.label("halt");
    a.br(0x2F, "halt");
    a.finish()
}

/// Bytes the driver takes (code only).
pub const DRIVER_SIZE: usize = 172;

// ------------------------------------------------------------------ stream

#[derive(Default, Clone, Copy)]
struct VoiceRegs {
    known: bool,
    regs: [u8; 8], // VOLL VOLR PITCHL PITCHH SRCN ADSR1 ADSR2 GAIN
}

struct Stream {
    bytes: Vec<u8>,
    voices: [VoiceRegs; 8],
}

impl Stream {
    fn write(&mut self, reg: u8, v: u8) {
        self.bytes.push(reg & 0x7F);
        self.bytes.push(v);
    }
    fn wait(&mut self, mut ticks: u64) {
        while ticks > 0 {
            // $FC-$FF are commands. Split long waits to keep the signed counter positive.
            if ticks <= 123 {
                self.bytes.push(0x80 | ticks as u8);
                return;
            }
            let n = ticks.min(0x7FFF);
            self.bytes.extend_from_slice(&[0xFE, n as u8, (n >> 8) as u8]);
            ticks -= n;
        }
    }
    fn voice_reg(&mut self, v: usize, idx: usize, val: u8) {
        let vr = &mut self.voices[v];
        if !vr.known || vr.regs[idx] != val {
            vr.regs[idx] = val;
            self.bytes.push((v as u8 * 16 + idx as u8) & 0x7F);
            self.bytes.push(val);
        }
    }
    fn forget(&mut self) {
        for v in self.voices.iter_mut() {
            v.known = false;
        }
    }
    fn mark_known(&mut self, v: usize) {
        self.voices[v].known = true;
    }
}

fn tick_of(t: u64) -> u64 {
    (t + TICK / 2) / TICK
}

/// Build the register stream; returns (bytes, byte offset of the loop point).
fn build_stream(arr: &Arrangement) -> (Vec<u8>, usize) {
    #[derive(Clone)]
    enum Ev<'a> {
        Off(u8),
        Pitch(&'a NoteEvent),
        On(&'a NoteEvent),
        Mod(&'a NoteEvent, u64, u64),
    }
    let mut at: BTreeMap<u64, Vec<Ev>> = BTreeMap::new();
    let starts: std::collections::HashSet<(u8, u64)> = arr.notes.iter().map(|n| (n.voice, tick_of(n.start))).collect();
    let end_tick = tick_of(arr.end).max(1);
    for n in &arr.notes {
        let s = tick_of(n.start);
        if s >= end_tick {
            continue;
        }
        at.entry(s).or_default().push(if n.keyed { Ev::On(n) } else { Ev::Pitch(n) });
        let e = tick_of(n.end).max(s + 1).min(end_tick);
        if n.automation != Default::default() {
            let step = ((e - s) / 256).max(5);
            for dt in (step..e - s).step_by(step as usize) {
                at.entry(s + dt).or_default().push(Ev::Mod(n, dt, e - s));
            }
        }
        if !starts.contains(&(n.voice, e)) {
            at.entry(e).or_default().push(Ev::Off(n.voice));
        }
    }
    let loop_tick = arr.loop_start.map(|s| tick_of(s).min(end_tick - 1));
    if let Some(l) = loop_tick {
        at.entry(l).or_default();
    }
    let mut st = Stream { bytes: Vec::new(), voices: [VoiceRegs::default(); 8] };
    for (r, v) in arr.globals.writes() {
        st.write(r, v);
    }
    let (mut koff, mut non, mut eon) = (0u8, 0u8, 0u8);
    let mut loop_offset = 0;
    let mut now = 0u64;
    for (&tick, evs) in &at {
        if tick > end_tick {
            break;
        }
        st.wait(tick - now);
        now = tick;
        if Some(tick) == loop_tick {
            loop_offset = st.bytes.len();
            // Everything after the loop point has to be correct on every pass.
            st.forget();
            st.write(0x3D, non);
            st.write(0x4D, eon);
        }
        let mut offs = 0u8;
        let mut ons = 0u8;
        for ev in evs {
            match ev {
                Ev::Off(v) => offs |= 1 << v,
                Ev::Pitch(n) => {
                    let v = n.voice as usize;
                    st.voice_reg(v, 2, n.pitch as u8);
                    st.voice_reg(v, 3, (n.pitch >> 8) as u8 & 0x3F);
                }
                Ev::Mod(n, dt, len) => {
                    let (dt, len) = (*dt, *len);
                    let v = n.voice as usize;
                    let m = &n.automation;
                    let x = dt as f64 / len as f64;
                    if m.vibrato != 0 || m.glide != 0 {
                        let semis = x * m.glide as f64 + (dt as f64 * 0.004 * 5. * std::f64::consts::TAU).sin() * m.vibrato as f64 / 100.;
                        let pitch = (n.pitch as f64 * 2f64.powf(semis / 12.)).round().clamp(1., 16383.) as u16;
                        st.voice_reg(v, 2, pitch as u8);
                        st.voice_reg(v, 3, (pitch >> 8) as u8);
                    }
                    if m.fade {
                        for (ch, vol) in [n.vol_l, n.vol_r].into_iter().enumerate() {
                            st.voice_reg(v, ch, (vol as f64 * (1. - x)) as i8 as u8);
                        }
                    }
                    if m.echo_toggle && x >= 0.5 {
                        let new = if n.echo { eon & !(1 << v) } else { eon | (1 << v) };
                        if new != eon {
                            eon = new;
                            st.write(0x4D, eon);
                        }
                    }
                }
                Ev::On(n) => {
                    let v = n.voice as usize;
                    ons |= 1 << v;
                    let regs = [n.vol_l as u8, n.vol_r as u8, n.pitch as u8, (n.pitch >> 8) as u8 & 0x3F, n.srcn, n.adsr1, n.adsr2, n.gain];
                    for (i, r) in regs.iter().enumerate() {
                        st.voice_reg(v, i, *r);
                    }
                    st.mark_known(v);
                    let bit = 1u8 << v;
                    let want_non = if n.noise { non | bit } else { non & !bit };
                    let want_eon = if n.echo { eon | bit } else { eon & !bit };
                    if want_non != non {
                        non = want_non;
                        st.write(0x3D, non);
                    }
                    if want_eon != eon {
                        eon = want_eon;
                        st.write(0x4D, eon);
                    }
                }
            }
        }
        // A voice that is keyed on must not stay in KOFF.
        let new_koff = offs & !ons;
        if new_koff != koff || koff & ons != 0 {
            koff = new_koff;
            st.write(0x5C, koff);
        }
        if ons != 0 {
            st.write(0x4C, ons);
        }
    }
    st.wait(end_tick.saturating_sub(now));
    if loop_tick.is_some() {
        st.bytes.push(0xFD);
    } else {
        st.bytes.push(0xFF);
    }
    (st.bytes, loop_offset)
}

/// Extract repeated sequences of complete commands. Only reference a phrase
/// if it occurs at least twice. Never absorb the jump destination in a phrase.
fn pack(raw: Vec<u8>, lp: usize, base: usize) -> (Vec<u8>, usize) {
    use std::collections::HashMap;
    const N: usize = 8;
    let mut bounds = Vec::new();
    let mut offset = 0;
    while offset < raw.len() {
        bounds.push(offset);
        offset += match raw[offset] {
            0..=127 => 2,
            0xfe => 3,
            _ => 1,
        };
    }
    let mut freq = HashMap::new();
    for w in bounds.windows(N + 1) {
        if w[0] < lp && lp < w[N] {
            continue;
        }
        *freq.entry(&raw[w[0]..w[N]]).or_insert(0usize) += 1;
    }
    let mut out = Vec::new();
    let mut dict = Vec::new();
    let mut indices = HashMap::new();
    let mut fixes = Vec::new();
    let mut pos = 0;
    let mut new_lp = 0;
    while pos < bounds.len() {
        let i = bounds[pos];
        if i == lp {
            new_lp = out.len();
        }
        if pos + N < bounds.len() {
            let end = bounds[pos + N];
            let key = &raw[i..end];
            if !(i < lp && lp < end) && freq.get(key).copied().unwrap_or(0) >= 2 {
                let at = *indices.entry(key).or_insert_with(|| {
                    let a = dict.len();
                    dict.extend_from_slice(key);
                    dict.push(0x80);
                    a
                });
                fixes.push((out.len() + 1, at));
                out.extend_from_slice(&[0xfc, 0, 0]);
                pos += N;
                continue;
            }
        }
        out.extend_from_slice(&raw[i..bounds.get(pos + 1).copied().unwrap_or(raw.len())]);
        pos += 1;
    }
    if out.len() + dict.len() >= raw.len() {
        return (raw, lp);
    }
    let table = base + out.len();
    for (idx, addr) in fixes {
        out[idx..idx + 2].copy_from_slice(&((table + addr) as u16).to_le_bytes());
    }
    out.extend(dict);
    (out, new_lp)
}

#[derive(Clone, Copy, Debug, Default)]
pub struct MemoryBudget {
    pub needed: usize,
    pub available: usize,
    pub saved: usize,
}

struct Layout {
    ram: Box<[u8; 0x10000]>,
    stream: Vec<u8>,
    loop_off: usize,
    free_at: usize,
    budget: MemoryBudget,
}
pub fn memory_budget(original: &SpcFile, arr: &Arrangement) -> MemoryBudget {
    layout(original, arr).budget
}

fn layout(original: &SpcFile, arr: &Arrangement) -> Layout {
    // RAM as the music sees it (real RAM under the IPL ROM area).
    let mut ram = original.ram.clone();
    if original.ram[0xF1] & 0x80 != 0 {
        ram[0xFFC0..].copy_from_slice(&original.extra_ram);
    }
    let mut srcns: Vec<u8> = arr.notes.iter().map(|n| n.srcn).collect();
    srcns.sort_unstable();
    srcns.dedup();
    let map = RamMap::new(&ram, &arr.globals, &srcns);
    let (stream, loop_off) = build_stream(arr);
    let (free_at, free_len) = map.largest_free();
    let before = stream.len();
    let (stream, loop_off) = pack(stream, loop_off, free_at + DRIVER_SIZE);
    let budget = MemoryBudget { needed: DRIVER_SIZE + stream.len(), available: free_len, saved: before - stream.len() };
    Layout { ram, stream, loop_off, free_at, budget }
}

pub fn build_spc(original: &SpcFile, arr: &Arrangement) -> Result<SpcFile, String> {
    let Layout { mut ram, stream, loop_off, free_at, budget } = layout(original, arr);
    let (need, free_len) = (budget.needed, budget.available);
    if need > free_len {
        return Err(trf!("La canción editada no cabe en la memoria del SPC: necesita {need} bytes y el mayor espacio libre tiene {free_len}. Prueba con menos notas o un bucle más corto.", need, free_len));
    }
    let code_at = free_at as u16;
    let stream_at = code_at + DRIVER_SIZE as u16;
    let code = driver(code_at, stream_at, stream_at + loop_off as u16)?;
    debug_assert!(code.len() <= DRIVER_SIZE, "driver is {} bytes", code.len());
    ram[code_at as usize..code_at as usize + code.len()].copy_from_slice(&code);
    ram[stream_at as usize..stream_at as usize + stream.len()].copy_from_slice(&stream);
    // Hardware registers as the program expects them at start.
    for b in &mut ram[0xF0..0x100] {
        *b = 0;
    }
    ram[0xF0] = 0x0A;
    for b in &mut ram[0x00..0x10] {
        *b = 0;
    }
    let mut dsp = [0u8; 128];
    for (r, v) in arr.globals.writes() {
        dsp[r as usize] = v;
    }
    let mut extra = [0u8; 64];
    extra.copy_from_slice(&ram[0xFFC0..]);
    let tags = arrangement_tags(original, arr);
    Ok(SpcFile {
        regs: CpuRegs { pc: code_at, a: 0, x: 0, y: 0, psw: 0x02, sp: 0xEF },
        ram,
        dsp,
        extra_ram: extra,
        tags,
        sequence: None,
        script: None,
        has_id666: true,
    })
}

/// Run the unpacked stream from host memory. The SPC CPU is halted, so a
/// project can be monitored and rendered even when no driver would fit.
pub fn project_preview(original: &SpcFile, arr: &Arrangement) -> SpcFile {
    let (bytes, _) = build_stream(arr);
    let mut input = bytes.into_iter();
    let mut writes = Vec::new();
    let mut t = 0;
    while let Some(op) = input.next() {
        match op {
            0..=127 => writes.push((t, op, input.next().unwrap())),
            0x81..=0xfb => t += TICK * (op & 127) as u64,
            0xfe => t += TICK * u16::from_le_bytes([input.next().unwrap(), input.next().unwrap()]) as u64,
            _ => break,
        }
    }
    let mut out = original.clone();
    out.script = None;
    out.dsp = [0; 128];
    for (r, v) in arr.globals.writes() {
        out.dsp[r as usize] = v;
    }
    out.tags = arrangement_tags(original, arr);
    out.tags.title = trf!("{} · Estudio", original.tags.title);
    out.sequence = Some(std::sync::Arc::new(spc_core::spc_file::DspSequence {
        writes,
        loop_start: arr.loop_start.map(|s| (tick_of(s) * TICK).min(t - TICK)),
        end: t,
    }));
    out
}

fn arrangement_tags(original: &SpcFile, arr: &Arrangement) -> Tags {
    let mut tags: Tags = original.tags.clone();
    let tps = spc_core::spc_file::XID6_TICKS_PER_SECOND as u64;
    match arr.loop_start {
        Some(l) => {
            tags.intro_ticks = Some((l * tps / SAMPLE_RATE as u64) as u32);
            tags.loop_ticks = Some(((arr.end - l) * tps / SAMPLE_RATE as u64) as u32);
            tags.loop_count = Some(2);
            tags.play_seconds = Some(((l + 2 * (arr.end - l)) as f64 / SAMPLE_RATE as f64).ceil() as u32);
            tags.fade_ms = Some(10_000);
        }
        None => {
            tags.loop_count = None;
            tags.intro_ticks = None;
            tags.loop_ticks = None;
            tags.play_seconds = Some((arr.end as f64 / SAMPLE_RATE as f64).ceil() as u32);
            tags.fade_ms = Some(1000);
        }
    }
    tags.end_ticks = None;
    tags.fade_ticks = None;
    if !tags.comments.contains("SPC Deck") {
        let c = if tags.comments.is_empty() { tr("Editado con SPC Deck").to_string() } else { trf!("{} (editado con SPC Deck)", tags.comments) };
        tags.comments = c;
    }
    tags.emulator = 0;
    tags
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::analysis::{analyze, AnalysisOptions};
    use spc_core::demo::*;

    #[test]
    fn packing_preserves_loop_and_command_boundaries() {
        let phrase = [0x00, 0xFC, 0x01, 1, 0x02, 0x80, 3, 4, 4, 0xFF, 5, 6, 0xFE, 0, 1, 0x92];
        let mut raw = phrase.repeat(6);
        raw.push(0xfd);
        let (packed, lp) = pack(raw.clone(), 2 * phrase.len(), 0x4500);
        assert!(packed.len() < raw.len());
        assert_eq!(lp, 6);
        for call in packed[..18].chunks_exact(3) {
            assert_eq!(call[0], 0xfc);
            let offset = u16::from_le_bytes([call[1], call[2]]) as usize - 0x4500;
            assert_eq!(&packed[offset..offset + phrase.len()], &phrase);
            assert_eq!(packed[offset + phrase.len()], 0x80);
        }
        assert_eq!(packed[18], 0xfd);
    }

    #[test]
    fn host_playback_exceeds_spc_capacity() {
        let spc = demo_spc();
        let a = analyze(&spc, &AnalysisOptions::default());
        let mut arr = Arrangement::from_analysis(&spc, &a);
        let note = arr.notes.iter().find(|n| n.voice == 0 && n.keyed).unwrap().clone();
        arr.notes =
            (0..11000).map(|i| NoteEvent { pitch: 1000 + (i % 3000) as u16, start: i * 3200, end: i * 3200 + 2400, ..note.clone() }).collect();
        arr.loop_start = None;
        arr.end = 11000 * 3200;
        assert!(build_spc(&spc, &arr).is_err());
        let preview = project_preview(&spc, &arr);
        let mut apu = Apu::from_spc(&preview);
        let mut audio = [0i16; 32000];
        apu.render(&mut audio);
        assert!(audio.iter().any(|x| x.unsigned_abs() > 50));
        assert_eq!(apu.dsp.voice_info(0).pitch, 1004);
    }

    #[test]
    fn long_sequence_compression_and_full_project_fallback() {
        let mut songs = vec![demo_spc()];
        if let Some(path) = std::env::var_os("SPCDECK_TEST_SONG") {
            songs.push(SpcFile::parse(&std::fs::read(path).unwrap()).unwrap());
        }
        for (idx, song) in songs.into_iter().enumerate() {
            let a = analyze(&song, &AnalysisOptions::default());
            let mut arr = Arrangement::from_analysis(&song, &a);
            if idx == 0 {
                let note = arr.notes.iter().find(|n| n.keyed && n.voice == 0).unwrap().clone();
                arr.notes = (0..8192)
                    .map(|i| NoteEvent { start: i * 4096, end: i * 4096 + 3072, pitch: 1024 + 256 * (i % 4) as u16, ..note.clone() })
                    .collect();
                arr.loop_start = Some(4096 * 16);
                arr.end = 8192 * 4096;
            }
            let budget = memory_budget(&song, &arr);
            let (raw, lp) = build_stream(&arr);
            assert_eq!(raw.len() + DRIVER_SIZE, budget.needed + budget.saved);
            println!(
                "{} · {} notes · {} s · loop {:?} · {} bytes · {} saved · {} available",
                song.tags.title,
                arr.notes.len(),
                arr.end / 32000,
                arr.loop_start,
                budget.needed,
                budget.saved,
                budget.available
            );
            if idx == 0 {
                assert!(budget.saved > raw.len() / 3);
                let (packed, new_lp) = pack(raw, lp, 0);
                assert!(new_lp < packed.len());
            }
            if budget.needed > budget.available {
                assert!(build_spc(&song, &arr).is_err());
                let direct = project_preview(&song, &arr);
                let seq = direct.sequence.unwrap();
                assert_eq!(seq.end, arr.end);
                assert_eq!(seq.loop_start, arr.loop_start);
                assert!(seq.writes.last().unwrap().0 >= arr.notes.last().unwrap().start.saturating_sub(128));
            } else {
                assert!(build_spc(&song, &arr).is_ok());
            }
        }
    }

    #[test]
    fn automated_note_changes_the_dsp_over_time() {
        let spc = demo_spc();
        let a = analyze(&spc, &AnalysisOptions::default());
        let mut arr = Arrangement::from_analysis(&spc, &a);
        let mut n = arr.notes.iter().find(|n| n.voice == 0 && n.keyed).unwrap().clone();
        n.start = 0;
        n.end = 32000;
        n.echo = false;
        n.automation.glide = 12;
        n.automation.fade = true;
        n.automation.vibrato = 10;
        n.automation.echo_toggle = true;
        arr.notes = vec![n.clone()];
        arr.loop_start = None;
        arr.end = 32000;
        let built = build_spc(&spc, &arr).unwrap();
        let direct = project_preview(&spc, &arr);
        // Sample between control updates so SPC700 instruction latency does not straddle a write.
        for time in [3520, 11200, 17600, 24000, 29120] {
            let host = dsp_state_at(&direct, time);
            let regs = dsp_state_at(&built, time);
            for reg in [0, 1, 2, 3, 5, 6, 0x4d] {
                assert_eq!(regs[reg], host[reg], "DSP {reg:02X} at {time}");
            }
            assert_eq!([regs[5], regs[6]], [n.adsr1, n.adsr2]);
        }
        let regs = dsp_state_at(&built, 24000);
        let pitch = u16::from_le_bytes([regs[2], regs[3]]);
        assert!(pitch > n.pitch);
        assert!((regs[0] as i8).unsigned_abs() < n.vol_l.unsigned_abs());
        assert_eq!(regs[0x4d] & 1, 1);
    }

    #[test]
    fn driver_fits_its_budget() {
        let code = driver(0x1000, 0x1100, 0x1100).unwrap();
        assert!(code.len() <= DRIVER_SIZE, "{} bytes", code.len());
    }

    /// Rebuilding the demo from its own notes gives the same music.
    #[test]
    fn rebuilt_song_plays_the_same_notes() {
        let spc = demo_spc();
        let a = analyze(&spc, &AnalysisOptions::default());
        let arr = Arrangement::from_analysis(&spc, &a);
        let built = build_spc(&spc, &arr).unwrap();
        let bytes = built.to_bytes();
        let back = analyze(&SpcFile::parse(&bytes).unwrap(), &AnalysisOptions::default());
        let mel =
            |a: &Analysis| -> Vec<(i32, u64)> { a.notes.iter().filter(|n| n.voice == 0).take(24).map(|n| (a.note_number(n), n.start)).collect() };
        let (m0, m1) = (mel(&a), mel(&back));
        assert_eq!(m0.iter().map(|x| x.0).collect::<Vec<_>>(), m1.iter().map(|x| x.0).collect::<Vec<_>>());
        for (x, y) in m0.iter().zip(&m1) {
            assert!(x.1.abs_diff(y.1) <= TICK * 2, "timing {} vs {}", x.1, y.1);
        }
        // Loop kept.
        let l0 = a.song_loop.unwrap();
        let l1 = back.song_loop.expect("rebuilt song loops");
        assert!(l0.length.abs_diff(l1.length) <= TICK * 2, "{} vs {}", l0.length, l1.length);
        // Same instruments, same tuning.
        assert!((back.samples[&0].base_hz.unwrap() - DEMO_BASE_HZ).abs() < 2.0);
        // Audible.
        let mut apu = Apu::from_spc(&SpcFile::parse(&bytes).unwrap());
        let mut peak = 0i32;
        for _ in 0..(32000 * 6) {
            let (l, _) = apu.run_sample();
            peak = peak.max((l as i32).abs());
        }
        assert!(peak > 3000, "peak {peak}");
    }

    /// Every possible wait length round-trips (125-127 would collide with commands).
    #[test]
    fn waits_of_every_length_keep_their_timing() {
        let spc = demo_spc();
        let a = analyze(&spc, &AnalysisOptions::default());
        let mut arr = Arrangement::from_analysis(&spc, &a);
        arr.loop_start = None;
        let template = arr.notes.iter().find(|n| n.voice == 1).unwrap().clone();
        arr.notes.clear();
        let mut t = 0u64;
        let mut expected = Vec::new();
        for gap in [1u64, 60, 124, 125, 126, 127, 128, 300, 1400] {
            t += gap * TICK;
            arr.notes.push(NoteEvent { start: t, end: t + 20 * TICK, ..template.clone() });
            expected.push(t);
        }
        arr.end = t + 200 * TICK;
        let built = build_spc(&spc, &arr).unwrap();
        let back = analyze(&built, &AnalysisOptions { max_seconds: arr.end as f64 / 32000.0 + 2.0, stop_when_loop_found: false });
        let got: Vec<u64> = back.notes.iter().filter(|n| n.voice == 1).map(|n| n.start).collect();
        assert_eq!(got.len(), expected.len(), "{got:?}");
        for (g, e) in got.iter().zip(&expected) {
            assert!(g.abs_diff(*e) <= TICK, "{g} vs {e}");
        }
    }

    /// Edits show up in the rebuilt song: transpose the melody up a fifth.
    #[test]
    fn edits_are_heard() {
        let spc = demo_spc();
        let a = analyze(&spc, &AnalysisOptions::default());
        let mut arr = Arrangement::from_analysis(&spc, &a);
        let ratio = 2f64.powf(7.0 / 12.0);
        for n in arr.notes.iter_mut().filter(|n| n.voice == 0) {
            n.pitch = ((n.pitch as f64 * ratio).round() as u16).min(0x3FFF);
        }
        arr.notes.retain(|n| n.voice != 2); // and drop the hi-hat
        let built = build_spc(&spc, &arr).unwrap();
        let back = analyze(&built, &AnalysisOptions::default());
        let first = back.notes.iter().find(|n| n.voice == 0).unwrap();
        assert_eq!(back.note_number(first), DEMO_MELODY[0][0] as i32 + 7);
        assert!(back.notes.iter().all(|n| n.voice != 2));
    }
}
