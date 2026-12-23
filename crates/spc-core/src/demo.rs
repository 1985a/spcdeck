//! A small original song built as an SPC snapshot: a hand-assembled SPC700 driver,
//! two synthetic BRR instruments and a noise hi-hat, with echo on the melody.
//!
//! It exists so the player has something to play out of the box, and as a test
//! fixture with known notes (C major, 120 BPM, 1 s intro + 8 s loop).

use spcdeck_i18n::tr;
use crate::brr::encode_simple;
use crate::spc_file::{CpuRegs, SpcFile, Tags};

const CODE: u16 = 0x0200;
const DIR: u16 = 0x0300;
const SQUARE: u16 = 0x0400;
const SINE: u16 = 0x0440;
const SONG: u16 = 0x0800;

pub const DEMO_INTRO_ROWS: usize = 8;
pub const DEMO_LOOP_ROWS: usize = 64;
/// Each row lasts 4 ticks of a 31.25 ms timer = 125 ms = 4000 samples (a 16th note at 120 BPM).
pub const DEMO_SAMPLES_PER_ROW: u64 = 4000;
/// Base frequency of both instruments at pitch $1000 (32-sample period at 32 kHz).
pub const DEMO_BASE_HZ: f64 = 1000.0;

/// Melody, 8 eighth notes per bar (MIDI note numbers).
pub const DEMO_MELODY: [[u8; 8]; 4] =
    [[76, 79, 81, 79, 76, 74, 72, 74], [76, 76, 72, 69, 72, 76, 74, 72], [77, 81, 84, 81, 79, 77, 76, 77], [79, 83, 86, 83, 81, 79, 77, 74]];
/// Bass, 4 quarter notes per bar.
pub const DEMO_BASS: [[u8; 4]; 4] = [[48, 55, 60, 55], [45, 52, 57, 52], [41, 48, 53, 48], [43, 50, 55, 50]];

pub fn demo_pitch(note: u8) -> u16 {
    let f = 440.0 * 2f64.powf((note as f64 - 69.0) / 12.0);
    (4096.0 * f / DEMO_BASE_HZ).round() as u16
}

struct Asm {
    org: u16,
    bytes: Vec<u8>,
}

impl Asm {
    fn here(&self) -> u16 {
        self.org + self.bytes.len() as u16
    }
    fn b(&mut self, bytes: &[u8]) {
        self.bytes.extend_from_slice(bytes);
    }
    /// Emit a branch opcode (+ operands) with a placeholder offset; returns its patch position.
    fn branch(&mut self, prefix: &[u8]) -> usize {
        self.b(prefix);
        self.bytes.push(0);
        self.bytes.len() - 1
    }
    fn patch(&mut self, at: usize, target: u16) {
        let next = self.org as i32 + at as i32 + 1;
        let rel = target as i32 - next;
        assert!((-128..=127).contains(&rel));
        self.bytes[at] = rel as i8 as u8;
    }
    fn mov_dp_imm(&mut self, dp: u8, imm: u8) {
        self.b(&[0x8F, imm, dp]);
    }
}

/// One row: pitches for voices 0-2, then KOFF and KON masks.
fn song_rows() -> Vec<[u8; 8]> {
    let mut rows = Vec::new();
    let hat = demo_pitch(84);
    // Intro: bass and hi-hat only.
    for r in 0..DEMO_INTRO_ROWS {
        let bass = if r < 4 { 48 } else { 55 };
        let mut kon = 0x04u8;
        if r % 4 == 0 {
            kon |= 0x02;
        }
        let koff = if r == 0 { 0x01 } else { 0x00 };
        rows.push(row(demo_pitch(72), demo_pitch(bass), hat, koff, kon));
    }
    for bar in 0..4 {
        for r in 0..16 {
            let mel = DEMO_MELODY[bar][r / 2];
            let bass = DEMO_BASS[bar][r / 4];
            let mut kon = 0u8;
            if r % 2 == 0 {
                kon |= 0x01 | 0x04;
            }
            if r % 4 == 0 {
                kon |= 0x02;
            }
            rows.push(row(demo_pitch(mel), demo_pitch(bass), hat, 0, kon));
        }
    }
    rows
}

fn row(p0: u16, p1: u16, p2: u16, koff: u8, kon: u8) -> [u8; 8] {
    [p0 as u8, (p0 >> 8) as u8, p1 as u8, (p1 >> 8) as u8, p2 as u8, (p2 >> 8) as u8, koff, kon]
}

fn driver(song: u16, loop_row: u16, total_rows: u8, loop_rows: u8) -> Vec<u8> {
    let mut a = Asm { org: CODE, bytes: Vec::new() };
    a.mov_dp_imm(0x00, song as u8);
    a.mov_dp_imm(0x01, (song >> 8) as u8);
    a.mov_dp_imm(0x02, total_rows);
    a.mov_dp_imm(0xFA, 250); // timer 0: 8 kHz / 250 = 32 Hz
    a.mov_dp_imm(0xF1, 0x01); // enable timer 0
    let row = a.here();
    a.b(&[0x8D, 0x00]); // MOV Y,#0
                        // pitch registers of voices 0..2, then KOFF and KON
    let regs = [0x02u8, 0x03, 0x12, 0x13, 0x22, 0x23, 0x5C, 0x4C];
    for (i, reg) in regs.iter().enumerate() {
        a.b(&[0xF7, 0x00]); // MOV A,[$00]+Y
        a.mov_dp_imm(0xF2, *reg);
        a.b(&[0xC4, 0xF3]); // MOV $F3,A
        if i < regs.len() - 1 {
            a.b(&[0xFC]); // INC Y
        }
    }
    // pointer += 8
    a.b(&[0xE4, 0x00, 0x60, 0x88, 0x08, 0xC4, 0x00, 0xE4, 0x01, 0x88, 0x00, 0xC4, 0x01]);
    let to_cont = a.branch(&[0x6E, 0x02]); // DBNZ $02,cont
    a.mov_dp_imm(0x00, loop_row as u8);
    a.mov_dp_imm(0x01, (loop_row >> 8) as u8);
    a.mov_dp_imm(0x02, loop_rows);
    let cont = a.here();
    a.patch(to_cont, cont);
    a.mov_dp_imm(0x03, 4);
    let wait = a.here();
    a.b(&[0xE4, 0xFD]); // MOV A,$FD (read and clear timer 0 output)
    let p = a.branch(&[0xF0]); // BEQ wait
    a.patch(p, wait);
    let p = a.branch(&[0x6E, 0x03]); // DBNZ $03,wait
    a.patch(p, wait);
    let p = a.branch(&[0x2F]); // BRA row
    a.patch(p, row);
    a.bytes
}

/// Build the demo as a parsed snapshot.
pub fn demo_spc() -> SpcFile {
    let mut ram = Box::new([0u8; 0x10000]);
    let rows = song_rows();
    let total = rows.len() as u8;
    let loop_row = SONG + (DEMO_INTRO_ROWS as u16) * 8;
    let code = driver(SONG, loop_row, total, DEMO_LOOP_ROWS as u8);
    ram[CODE as usize..CODE as usize + code.len()].copy_from_slice(&code);
    for (i, r) in rows.iter().enumerate() {
        let at = SONG as usize + i * 8;
        ram[at..at + 8].copy_from_slice(r);
    }
    // Instruments: one cycle of 32 samples each.
    let square: Vec<i16> = (0..32).map(|i| if i < 16 { 7 << 10 } else { -(7 << 10) }).collect();
    let sine: Vec<i16> = (0..32).map(|i| ((7.0 * (2.0 * std::f64::consts::PI * i as f64 / 32.0).sin()).round() as i16) << 11).collect();
    for (addr, pcm) in [(SQUARE, &square), (SINE, &sine)] {
        let brr = encode_simple(pcm, true);
        ram[addr as usize..addr as usize + brr.len()].copy_from_slice(&brr);
    }
    for (i, addr) in [SQUARE, SINE].iter().enumerate() {
        let at = DIR as usize + i * 4;
        ram[at..at + 2].copy_from_slice(&addr.to_le_bytes());
        ram[at + 2..at + 4].copy_from_slice(&addr.to_le_bytes());
    }
    let mut dsp = [0u8; 128];
    let set = |d: &mut [u8; 128], r: usize, v: u8| d[r] = v;
    // voice 0: melody (square, echo)
    for (r, v) in [(0x00, 0x50), (0x01, 0x40), (0x04, 0), (0x05, 0x8E), (0x06, 0xB6)] {
        set(&mut dsp, r, v);
    }
    // voice 1: bass (sine)
    for (r, v) in [(0x10, 0x58), (0x11, 0x58), (0x14, 1), (0x15, 0x8F), (0x16, 0xEA)] {
        set(&mut dsp, r, v);
    }
    // voice 2: hi-hat (noise)
    for (r, v) in [(0x20, 0x24), (0x21, 0x2C), (0x24, 1), (0x25, 0xFF), (0x26, 0x1C)] {
        set(&mut dsp, r, v);
    }
    for (r, v) in [
        (0x0C, 0x70),
        (0x1C, 0x70),
        (0x2C, 0x28),
        (0x3C, 0x28),
        (0x6C, 0x1E),
        (0x0D, 0x50),
        (0x3D, 0x04),
        (0x4D, 0x01),
        (0x5D, (DIR >> 8) as u8),
        (0x6D, 0x60),
        (0x7D, 0x03),
        (0x0F, 0x7F),
    ] {
        set(&mut dsp, r, v);
    }
    let tags = Tags {
        title: tr("Demo").into(),
        game: tr("SPC Deck").into(),
        artist: tr("SPC Deck").into(),
        dumper: "spcdeck".into(),
        comments: tr("Cancion original de prueba").into(),
        date: "10/26/2026".into(),
        play_seconds: Some(25),
        fade_ms: Some(5000),
        ..Default::default()
    };
    SpcFile {
        regs: CpuRegs { pc: CODE, a: 0, x: 0, y: 0, psw: 0x02, sp: 0xEF },
        ram,
        dsp,
        extra_ram: [0; 64],
        tags,
        sequence: None,
        script: None,
        has_id666: true,
    }
}

/// The demo as SPC file bytes.
pub fn demo_spc_bytes() -> Vec<u8> {
    demo_spc().to_bytes()
}
