//! S-DSP emulation: 8 BRR voices, ADSR/GAIN envelopes, noise, pitch modulation,
//! echo with 8-tap FIR.
//!
//! Clock-accurate: each 32 kHz sample is 32 DSP clocks, and every clock does the
//! part of the work the chip does at that moment (register latches, BRR fetches,
//! ENVX/OUTX/ENDX updates, echo reads and writes). This is a Rust translation of
//! the accurate SPC_DSP from snes_spc 0.9.0, the one bsnes uses:
//!
//!   Copyright (C) 2007 Shay Green. This module is free software; you can
//!   redistribute it and/or modify it under the terms of the GNU Lesser General
//!   Public License as published by the Free Software Foundation; either
//!   version 2.1 of the License, or (at your option) any later version.
//!
//! SPC Deck's extras (per-voice mute and gain, other interpolations, the
//! "force disable" switches, user pitch shift, note events and the fast analysis
//! mode) sit on top. With their default values the output is that of the chip.

use spcdeck_i18n::tr;
use crate::tables::{COUNTER_OFFSETS, COUNTER_RANGE, COUNTER_RATES, GAUSS};
use std::sync::OnceLock;

// Global register addresses.
pub const R_MVOLL: usize = 0x0C;
pub const R_MVOLR: usize = 0x1C;
pub const R_EVOLL: usize = 0x2C;
pub const R_EVOLR: usize = 0x3C;
pub const R_KON: usize = 0x4C;
pub const R_KOFF: usize = 0x5C;
pub const R_FLG: usize = 0x6C;
pub const R_ENDX: usize = 0x7C;
pub const R_EFB: usize = 0x0D;
pub const R_PMON: usize = 0x2D;
pub const R_NON: usize = 0x3D;
pub const R_EON: usize = 0x4D;
pub const R_DIR: usize = 0x5D;
pub const R_ESA: usize = 0x6D;
pub const R_EDL: usize = 0x7D;
const R_FIR: usize = 0x0F;
// Per-voice register offsets.
pub const V_VOLL: usize = 0;
pub const V_VOLR: usize = 1;
pub const V_PITCHL: usize = 2;
pub const V_PITCHH: usize = 3;
pub const V_SRCN: usize = 4;
pub const V_ADSR1: usize = 5;
pub const V_ADSR2: usize = 6;
pub const V_GAIN: usize = 7;
pub const V_ENVX: usize = 8;
pub const V_OUTX: usize = 9;

/// DSP clocks in one output sample.
pub const CLOCKS_PER_SAMPLE: u32 = 32;

/// Sample interpolation used when reading BRR data at arbitrary pitch.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default, Hash)]
pub enum Interpolation {
    /// 2-point linear.
    Linear,
    /// 4-point cubic (Catmull-Rom).
    Cubic,
    /// 4-point Gaussian, bit-exact with the hardware.
    #[default]
    Gaussian,
    /// 8-point windowed sinc.
    Sinc,
}

impl Interpolation {
    pub const ALL: [Interpolation; 4] = [Interpolation::Linear, Interpolation::Cubic, Interpolation::Gaussian, Interpolation::Sinc];
    pub fn name(self) -> &'static str {
        match self {
            Interpolation::Linear => tr("Lineal"),
            Interpolation::Cubic => tr("Cúbica"),
            Interpolation::Gaussian => tr("Gaussiana"),
            Interpolation::Sinc => tr("Sinc"),
        }
    }
    pub fn next(self) -> Self {
        let i = Self::ALL.iter().position(|&x| x == self).unwrap();
        Self::ALL[(i + 1) % 4]
    }
}

/// Switches that force parts of the DSP off (the original player's "force disable" menu).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct DspOptions {
    pub disable_surround: bool,
    pub disable_echo: bool,
    pub disable_fir: bool,
    pub disable_pmod: bool,
    pub disable_noise: bool,
    pub disable_envelope: bool,
    /// Leave out the voices' direct sound and keep only the echo return
    /// (with `disable_echo` the opposite: only the direct sound). The echo
    /// itself runs as usual, so both halves add up to the full output.
    pub disable_main: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum EnvMode {
    Release,
    Attack,
    Decay,
    Sustain,
}

/// Note events seen by the DSP, used for visualization, analysis and MIDI export.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DspEvent {
    KeyOn { voice: u8, sample: u64, srcn: u8, pitch: u16 },
    KeyOff { voice: u8, sample: u64 },
}

/// Snapshot of one voice for displays.
#[derive(Clone, Copy, Debug, Default)]
pub struct VoiceInfo {
    /// The voice is producing (or about to produce) sound.
    pub active: bool,
    pub releasing: bool,
    /// 11-bit envelope level.
    pub env: u16,
    /// Pitch register value (14 bits), before any user pitch shift.
    pub pitch: u16,
    pub srcn: u8,
    pub vol_l: i8,
    pub vol_r: i8,
    /// Last output sample after envelope (before volume).
    pub out: i16,
    /// Incremented on every key-on, so displays can spot retriggers.
    pub key_on_serial: u32,
    pub noise: bool,
    pub echo: bool,
}

/// Decoded BRR samples, twice over so a window never needs wrapping.
const BRR_BUF: usize = 12;
const BRR_BLOCK: u16 = 9;

#[derive(Clone)]
struct Voice {
    buf: [i32; BRR_BUF * 2],
    /// Where the next four samples will be decoded (0, 4 or 8).
    buf_pos: usize,
    /// Fractional position in the sample (0x1000 = one sample).
    interp_pos: i32,
    brr_addr: u16,
    brr_offset: u16,
    /// Key-on setup phase, counting down from 5.
    kon_delay: u8,
    env_mode: EnvMode,
    env: i32,
    /// Used by GAIN mode 7 (an obscure quirk).
    hidden_env: i32,
    t_envx_out: u8,
    /// Last output after the envelope, for displays.
    out: i32,
    key_on_serial: u32,
}

impl Default for Voice {
    fn default() -> Self {
        Voice {
            buf: [0; BRR_BUF * 2],
            buf_pos: 0,
            interp_pos: 0,
            brr_addr: 0,
            brr_offset: 1,
            kon_delay: 0,
            env_mode: EnvMode::Release,
            env: 0,
            hidden_env: 0,
            t_envx_out: 0,
            out: 0,
            key_on_serial: 0,
        }
    }
}

#[derive(Clone)]
pub struct Dsp {
    pub regs: [u8; 128],
    voices: [Voice; 8],

    // Echo history: the 8 most recent samples, twice over.
    echo_hist: [[i32; 2]; 16],
    echo_hist_pos: usize,
    every_other_sample: bool,
    kon: u8,
    noise: i32,
    counter: i32,
    echo_offset: usize,
    echo_length: usize,
    /// Next clock to run (0-31).
    phase: u32,

    // Hidden registers also written when the main register is.
    new_kon: u8,
    endx_buf: u8,
    envx_buf: u8,
    outx_buf: u8,

    // Latched once per sample.
    t_pmon: u8,
    t_non: u8,
    t_eon: u8,
    t_dir: u8,
    t_koff: u8,
    // Read a few clocks ahead, then used.
    t_brr_next_addr: u16,
    t_adsr0: u8,
    t_brr_header: u8,
    t_brr_byte: u8,
    t_srcn: u8,
    t_esa: u8,
    t_echo_enabled: u8,
    // Recalculated every sample.
    t_dir_addr: usize,
    t_pitch: i32,
    t_output: i32,
    t_looped: u8,
    t_echo_ptr: usize,
    t_main_out: [i32; 2],
    t_echo_out: [i32; 2],
    t_echo_in: [i32; 2],

    /// Last sample sent to the DAC and whether one came out since `take_output`.
    output: (i16, i16),
    has_output: bool,

    /// Voices excluded from the mix by the user (bit n = voice n). They keep running.
    pub mute_mask: u8,
    pub gains: [[f32; 2]; 8],
    pub interpolation: Interpolation,
    pub options: DspOptions,
    /// User pitch multiplier in 16.16 fixed point (65536 = unchanged).
    pub pitch_scale: u32,
    /// When true, key-on/off events are appended to `events`.
    pub record_events: bool,
    pub events: Vec<DspEvent>,
    /// Total frames generated since load.
    pub sample_index: u64,
    /// Analysis mode: keep envelopes, key-on/off, pitch and BRR stepping exact,
    /// but skip interpolation, mixing and echo (the output is silence).
    pub fast: bool,
}

impl Default for Dsp {
    fn default() -> Self {
        Self::new()
    }
}

#[inline]
fn clamp16(v: i32) -> i32 {
    v.clamp(-32768, 32767)
}

#[inline]
fn read16(ram: &[u8; 0x10000], addr: usize) -> u16 {
    u16::from_le_bytes([ram[addr & 0xFFFF], ram[(addr + 1) & 0xFFFF]])
}

fn sinc_table() -> &'static [[f32; 8]; 256] {
    static TABLE: OnceLock<Box<[[f32; 8]; 256]>> = OnceLock::new();
    TABLE.get_or_init(|| {
        let mut t = Box::new([[0f32; 8]; 256]);
        let cutoff = 0.92f64;
        for (phase, row) in t.iter_mut().enumerate() {
            let frac = phase as f64 / 256.0;
            let mut sum = 0.0;
            for (j, w) in row.iter_mut().enumerate() {
                let x = (j as f64 - 3.0) - frac; // taps sit at in[-2..=5], centre between in[1] and in[2]
                let s = if x.abs() < 1e-9 { 1.0 } else { (std::f64::consts::PI * x * cutoff).sin() / (std::f64::consts::PI * x * cutoff) };
                let n = (x + 4.0) / 8.0; // Blackman window over [-4, 4]
                let win = 0.42 - 0.5 * (2.0 * std::f64::consts::PI * n).cos() + 0.08 * (4.0 * std::f64::consts::PI * n).cos();
                *w = (s * win) as f32;
                sum += s * win;
            }
            for w in row.iter_mut() {
                *w = (*w as f64 / sum) as f32;
            }
        }
        t
    })
}

impl Dsp {
    pub fn new() -> Self {
        Dsp {
            regs: [0; 128],
            voices: Default::default(),
            echo_hist: [[0; 2]; 16],
            echo_hist_pos: 0,
            every_other_sample: true,
            kon: 0,
            noise: 0x4000,
            counter: 0,
            echo_offset: 0,
            echo_length: 0,
            phase: 0,
            new_kon: 0,
            endx_buf: 0,
            envx_buf: 0,
            outx_buf: 0,
            t_pmon: 0,
            t_non: 0,
            t_eon: 0,
            t_dir: 0,
            t_koff: 0,
            t_brr_next_addr: 0,
            t_adsr0: 0,
            t_brr_header: 0,
            t_brr_byte: 0,
            t_srcn: 0,
            t_esa: 0,
            t_echo_enabled: 0,
            t_dir_addr: 0,
            t_pitch: 0,
            t_output: 0,
            t_looped: 0,
            t_echo_ptr: 0,
            t_main_out: [0; 2],
            t_echo_out: [0; 2],
            t_echo_in: [0; 2],
            output: (0, 0),
            has_output: false,
            mute_mask: 0,
            gains: [[1.0; 2]; 8],
            interpolation: Interpolation::Gaussian,
            options: DspOptions::default(),
            pitch_scale: 65536,
            record_events: false,
            events: Vec::new(),
            sample_index: 0,
            fast: false,
        }
    }

    /// Load registers from a snapshot and reset internal state.
    pub fn load(&mut self, regs: &[u8; 128]) {
        let keep = (self.gains, self.mute_mask, self.interpolation, self.options, self.pitch_scale, self.record_events, self.fast);
        *self = Dsp::new();
        (self.gains, self.mute_mask, self.interpolation, self.options, self.pitch_scale, self.record_events, self.fast) = keep;
        self.regs = *regs;
        self.new_kon = regs[R_KON];
        self.t_dir = regs[R_DIR];
        self.t_esa = regs[R_ESA];
    }

    #[inline]
    pub fn read(&self, addr: u8) -> u8 {
        self.regs[(addr & 0x7F) as usize]
    }

    pub fn write(&mut self, addr: u8, value: u8) {
        let a = (addr & 0x7F) as usize;
        self.regs[a] = value;
        match a & 0x0F {
            V_ENVX => self.envx_buf = value,
            V_OUTX => self.outx_buf = value,
            0x0C => {
                if a == R_KON {
                    self.new_kon = value;
                }
                if a == R_ENDX {
                    // Always cleared, whatever is written.
                    self.endx_buf = 0;
                    self.regs[R_ENDX] = 0;
                }
            }
            _ => {}
        }
    }

    pub fn voice_info(&self, v: usize) -> VoiceInfo {
        let voice = &self.voices[v];
        let r = &self.regs[v * 16..v * 16 + 16];
        VoiceInfo {
            active: voice.kon_delay > 0 || voice.env > 0,
            releasing: voice.env_mode == EnvMode::Release,
            env: voice.env as u16,
            pitch: (r[V_PITCHL] as u16 | ((r[V_PITCHH] as u16 & 0x3F) << 8)),
            srcn: r[V_SRCN],
            vol_l: r[V_VOLL] as i8,
            vol_r: r[V_VOLR] as i8,
            out: voice.out as i16,
            key_on_serial: voice.key_on_serial,
            noise: self.regs[R_NON] & (1 << v) != 0,
            echo: self.regs[R_EON] & (1 << v) != 0,
        }
    }

    /// Address of a sample's (start, loop) pair from the directory.
    pub fn sample_addresses(&self, ram: &[u8; 0x10000], srcn: u8) -> (u16, u16) {
        let base = self.regs[R_DIR] as usize * 0x100 + srcn as usize * 4;
        (read16(ram, base), read16(ram, base + 2))
    }

    /// Zero the echo buffer region (many SPC dumps contain garbage there).
    pub fn clear_echo(&self, ram: &mut [u8; 0x10000]) {
        if self.regs[R_FLG] & 0x20 == 0 {
            let start = self.regs[R_ESA] as usize * 0x100;
            let len = ((self.regs[R_EDL] as usize & 0x0F) * 0x800).max(4);
            for i in 0..len {
                ram[(start + i) & 0xFFFF] = 0;
            }
        }
    }

    /// Clock within the current sample (0-31).
    pub fn phase(&self) -> u32 {
        self.phase
    }

    /// The sample that came out during the clocks run since the last call, if any.
    pub fn take_output(&mut self) -> Option<(i16, i16)> {
        std::mem::take(&mut self.has_output).then_some(self.output)
    }

    /// Generate one stereo frame (32 clocks). `ram` is the shared 64 KiB APU RAM.
    pub fn run_sample(&mut self, ram: &mut [u8; 0x10000]) -> (i16, i16) {
        self.run(ram, CLOCKS_PER_SAMPLE);
        self.take_output().unwrap_or(self.output)
    }

    /// Run `clocks` DSP clocks.
    pub fn run(&mut self, ram: &mut [u8; 0x10000], clocks: u32) {
        for _ in 0..clocks {
            let phase = self.phase;
            self.phase = (phase + 1) & 31;
            self.clock(ram, phase);
        }
    }

    // ------------------------------------------------------------ timing

    /// The work of one clock. Voice steps V1-V9 of different voices overlap, as
    /// on the chip; the table is the one from snes_spc.
    fn clock(&mut self, ram: &mut [u8; 0x10000], phase: u32) {
        match phase {
            0 => {
                self.v5(0);
                self.v2(ram, 1);
            }
            1 => {
                self.v6(0);
                self.v3(ram, 1);
            }
            2 | 5 | 8 | 11 | 14 => self.v7_v4_v1(ram, (phase / 3) as usize),
            3 | 6 | 9 | 12 | 15 => self.v8_v5_v2(ram, (phase / 3 - 1) as usize),
            4 | 7 | 10 | 13 | 16 => self.v9_v6_v3(ram, (phase / 3 - 1) as usize),
            17 => {
                self.v1(0);
                self.v7(5);
                self.v4(ram, 6);
            }
            18 => self.v8_v5_v2(ram, 5),
            19 => self.v9_v6_v3(ram, 5),
            20 => {
                self.v1(1);
                self.v7(6);
                self.v4(ram, 7);
            }
            21 => {
                self.v8(6);
                self.v5(7);
                self.v2(ram, 0); // t_brr_next_addr order dependency
            }
            22 => {
                self.v3a(0);
                self.v9(6);
                self.v6(7);
                self.echo_22(ram);
            }
            23 => {
                self.v7(7);
                self.echo_23(ram);
            }
            24 => {
                self.v8(7);
                self.echo_24();
            }
            25 => {
                self.v3b(ram, 0);
                self.v9(7);
                self.echo_25();
            }
            26 => self.echo_26(),
            27 => {
                self.misc_27();
                self.echo_27();
            }
            28 => {
                self.misc_28();
                self.echo_28();
            }
            29 => {
                self.misc_29();
                self.echo_29(ram);
            }
            30 => {
                self.misc_30();
                self.v3c(ram, 0);
                self.echo_30(ram);
            }
            _ => {
                self.v4(ram, 0);
                self.v1(2);
            }
        }
    }

    fn v7_v4_v1(&mut self, ram: &mut [u8; 0x10000], v: usize) {
        self.v7(v);
        self.v1(v + 3);
        self.v4(ram, v + 1);
    }
    fn v8_v5_v2(&mut self, ram: &mut [u8; 0x10000], v: usize) {
        self.v8(v);
        self.v5(v + 1);
        self.v2(ram, v + 2);
    }
    fn v9_v6_v3(&mut self, ram: &mut [u8; 0x10000], v: usize) {
        self.v9(v);
        self.v6(v + 1);
        self.v3(ram, v + 2);
    }

    // ------------------------------------------------------------ counters

    #[inline]
    fn run_counters(&mut self) {
        self.counter -= 1;
        if self.counter < 0 {
            self.counter = COUNTER_RANGE - 1;
        }
    }

    /// True when a rate's period elapses on this sample.
    #[inline]
    fn counter_fires(&self, rate: usize) -> bool {
        (self.counter as u32 + COUNTER_OFFSETS[rate]).is_multiple_of(COUNTER_RATES[rate])
    }

    // ------------------------------------------------------------ misc

    fn misc_27(&mut self) {
        // Voice 0 doesn't support PMON.
        self.t_pmon = if self.options.disable_pmod { 0 } else { self.regs[R_PMON] & 0xFE };
    }
    fn misc_28(&mut self) {
        self.t_non = if self.options.disable_noise { 0 } else { self.regs[R_NON] };
        self.t_eon = self.regs[R_EON];
        self.t_dir = self.regs[R_DIR];
    }
    fn misc_29(&mut self) {
        self.every_other_sample = !self.every_other_sample;
        if self.every_other_sample {
            // Clears KON 63 clocks after it was last read.
            self.new_kon &= !self.kon;
        }
    }
    fn misc_30(&mut self) {
        if self.every_other_sample {
            self.kon = self.new_kon;
            self.t_koff = self.regs[R_KOFF];
        }
        self.run_counters();
        if self.counter_fires((self.regs[R_FLG] & 0x1F) as usize) {
            let feedback = (self.noise << 13) ^ (self.noise << 14);
            self.noise = (feedback & 0x4000) ^ (self.noise >> 1);
        }
    }

    // ------------------------------------------------------------ voices

    fn v1(&mut self, v: usize) {
        self.t_dir_addr = (self.t_dir as usize * 0x100 + self.t_srcn as usize * 4) & 0xFFFF;
        self.t_srcn = self.regs[v * 16 + V_SRCN];
    }
    fn v2(&mut self, ram: &[u8; 0x10000], v: usize) {
        // Sample pointer: start while keying on, loop point otherwise.
        let entry = if self.voices[v].kon_delay != 0 { self.t_dir_addr } else { self.t_dir_addr + 2 };
        self.t_brr_next_addr = read16(ram, entry);
        self.t_adsr0 = self.regs[v * 16 + V_ADSR1];
        // Pitch, read over two clocks.
        self.t_pitch = self.regs[v * 16 + V_PITCHL] as i32;
    }
    fn v3a(&mut self, v: usize) {
        self.t_pitch += (self.regs[v * 16 + V_PITCHH] as i32 & 0x3F) << 8;
    }
    fn v3b(&mut self, ram: &[u8; 0x10000], v: usize) {
        let voice = &self.voices[v];
        self.t_brr_byte = ram[(voice.brr_addr.wrapping_add(voice.brr_offset)) as usize];
        self.t_brr_header = ram[voice.brr_addr as usize];
    }
    fn v3(&mut self, ram: &[u8; 0x10000], v: usize) {
        self.v3a(v);
        self.v3b(ram, v);
        self.v3c(ram, v);
    }
    fn v3c(&mut self, _ram: &[u8; 0x10000], v: usize) {
        let bit = 1u8 << v;
        let base = v * 16;
        if self.pitch_scale != 65536 {
            self.t_pitch = ((self.t_pitch as i64 * self.pitch_scale as i64) >> 16).min(0x3FFF) as i32;
        }
        // Pitch modulation from the previous voice's output.
        if self.t_pmon & bit != 0 {
            self.t_pitch += ((self.t_output >> 5) * self.t_pitch) >> 10;
        }
        if self.voices[v].kon_delay != 0 {
            let voice = &mut self.voices[v];
            // Get ready to start BRR decoding on the next sample.
            if voice.kon_delay == 5 {
                voice.brr_addr = self.t_brr_next_addr;
                voice.brr_offset = 1;
                voice.buf_pos = 0;
                self.t_brr_header = 0; // the header is ignored on this sample
            }
            // The envelope never runs during key-on.
            voice.env = 0;
            voice.hidden_env = 0;
            // BRR decoding waits until the last three samples.
            voice.kon_delay -= 1;
            voice.interp_pos = if voice.kon_delay & 3 != 0 { 0x4000 } else { 0 };
            // Pitch is never added during key-on.
            self.t_pitch = 0;
        }

        {
            let voice = &mut self.voices[v];
            if self.options.disable_envelope && voice.env_mode != EnvMode::Release && voice.kon_delay == 0 {
                voice.env = 0x7FF;
            }
        }
        // With a zero envelope the output is zero whatever the sample holds.
        let env = self.voices[v].env;
        let output = if self.fast || env == 0 {
            0
        } else if self.t_non & bit != 0 {
            (self.noise * 2) as i16 as i32
        } else {
            self.interpolate(&self.voices[v])
        };
        let voice = &mut self.voices[v];
        self.t_output = ((output * env) >> 11) & !1;
        voice.out = self.t_output;
        voice.t_envx_out = (voice.env >> 4) as u8;

        // Immediate silence at the end of a sample or on soft reset.
        if self.regs[R_FLG] & 0x80 != 0 || (self.t_brr_header & 3) == 1 {
            voice.env_mode = EnvMode::Release;
            voice.env = 0;
        }

        if self.every_other_sample {
            if self.t_koff & bit != 0 {
                if self.record_events && voice.env_mode != EnvMode::Release {
                    self.events.push(DspEvent::KeyOff { voice: v as u8, sample: self.sample_index });
                }
                voice.env_mode = EnvMode::Release;
            }
            if self.kon & bit != 0 {
                voice.kon_delay = 5;
                voice.env_mode = EnvMode::Attack;
                voice.key_on_serial = voice.key_on_serial.wrapping_add(1);
                if self.record_events {
                    let pitch = (self.regs[base + V_PITCHL] as u16) | ((self.regs[base + V_PITCHH] as u16 & 0x3F) << 8);
                    let srcn = self.regs[base + V_SRCN];
                    self.events.push(DspEvent::KeyOn { voice: v as u8, sample: self.sample_index, srcn, pitch });
                }
            }
        }

        // Envelope for the next sample.
        if self.voices[v].kon_delay == 0 {
            self.run_envelope(v);
        }
    }
    fn v4(&mut self, ram: &[u8; 0x10000], v: usize) {
        self.t_looped = 0;
        if self.voices[v].interp_pos >= 0x4000 {
            self.decode_brr(ram, v);
            let voice = &mut self.voices[v];
            voice.brr_offset += 2;
            if voice.brr_offset >= BRR_BLOCK {
                // Start the next block, or the loop point after the last one.
                voice.brr_addr = voice.brr_addr.wrapping_add(BRR_BLOCK);
                if self.t_brr_header & 1 != 0 {
                    voice.brr_addr = self.t_brr_next_addr;
                    self.t_looped = 1 << v;
                }
                voice.brr_offset = 1;
            }
        }
        let voice = &mut self.voices[v];
        // Apply pitch, without getting too far ahead under pitch modulation.
        voice.interp_pos = ((voice.interp_pos & 0x3FFF) + self.t_pitch).min(0x7FFF);
        self.voice_output(v, 0);
    }
    fn v5(&mut self, v: usize) {
        self.voice_output(v, 1);
        // ENDX, OUTX and ENVX won't update if written 1-2 clocks earlier.
        let mut endx = self.regs[R_ENDX] | self.t_looped;
        if self.voices[v].kon_delay == 5 {
            endx &= !(1 << v);
        }
        self.endx_buf = endx;
    }
    fn v6(&mut self, _v: usize) {
        self.outx_buf = (self.t_output >> 8) as u8;
    }
    fn v7(&mut self, v: usize) {
        self.regs[R_ENDX] = self.endx_buf;
        self.envx_buf = self.voices[v].t_envx_out;
    }
    fn v8(&mut self, v: usize) {
        self.regs[v * 16 + V_OUTX] = self.outx_buf;
    }
    fn v9(&mut self, v: usize) {
        self.regs[v * 16 + V_ENVX] = self.envx_buf;
    }

    fn voice_output(&mut self, v: usize, ch: usize) {
        let bit = 1u8 << v;
        if self.fast || self.t_output == 0 || self.mute_mask & bit != 0 {
            return;
        }
        let base = v * 16;
        let mut vol = self.regs[base + V_VOLL + ch] as i8 as i32;
        if self.options.disable_surround {
            let other = self.regs[base + V_VOLL + (ch ^ 1)] as i8 as i32;
            if (vol ^ other) < 0 {
                vol = vol.abs();
            }
        }
        let mut amp = (self.t_output * vol) >> 7;
        let gain = self.gains[v][ch];
        if gain != 1.0 {
            amp = (amp as f32 * gain) as i32;
        }
        self.t_main_out[ch] = clamp16(self.t_main_out[ch] + amp);
        if self.t_eon & bit != 0 {
            self.t_echo_out[ch] = clamp16(self.t_echo_out[ch] + amp);
        }
    }

    fn run_envelope(&mut self, v: usize) {
        let base = v * 16;
        let voice = &mut self.voices[v];
        let mut env = voice.env;
        if voice.env_mode == EnvMode::Release {
            env -= 8;
            if env < 0 {
                env = 0;
            }
            voice.env = env;
            return;
        }
        let rate;
        let mut env_data = self.regs[base + V_ADSR2] as i32;
        let adsr0 = self.t_adsr0 as i32;
        if adsr0 & 0x80 != 0 {
            if voice.env_mode == EnvMode::Decay || voice.env_mode == EnvMode::Sustain {
                env -= 1;
                env -= env >> 8;
                rate = if voice.env_mode == EnvMode::Decay { ((adsr0 >> 3) & 0x0E) + 0x10 } else { env_data & 0x1F };
            } else {
                let r = (adsr0 & 0x0F) * 2 + 1;
                env += if r < 31 { 0x20 } else { 0x400 };
                rate = r;
            }
        } else {
            env_data = self.regs[base + V_GAIN] as i32;
            let mode = env_data >> 5;
            if mode < 4 {
                // Direct.
                env = env_data * 0x10;
                rate = 31;
            } else {
                rate = env_data & 0x1F;
                if mode == 4 {
                    env -= 0x20;
                } else if mode < 6 {
                    env -= 1;
                    env -= env >> 8;
                } else {
                    env += 0x20;
                    if mode > 6 && (voice.hidden_env as u32) >= 0x600 {
                        env += 0x8 - 0x20; // two-slope linear increase
                    }
                }
            }
        }
        // Sustain level.
        if (env >> 8) == (env_data >> 5) && voice.env_mode == EnvMode::Decay {
            voice.env_mode = EnvMode::Sustain;
        }
        voice.hidden_env = env;
        // The unsigned cast also catches a linear decrease going negative.
        if (env as u32) > 0x7FF {
            env = if env < 0 { 0 } else { 0x7FF };
            if voice.env_mode == EnvMode::Attack {
                voice.env_mode = EnvMode::Decay;
            }
        }
        if (self.counter as u32 + COUNTER_OFFSETS[rate as usize]).is_multiple_of(COUNTER_RATES[rate as usize]) {
            self.voices[v].env = env;
        }
    }

    fn decode_brr(&mut self, ram: &[u8; 0x10000], v: usize) {
        let voice = &mut self.voices[v];
        // The four nybbles in 0xABCD order.
        let mut nybbles = (self.t_brr_byte as i32) << 8 | ram[(voice.brr_addr.wrapping_add(voice.brr_offset).wrapping_add(1)) as usize] as i32;
        let header = self.t_brr_header as i32;
        let pos = voice.buf_pos;
        voice.buf_pos += 4;
        if voice.buf_pos >= BRR_BUF {
            voice.buf_pos = 0;
        }
        let shift = header >> 4;
        let filter = header & 0x0C;
        for p in pos..pos + 4 {
            let mut s = (nybbles as i16 as i32) >> 12;
            nybbles <<= 4;
            s = (s << shift) >> 1;
            if shift >= 0xD {
                s = (s >> 25) << 11; // s < 0 ? -0x800 : 0
            }
            let p1 = voice.buf[p + BRR_BUF - 1];
            let p2 = voice.buf[p + BRR_BUF - 2] >> 1;
            if filter >= 8 {
                s += p1;
                s -= p2;
                if filter == 8 {
                    s += p2 >> 4;
                    s += (p1 * -3) >> 6;
                } else {
                    s += (p1 * -13) >> 7;
                    s += (p2 * 3) >> 4;
                }
            } else if filter != 0 {
                s += p1 >> 1;
                s += (-p1) >> 5;
            }
            s = clamp16(s);
            s = (s * 2) as i16 as i32;
            voice.buf[p + BRR_BUF] = s;
            voice.buf[p] = s;
        }
    }

    /// Decoded sample `k` places from the oldest one the Gaussian filter uses
    /// (`k` = 0..=3 are its four taps), kept within the decoded window.
    #[inline]
    fn tap(v: &Voice, k: i32) -> i32 {
        let step = v.interp_pos >> 12;
        // Oldest decoded sample is at -step from the first tap, newest at 11 - step.
        let k = k.clamp(-step, BRR_BUF as i32 - 1 - step);
        v.buf[((v.buf_pos as i32 + step + k).rem_euclid(BRR_BUF as i32)) as usize]
    }

    fn interpolate(&self, v: &Voice) -> i32 {
        let frac = v.interp_pos & 0xFFF;
        match self.interpolation {
            Interpolation::Gaussian => {
                let i = (v.interp_pos >> 12) as usize + v.buf_pos;
                let off = ((v.interp_pos >> 4) & 0xFF) as usize;
                let mut out = (GAUSS[255 - off] as i32 * v.buf[i]) >> 11;
                out += (GAUSS[511 - off] as i32 * v.buf[i + 1]) >> 11;
                out += (GAUSS[256 + off] as i32 * v.buf[i + 2]) >> 11;
                out = out as i16 as i32;
                out += (GAUSS[off] as i32 * v.buf[i + 3]) >> 11;
                clamp16(out) & !1
            }
            Interpolation::Linear => {
                let (a, b) = (Self::tap(v, 1), Self::tap(v, 2));
                clamp16(a + (((b - a) * frac) >> 12)) & !1
            }
            Interpolation::Cubic => {
                let p: [f32; 4] = [0, 1, 2, 3].map(|k| Self::tap(v, k) as f32);
                let t = frac as f32 / 4096.0;
                let a = -0.5 * p[0] + 1.5 * p[1] - 1.5 * p[2] + 0.5 * p[3];
                let b = p[0] - 2.5 * p[1] + 2.0 * p[2] - 0.5 * p[3];
                let c = -0.5 * p[0] + 0.5 * p[2];
                let out = ((a * t + b) * t + c) * t + p[1];
                clamp16(out as i32) & !1
            }
            Interpolation::Sinc => {
                let row = &sinc_table()[(frac >> 4) as usize];
                let mut acc = 0f32;
                for (j, w) in row.iter().enumerate() {
                    acc += *w * Self::tap(v, j as i32 - 2) as f32;
                }
                clamp16(acc as i32) & !1
            }
        }
    }

    // ------------------------------------------------------------ echo

    #[inline]
    fn fir(&self, i: usize, ch: usize) -> i32 {
        let coef = if self.options.disable_fir {
            if i == 7 {
                127
            } else {
                0
            }
        } else {
            self.regs[R_FIR + i * 0x10] as i8 as i32
        };
        (self.echo_hist[self.echo_hist_pos + i + 1][ch] * coef) >> 6
    }

    fn echo_read(&mut self, ram: &[u8; 0x10000], ch: usize) {
        let s = read16(ram, self.t_echo_ptr + ch * 2) as i16 as i32;
        let p = self.echo_hist_pos;
        self.echo_hist[p][ch] = s >> 1;
        self.echo_hist[p + 8][ch] = s >> 1;
    }

    fn echo_22(&mut self, ram: &[u8; 0x10000]) {
        self.echo_hist_pos += 1;
        if self.echo_hist_pos >= 8 {
            self.echo_hist_pos = 0;
        }
        self.t_echo_ptr = (self.t_esa as usize * 0x100 + self.echo_offset) & 0xFFFF;
        if self.fast {
            return;
        }
        self.echo_read(ram, 0);
        self.t_echo_in = [self.fir(0, 0), self.fir(0, 1)];
    }
    fn echo_23(&mut self, ram: &[u8; 0x10000]) {
        if self.fast {
            return;
        }
        for ch in 0..2 {
            self.t_echo_in[ch] += self.fir(1, ch) + self.fir(2, ch);
        }
        self.echo_read(ram, 1);
    }
    fn echo_24(&mut self) {
        if self.fast {
            return;
        }
        for ch in 0..2 {
            self.t_echo_in[ch] += self.fir(3, ch) + self.fir(4, ch) + self.fir(5, ch);
        }
    }
    fn echo_25(&mut self) {
        if self.fast {
            // No echo input: the feedback, and so the echo buffer, stays silent.
            self.t_echo_in = [0, 0];
            return;
        }
        for ch in 0..2 {
            let mut s = (self.t_echo_in[ch] + self.fir(6, ch)) as i16 as i32;
            s += self.fir(7, ch) as i16 as i32;
            self.t_echo_in[ch] = clamp16(s) & !1;
        }
    }
    fn echo_output(&self, ch: usize) -> i32 {
        let main = if self.options.disable_main {
            0
        } else {
            ((self.t_main_out[ch] * self.regs[R_MVOLL + ch * 0x10] as i8 as i32) >> 7) as i16 as i32
        };
        let echo = if self.options.disable_echo {
            0
        } else {
            ((self.t_echo_in[ch] * self.regs[R_EVOLL + ch * 0x10] as i8 as i32) >> 7) as i16 as i32
        };
        clamp16(main + echo)
    }
    fn echo_26(&mut self) {
        // Left output volume; kept for the next clock to output both together.
        self.t_main_out[0] = self.echo_output(0);
        // Echo feedback.
        let efb = self.regs[R_EFB] as i8 as i32;
        for ch in 0..2 {
            let s = self.t_echo_out[ch] + (((self.t_echo_in[ch] * efb) >> 7) as i16 as i32);
            self.t_echo_out[ch] = clamp16(s) & !1;
        }
    }
    fn echo_27(&mut self) {
        let (mut l, mut r) = (self.t_main_out[0], self.echo_output(1));
        self.t_main_out = [0, 0];
        if self.regs[R_FLG] & 0x40 != 0 || self.fast {
            l = 0;
            r = 0;
        }
        self.output = (l as i16, r as i16);
        self.has_output = true;
        self.sample_index += 1;
    }
    fn echo_28(&mut self) {
        self.t_echo_enabled = self.regs[R_FLG];
    }
    fn echo_write(&mut self, ram: &mut [u8; 0x10000], ch: usize) {
        if self.t_echo_enabled & 0x20 == 0 {
            let b = (self.t_echo_out[ch] as i16).to_le_bytes();
            let a = self.t_echo_ptr + ch * 2;
            ram[a & 0xFFFF] = b[0];
            ram[(a + 1) & 0xFFFF] = b[1];
        }
        self.t_echo_out[ch] = 0;
    }
    fn echo_29(&mut self, ram: &mut [u8; 0x10000]) {
        self.t_esa = self.regs[R_ESA];
        if self.echo_offset == 0 {
            self.echo_length = (self.regs[R_EDL] as usize & 0x0F) * 0x800;
        }
        self.echo_offset += 4;
        if self.echo_offset >= self.echo_length {
            self.echo_offset = 0;
        }
        self.echo_write(ram, 0);
        self.t_echo_enabled = self.regs[R_FLG];
    }
    fn echo_30(&mut self, ram: &mut [u8; 0x10000]) {
        self.echo_write(ram, 1);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A looping square-ish BRR sample at $1000, directory at $0200, voice 0 keyed on.
    fn setup() -> (Dsp, Box<[u8; 0x10000]>) {
        let mut ram = Box::new([0u8; 0x10000]);
        ram[0x0200..0x0204].copy_from_slice(&[0x00, 0x10, 0x00, 0x10]);
        ram[0x1000] = 0xB3; // shift 11, filter 0, loop + end
        for (i, b) in ram[0x1001..0x1009].iter_mut().enumerate() {
            *b = if i < 4 { 0x77 } else { 0x99 };
        }
        let mut regs = [0u8; 128];
        regs[V_VOLL] = 0x7F;
        regs[V_VOLR] = 0x40;
        regs[V_PITCHH] = 0x10;
        regs[V_ADSR1] = 0x8F; // ADSR, fastest attack
        regs[V_ADSR2] = 0xE0;
        regs[R_MVOLL] = 0x7F;
        regs[R_MVOLR] = 0x7F;
        regs[R_DIR] = 0x02;
        regs[R_FLG] = 0x20; // echo writes off
        let mut dsp = Dsp::new();
        dsp.load(&regs);
        dsp.write(R_KON as u8, 0x01);
        (dsp, ram)
    }

    #[test]
    fn clocks_can_be_run_in_any_split() {
        let (mut a, mut ram_a) = setup();
        let (mut b, mut ram_b) = setup();
        let mut split = [1u32, 7, 3, 21, 32, 5, 27, 2, 30];
        for i in 0..400 {
            let x = a.run_sample(&mut ram_a);
            let mut left = CLOCKS_PER_SAMPLE;
            let mut y = None;
            while left > 0 {
                let n = split[i % split.len()].min(left);
                split.rotate_left(1);
                b.run(&mut ram_b, n);
                left -= n;
                y = b.take_output().or(y);
            }
            assert_eq!(Some(x), y, "sample {i}");
            assert_eq!(a.regs, b.regs, "sample {i}");
        }
        assert!(a.voice_info(0).env > 0, "the voice should be sounding");
    }

    #[test]
    fn key_on_reaches_output_after_the_chip_delay() {
        let (mut dsp, mut ram) = setup();
        let out: Vec<_> = (0..12).map(|_| dsp.run_sample(&mut ram)).collect();
        // KON is read every other sample, then 5 samples of setup and the
        // envelope start: the first samples are silent, later ones are not.
        assert!(out[..4].iter().all(|&s| s == (0, 0)), "{out:?}");
        assert!(out.iter().any(|&s| s != (0, 0)), "{out:?}");
        assert_eq!(dsp.voice_info(0).key_on_serial, 1);
        assert_eq!(dsp.read(R_KON as u8), 0x01, "writing KON does not clear the register");
    }

    #[test]
    fn writing_endx_clears_it() {
        let (mut dsp, mut ram) = setup();
        for _ in 0..200 {
            dsp.run_sample(&mut ram);
        }
        assert_eq!(dsp.read(R_ENDX as u8) & 1, 1, "the one-block sample has looped");
        dsp.write(R_ENDX as u8, 0xFF);
        assert_eq!(dsp.read(R_ENDX as u8), 0);
    }

    #[test]
    fn muted_voice_keeps_running() {
        let (mut a, mut ram_a) = setup();
        let (mut b, mut ram_b) = setup();
        b.mute_mask = 0x01;
        for _ in 0..300 {
            a.run_sample(&mut ram_a);
            assert_eq!(b.run_sample(&mut ram_b), (0, 0));
        }
        assert_eq!(a.regs[V_ENVX], b.regs[V_ENVX]);
        assert_eq!(a.regs[R_ENDX], b.regs[R_ENDX]);
        assert_ne!(a.regs[V_OUTX], 0);
    }
}
