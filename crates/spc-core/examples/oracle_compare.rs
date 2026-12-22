//! Developer tool: compare this emulator against an external reference renderer.
//!
//! The reference is any program with the interface
//! `oracle <in.spc> <frames> <out.raw> <state.bin>` that writes 16-bit stereo PCM
//! and a state dump (pc lo, pc hi, a, x, y, psw, sp, then 64 KiB of RAM).
//!
//! cargo run --release -p spc-core --example oracle_compare -- /path/to/oracle [random-cases]

use spc_core::demo::demo_spc;
use spc_core::{Apu, SpcFile};
use std::process::Command;

struct Rng(u64);
impl Rng {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }
    fn byte(&mut self) -> u8 {
        self.next() as u8
    }
}

fn run_oracle(oracle: &str, spc: &[u8], frames: usize, tag: &str) -> (Vec<i16>, Vec<u8>) {
    let dir = std::env::temp_dir();
    let inp = dir.join(format!("oc_{tag}.spc"));
    let raw = dir.join(format!("oc_{tag}.raw"));
    let st = dir.join(format!("oc_{tag}.st"));
    std::fs::write(&inp, spc).unwrap();
    let ok = Command::new(oracle).arg(&inp).arg(frames.to_string()).arg(&raw).arg(&st).status().unwrap();
    assert!(ok.success(), "oracle failed");
    let pcm = std::fs::read(&raw).unwrap().chunks_exact(2).map(|b| i16::from_le_bytes([b[0], b[1]])).collect();
    (pcm, std::fs::read(&st).unwrap())
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let oracle = args.get(1).expect("path to oracle binary");
    let cases: usize = args.get(2).map(|s| s.parse().unwrap()).unwrap_or(2000);

    // 1) Audio comparison on the demo song.
    let spc = demo_spc();
    let frames = 32000 * 10;
    let (ref_pcm, _) = run_oracle(oracle, &spc.to_bytes(), frames, "demo");
    let mut apu = Apu::from_spc(&SpcFile::parse(&spc.to_bytes()).unwrap());
    let mut mine = vec![0i16; frames * 2];
    apu.render(&mut mine);
    let (mut dot, mut ea, mut eb, mut exact, mut maxdiff) = (0f64, 0f64, 0f64, 0usize, 0i32);
    for (a, b) in mine.iter().zip(&ref_pcm) {
        dot += *a as f64 * *b as f64;
        ea += (*a as f64).powi(2);
        eb += (*b as f64).powi(2);
        if a == b {
            exact += 1;
        }
        maxdiff = maxdiff.max((*a as i32 - *b as i32).abs());
    }
    println!(
        "demo audio: correlation {:.6}, exact samples {:.2}%, max diff {}, rms mine {:.0} ref {:.0}",
        dot / (ea.sqrt() * eb.sqrt()),
        100.0 * exact as f64 / mine.len() as f64,
        maxdiff,
        (ea / mine.len() as f64).sqrt(),
        (eb / mine.len() as f64).sqrt()
    );

    // 2) CPU fuzzing: random RAM and registers, DSP muted with echo writes off.
    let mut rng = Rng(0x9E3779B97F4A7C15);
    let mut equal = 0;
    let mut bads: Vec<String> = Vec::new();
    for case in 0..cases {
        let mut s = demo_spc();
        for b in s.ram.iter_mut() {
            *b = rng.byte();
        }
        let r = &mut s.ram[0xF0..0x100];
        r[0] = 0x0A; // TEST
        r[1] = 0x00; // CONTROL: timers and IPL off
        r[0xD] = 0;
        r[0xE] = 0;
        r[0xF] = 0;
        s.dsp = [0; 128];
        s.dsp[0x6C] = 0xE0; // FLG: reset + mute + echo write disable
        s.regs.pc = (rng.next() as u16) & 0xFFBF;
        s.regs.a = rng.byte();
        s.regs.x = rng.byte();
        s.regs.y = rng.byte();
        s.regs.psw = rng.byte();
        s.regs.sp = rng.byte();
        let bytes = s.to_bytes();
        let n = 2;
        let (_, st) = run_oracle(oracle, &bytes, n, "fuzz");
        let mut apu = Apu::from_spc(&SpcFile::parse(&bytes).unwrap());
        for _ in 0..n {
            apu.run_sample();
        }
        let c = apu.cpu;
        let mine_regs = [c.pc as u8, (c.pc >> 8) as u8, c.a, c.x, c.y, c.psw, c.sp];
        let mut diffs = Vec::new();
        if mine_regs[..] != st[..7] {
            diffs.push(format!("regs mine {:02X?} ref {:02X?}", mine_regs, &st[..7]));
        }
        for a in 0..0x10000usize {
            if (0xF0..0x100).contains(&a) {
                continue;
            }
            if apu.ram[a] != st[7 + a] {
                diffs.push(format!("ram[{a:04X}] mine {:02X} ref {:02X}", apu.ram[a], st[7 + a]));
                if diffs.len() > 4 {
                    break;
                }
            }
        }
        if diffs.is_empty() {
            equal += 1;
        } else if bads.len() < 8 {
            bads.push(format!("case {case}: start pc {:04X} op {:02X} halted {}: {}", s.regs.pc, s.ram[s.regs.pc as usize], c.halted, diffs.join("; ")));
        }
    }
    println!("cpu fuzz: {equal}/{cases} identical");
    for b in bads {
        println!("mismatch: {b}");
    }
}
