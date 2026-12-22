//! S-DSP emulation: 8 BRR voices, ADSR/GAIN envelopes, noise, pitch modulation,
//! echo with 8-tap FIR. Sample-accurate (one call = one 32 kHz stereo frame).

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
            Interpolation::Linear => "Lineal",
            Interpolation::Cubic => "Cúbica",
            Interpolation::Gaussian => "Gaussiana",
            Interpolation::Sinc => "Sinc",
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

#[derive(Clone)]
struct Voice {
    hist: [i32; 32],
    decoded: u32,
    interp_pos: i32,
    brr_addr: u16,
    brr_offset: u16,
    kon_delay: u8,
    env_mode: EnvMode,
    env: i32,
    hidden_env: i32,
    out: i32,
    key_on_serial: u32,
}

impl Default for Voice {
    fn default() -> Self {
        Voice {
            hist: [0; 32],
            decoded: 0,
            interp_pos: 0,
            brr_addr: 0,
            brr_offset: 1,
            kon_delay: 0,
            env_mode: EnvMode::Release,
            env: 0,
            hidden_env: 0,
            out: 0,
            key_on_serial: 0,
        }
    }
}

#[derive(Clone)]
pub struct Dsp {
    pub regs: [u8; 128],
    voices: [Voice; 8],
    counter: i32,
    every_other: bool,
    kon: u8,
    new_kon: u8,
    koff: u8,
    noise: i32,
    echo_offset: usize,
    echo_length: usize,
    echo_hist: [[i32; 8]; 2],
    echo_pos: usize,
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
            counter: 0,
            every_other: true,
            kon: 0,
            new_kon: 0,
            koff: 0,
            noise: 0x4000,
            echo_offset: 0,
            echo_length: 0,
            echo_hist: [[0; 8]; 2],
            echo_pos: 0,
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
        for v in 0..8 {
            self.regs[v * 16 + V_ENVX] = 0;
            self.regs[v * 16 + V_OUTX] = 0;
        }
    }

    #[inline]
    pub fn read(&self, addr: u8) -> u8 {
        self.regs[(addr & 0x7F) as usize]
    }

    pub fn write(&mut self, addr: u8, value: u8) {
        let a = (addr & 0x7F) as usize;
        self.regs[a] = value;
        match a {
            R_KON => self.new_kon = value,
            R_ENDX => self.regs[R_ENDX] = 0,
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
        let base = (self.regs[R_DIR] as usize * 0x100 + srcn as usize * 4) & 0xFFFF;
        let rd = |a: usize| u16::from_le_bytes([ram[a & 0xFFFF], ram[(a + 1) & 0xFFFF]]);
        (rd(base), rd(base + 2))
    }

    #[inline]
    fn read_counter(&self, rate: usize) -> bool {
        (self.counter as u32 + COUNTER_OFFSETS[rate]).is_multiple_of(COUNTER_RATES[rate])
    }

    fn run_envelope(&mut self, vi: usize) {
        let base = vi * 16;
        let adsr1 = self.regs[base + V_ADSR1] as i32;
        let fire;
        {
            let v = &self.voices[vi];
            let mut env = v.env;
            if v.env_mode == EnvMode::Release {
                env -= 8;
                if env < 0 {
                    env = 0;
                }
                self.voices[vi].env = env;
                return;
            }
            let rate;
            let env_data;
            let mut mode = v.env_mode;
            if adsr1 & 0x80 != 0 {
                env_data = self.regs[base + V_ADSR2] as i32;
                if mode == EnvMode::Decay || mode == EnvMode::Sustain {
                    env -= 1;
                    env -= env >> 8;
                    rate = if mode == EnvMode::Decay { ((adsr1 >> 3) & 0x0E) + 0x10 } else { env_data & 0x1F };
                } else {
                    let r = (adsr1 & 0x0F) * 2 + 1;
                    env += if r < 31 { 0x20 } else { 0x400 };
                    rate = r;
                }
            } else {
                env_data = self.regs[base + V_GAIN] as i32;
                let gmode = env_data >> 5;
                if gmode < 4 {
                    env = env_data * 0x10;
                    rate = 31;
                } else {
                    rate = env_data & 0x1F;
                    if gmode == 4 {
                        env -= 0x20;
                    } else if gmode < 6 {
                        env -= 1;
                        env -= env >> 8;
                    } else {
                        env += 0x20;
                        if gmode > 6 && (v.hidden_env as u32) >= 0x600 {
                            env += 0x8 - 0x20;
                        }
                    }
                }
            }
            if (env >> 8) == (env_data >> 5) && mode == EnvMode::Decay {
                mode = EnvMode::Sustain;
            }
            let hidden = env;
            if (env as u32) > 0x7FF {
                env = if env < 0 { 0 } else { 0x7FF };
                if mode == EnvMode::Attack {
                    mode = EnvMode::Decay;
                }
            }
            fire = self.read_counter(rate as usize);
            let v = &mut self.voices[vi];
            v.env_mode = mode;
            v.hidden_env = hidden;
            if fire {
                v.env = env;
            }
        }
    }

    fn decode_brr(v: &mut Voice, ram: &[u8; 0x10000], header: u8) {
        let addr = v.brr_addr.wrapping_add(v.brr_offset);
        let nybbles = ((ram[addr as usize] as u16) << 8) | ram[addr.wrapping_add(1) as usize] as u16;
        let shift = (header >> 4) as u32;
        let filter = header & 0x0C;
        for i in 0..4 {
            let nyb = ((nybbles >> (12 - 4 * i)) & 0xF) as i32;
            let mut s = (nyb << 28) >> 28;
            s = (s << shift) >> 1;
            if shift >= 0xD {
                s = (s >> 25) << 11;
            }
            let p1 = v.hist[(v.decoded.wrapping_sub(1) & 31) as usize];
            let p2 = v.hist[(v.decoded.wrapping_sub(2) & 31) as usize] >> 1;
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
            v.hist[(v.decoded & 31) as usize] = s;
            v.decoded = v.decoded.wrapping_add(1);
        }
    }

    #[inline]
    fn hist_at(v: &Voice, k: i32) -> i32 {
        let idx = v.decoded as i32 - 12 + (v.interp_pos >> 12) + k;
        let idx = idx.min(v.decoded as i32 - 1);
        v.hist[(idx & 31) as usize]
    }

    fn interpolate(&self, v: &Voice) -> i32 {
        let frac = v.interp_pos & 0xFFF;
        match self.interpolation {
            Interpolation::Gaussian => {
                let off = ((v.interp_pos >> 4) & 0xFF) as usize;
                let (i0, i1, i2, i3) = (Self::hist_at(v, 0), Self::hist_at(v, 1), Self::hist_at(v, 2), Self::hist_at(v, 3));
                let mut out = (GAUSS[255 - off] as i32 * i0) >> 11;
                out += (GAUSS[511 - off] as i32 * i1) >> 11;
                out += (GAUSS[256 + off] as i32 * i2) >> 11;
                out = out as i16 as i32;
                out += (GAUSS[off] as i32 * i3) >> 11;
                clamp16(out) & !1
            }
            Interpolation::Linear => {
                let (a, b) = (Self::hist_at(v, 1), Self::hist_at(v, 2));
                clamp16(a + (((b - a) * frac) >> 12)) & !1
            }
            Interpolation::Cubic => {
                let p: [f32; 4] = [0, 1, 2, 3].map(|k| Self::hist_at(v, k) as f32);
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
                    acc += *w * Self::hist_at(v, j as i32 - 2) as f32;
                }
                clamp16(acc as i32) & !1
            }
        }
    }

    /// Generate one stereo frame. `ram` is the shared 64 KiB APU RAM (BRR data, echo buffer).
    pub fn run_sample(&mut self, ram: &mut [u8; 0x10000]) -> (i16, i16) {
        // Key on/off are polled every other sample.
        self.every_other = !self.every_other;
        if self.every_other {
            self.new_kon &= !self.kon;
            self.kon = self.new_kon;
            self.koff = self.regs[R_KOFF];
        }
        self.counter -= 1;
        if self.counter < 0 {
            self.counter = COUNTER_RANGE - 1;
        }
        let flg = self.regs[R_FLG];
        if !self.read_counter((flg & 0x1F) as usize) {
            // (read_counter returns true when the rate fires)
        } else {
            let feedback = (self.noise << 13) ^ (self.noise << 14);
            self.noise = (feedback & 0x4000) ^ (self.noise >> 1);
        }

        let pmon = if self.options.disable_pmod { 0 } else { self.regs[R_PMON] };
        let non = if self.options.disable_noise { 0 } else { self.regs[R_NON] };
        let eon = self.regs[R_EON];
        let mut main = [0i32; 2];
        let mut echo_mix = [0i32; 2];
        let mut prev_out = 0i32;
        let mut endx = self.regs[R_ENDX];

        for vi in 0..8 {
            let bit = 1u8 << vi;
            let base = vi * 16;
            let mut pitch = (self.regs[base + V_PITCHL] as i32) | ((self.regs[base + V_PITCHH] as i32 & 0x3F) << 8);
            if self.pitch_scale != 65536 {
                pitch = ((pitch as i64 * self.pitch_scale as i64) >> 16).min(0x3FFF) as i32;
            }
            if pmon & bit != 0 && vi > 0 {
                pitch += ((prev_out >> 5) * pitch) >> 10;
            }
            let srcn = self.regs[base + V_SRCN];
            let mut header = {
                let v = &self.voices[vi];
                ram[v.brr_addr as usize]
            };
            if self.voices[vi].kon_delay > 0 {
                let (start, _) = self.sample_addresses(ram, srcn);
                let v = &mut self.voices[vi];
                if v.kon_delay == 5 {
                    v.brr_addr = start;
                    v.brr_offset = 1;
                    header = 0;
                    endx &= !bit;
                }
                v.env = 0;
                v.hidden_env = 0;
                v.interp_pos = 0;
                v.kon_delay -= 1;
                if v.kon_delay & 3 != 0 {
                    v.interp_pos = 0x4000;
                }
                pitch = 0;
            }

            // A silent envelope makes the output zero whatever the sample says.
            let silent = self.fast || (self.voices[vi].env == 0 && !self.options.disable_envelope);
            let mut output = if silent { 0 } else { self.interpolate(&self.voices[vi]) };
            if non & bit != 0 && !silent {
                output = (self.noise * 2) as i16 as i32;
            }
            // ENVX shows the envelope this sample was played with: the chip takes
            // it before the end-of-sample silence and the update for the next one.
            let envx;
            {
                let v = &mut self.voices[vi];
                if self.options.disable_envelope && v.env_mode != EnvMode::Release && v.kon_delay == 0 {
                    v.env = 0x7FF;
                }
                envx = (v.env >> 4) as u8;
                v.out = ((output * v.env) >> 11) & !1;
                if flg & 0x80 != 0 || (header & 3) == 1 {
                    v.env_mode = EnvMode::Release;
                    v.env = 0;
                }
            }
            if self.every_other {
                if self.koff & bit != 0 && self.voices[vi].env_mode != EnvMode::Release {
                    self.voices[vi].env_mode = EnvMode::Release;
                    if self.record_events {
                        self.events.push(DspEvent::KeyOff { voice: vi as u8, sample: self.sample_index });
                    }
                }
                if self.kon & bit != 0 {
                    let v = &mut self.voices[vi];
                    v.kon_delay = 5;
                    v.env_mode = EnvMode::Attack;
                    v.key_on_serial = v.key_on_serial.wrapping_add(1);
                    endx &= !bit;
                    if self.record_events {
                        let p = (self.regs[base + V_PITCHL] as u16) | ((self.regs[base + V_PITCHH] as u16 & 0x3F) << 8);
                        self.events.push(DspEvent::KeyOn { voice: vi as u8, sample: self.sample_index, srcn, pitch: p });
                    }
                }
            }
            if self.voices[vi].kon_delay == 0 {
                self.run_envelope(vi);
            }

            // Decode the next four BRR samples when the read position needs them.
            if self.voices[vi].interp_pos >= 0x4000 {
                let (_, loop_addr) = self.sample_addresses(ram, srcn);
                let v = &mut self.voices[vi];
                Self::decode_brr(v, ram, header);
                v.brr_offset += 2;
                if v.brr_offset >= 9 {
                    v.brr_addr = v.brr_addr.wrapping_add(9);
                    if header & 1 != 0 {
                        v.brr_addr = loop_addr;
                        endx |= bit;
                    }
                    v.brr_offset = 1;
                }
            }
            let v = &mut self.voices[vi];
            v.interp_pos = ((v.interp_pos & 0x3FFF) + pitch).min(0x7FFF);

            let out = v.out;
            prev_out = out;
            self.regs[base + V_ENVX] = envx;
            self.regs[base + V_OUTX] = (out >> 8) as u8;

            if self.mute_mask & bit == 0 && !self.fast {
                let mut vl = self.regs[base + V_VOLL] as i8 as i32;
                let mut vr = self.regs[base + V_VOLR] as i8 as i32;
                if self.options.disable_surround && (vl ^ vr) < 0 {
                    vl = vl.abs();
                    vr = vr.abs();
                }
                for (ch, vol) in [vl, vr].into_iter().enumerate() {
                    let amp = (((out * vol) >> 7) as f32 * self.gains[vi][ch]) as i32;
                    main[ch] = clamp16(main[ch] + amp);
                    if eon & bit != 0 {
                        echo_mix[ch] = clamp16(echo_mix[ch] + amp);
                    }
                }
            }
        }
        self.regs[R_ENDX] = endx;

        if self.fast {
            // Keep the echo pointer and its RAM writes, without the filter.
            if flg & 0x20 == 0 {
                let addr = (self.regs[R_ESA] as usize * 0x100 + self.echo_offset) & 0xFFFF;
                for k in 0..4 {
                    ram[(addr + k) & 0xFFFF] = 0;
                }
            }
            if self.echo_offset == 0 {
                self.echo_length = (self.regs[R_EDL] as usize & 0x0F) * 0x800;
            }
            self.echo_offset += 4;
            if self.echo_offset >= self.echo_length {
                self.echo_offset = 0;
            }
            self.sample_index += 1;
            return (0, 0);
        }

        // Echo: read the delayed sample, run the FIR, mix, feed back.
        let esa = self.regs[R_ESA] as usize * 0x100;
        let addr = (esa + self.echo_offset) & 0xFFFF;
        self.echo_pos = (self.echo_pos + 1) & 7;
        for ch in 0..2 {
            let a = (addr + ch * 2) & 0xFFFF;
            let s = i16::from_le_bytes([ram[a], ram[(a + 1) & 0xFFFF]]) as i32;
            self.echo_hist[ch][self.echo_pos] = s >> 1;
        }
        let mut fir_out = [0i32; 2];
        for ch in 0..2 {
            let h = &self.echo_hist[ch];
            let coef = |i: usize| -> i32 {
                if self.options.disable_fir {
                    if i == 7 {
                        127
                    } else {
                        0
                    }
                } else {
                    self.regs[0x0F + i * 0x10] as i8 as i32
                }
            };
            let tap = |i: usize| (h[(self.echo_pos + 1 + i) & 7] * coef(i)) >> 6;
            let mut s = 0;
            for i in 0..7 {
                s += tap(i);
            }
            s = s as i16 as i32;
            s += tap(7) as i16 as i32;
            fir_out[ch] = clamp16(s) & !1;
        }
        let mvol = [self.regs[R_MVOLL] as i8 as i32, self.regs[R_MVOLR] as i8 as i32];
        let evol = [self.regs[R_EVOLL] as i8 as i32, self.regs[R_EVOLR] as i8 as i32];
        let efb = self.regs[R_EFB] as i8 as i32;
        let mut out = [0i32; 2];
        for ch in 0..2 {
            let mut o = (main[ch] * mvol[ch]) >> 7;
            if !self.options.disable_echo {
                o += (fir_out[ch] * evol[ch]) >> 7;
            }
            out[ch] = if flg & 0x40 != 0 { 0 } else { clamp16(o) };
        }
        if flg & 0x20 == 0 {
            for ch in 0..2 {
                let e = clamp16(echo_mix[ch] + (((fir_out[ch] * efb) >> 7) as i16 as i32)) & !1;
                let a = (addr + ch * 2) & 0xFFFF;
                let b = (e as i16).to_le_bytes();
                ram[a] = b[0];
                ram[(a + 1) & 0xFFFF] = b[1];
            }
        }
        if self.echo_offset == 0 {
            self.echo_length = (self.regs[R_EDL] as usize & 0x0F) * 0x800;
        }
        self.echo_offset += 4;
        if self.echo_offset >= self.echo_length {
            self.echo_offset = 0;
        }

        self.sample_index += 1;
        (out[0] as i16, out[1] as i16)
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
}
