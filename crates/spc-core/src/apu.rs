//! The whole sound module: SPC700 CPU, 64 KiB RAM, timers, I/O ports and the S-DSP.

use crate::dsp::Dsp;
use crate::spc_file::SpcFile;
use crate::tables::{opcode_cycles, IPL_ROM};

const FLAG_N: u8 = 0x80;
const FLAG_V: u8 = 0x40;
const FLAG_P: u8 = 0x20;
const FLAG_B: u8 = 0x10;
const FLAG_H: u8 = 0x08;
const FLAG_I: u8 = 0x04;
const FLAG_Z: u8 = 0x02;
const FLAG_C: u8 = 0x01;

/// CPU cycles (1.024 MHz) per DSP sample (32 kHz).
pub const CYCLES_PER_SAMPLE: f64 = 32.0;
pub const SAMPLE_RATE: u32 = 32000;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Cpu {
    pub pc: u16,
    pub a: u8,
    pub x: u8,
    pub y: u8,
    pub sp: u8,
    pub psw: u8,
    /// SLEEP or STOP executed.
    pub halted: bool,
}

#[derive(Clone, Copy, Debug, Default)]
struct Timer {
    enabled: bool,
    target: u8,
    stage: u8,
    counter: u8,
    acc: u32,
}

#[derive(Clone)]
pub struct Apu {
    sequence: Option<crate::spc_file::Cursor>,
    script: Option<crate::script700::Machine>,
    pub ram: Box<[u8; 0x10000]>,
    pub cpu: Cpu,
    pub dsp: Dsp,
    timers: [Timer; 3],
    /// Cycles not yet applied to the timers. Negative while an instruction runs
    /// after a register access already advanced them to the cycle of that access.
    timer_pending: i32,
    /// Opcode being executed and number of data accesses it has made so far,
    /// to place each timer register access on its own bus cycle.
    bus: Option<(u8, u8)>,
    control: u8,
    dsp_addr: u8,
    test: u8,
    /// Values the SNES CPU would have written to ports $2140-$2143.
    pub port_in: [u8; 4],
    /// Values the sound CPU wrote to $F4-$F7.
    pub port_out: [u8; 4],
    ipl_enabled: bool,
    cycle_budget: f64,
    /// CPU cycle at which the current sample period began on the DSP's clock,
    /// and DSP clocks already run in it.
    sample_origin: f64,
    dsp_ran: u32,
    /// Total CPU cycles executed.
    pub cycles: u64,
    /// Song tempo factor: scales CPU speed (and thus the music driver) without changing DSP pitch.
    pub tempo: f64,
    /// Debugger: stop when PC reaches this address.
    pub breakpoint: Option<u16>,
    pub break_hit: bool,
    /// Debugger: DSP registers forced to a value after every write.
    pub dsp_cheats: Vec<(u8, u8)>,
    /// When set, every RAM address the CPU reads or writes is marked.
    pub touched: Option<Box<[bool]>>,
    #[cfg(test)]
    bus_log: Vec<char>,
}

impl Apu {
    pub fn new() -> Self {
        Apu {
            ram: Box::new([0; 0x10000]),
            cpu: Cpu::default(),
            dsp: Dsp::new(),
            timers: [Timer::default(); 3],
            timer_pending: 0,
            bus: None,
            control: 0,
            dsp_addr: 0,
            test: 0x0A,
            sequence: None,
            script: None,
            port_in: [0; 4],
            port_out: [0; 4],
            ipl_enabled: false,
            cycle_budget: 0.0,
            sample_origin: 0.0,
            dsp_ran: 0,
            cycles: 0,
            tempo: 1.0,
            breakpoint: None,
            break_hit: false,
            dsp_cheats: Vec::new(),
            touched: None,
            #[cfg(test)]
            bus_log: Vec::new(),
        }
    }

    /// Build an APU from an SPC snapshot.
    pub fn from_spc(spc: &SpcFile) -> Self {
        let mut apu = Apu::new();
        apu.load(spc);
        apu
    }

    pub fn load(&mut self, spc: &SpcFile) {
        self.sequence = spc.sequence.clone().map(|data| crate::spc_file::Cursor { data, index: 0, offset: 0 });
        self.script = spc.script.clone().map(crate::script700::Machine::new);
        self.ram.copy_from_slice(&spc.ram[..]);
        let r = &spc.regs;
        self.cpu = Cpu { pc: r.pc, a: r.a, x: r.x, y: r.y, sp: r.sp, psw: r.psw, halted: self.sequence.is_some() };
        let regs = &spc.ram[0xF0..0x100];
        self.test = regs[0];
        self.control = regs[1];
        self.dsp_addr = regs[2];
        self.port_in.copy_from_slice(&regs[4..8]);
        self.port_out = [0; 4];
        // A snapshot does not record the phase of the timer dividers. The first
        // tick comes one cycle after loading, as in blargg's snes_spc (libgme),
        // so that timing races in the music drivers resolve the same way.
        for i in 0..3 {
            let prescaler = if i == 2 { 16 } else { 128 };
            let (enabled, target, counter) = (self.control & (1 << i) != 0, regs[0xA + i], regs[0xD + i] & 0x0F);
            self.timers[i] = Timer { enabled, target, stage: 0, counter, acc: prescaler - 1 };
        }
        self.timer_pending = 0;
        self.ipl_enabled = self.control & 0x80 != 0;
        if self.ipl_enabled {
            // The RAM image holds the ROM bytes there; the real RAM underneath was saved separately.
            self.ram[0xFFC0..].copy_from_slice(&spc.extra_ram);
        }
        self.dsp.load(&spc.dsp);
        self.dsp.clear_echo(&mut self.ram);
        self.cycle_budget = 0.0;
        self.sample_origin = 0.0;
        self.dsp_ran = 0;
        self.cycles = 0;
        self.break_hit = false;
    }

    /// Save the current state as an SPC snapshot (like dumping from an emulator).
    pub fn to_spc(&mut self, tags: crate::spc_file::Tags) -> crate::spc_file::SpcFile {
        self.flush_timers();
        let mut ram = self.ram.clone();
        let mut extra = [0u8; 64];
        extra.copy_from_slice(&self.ram[0xFFC0..]);
        if self.ipl_enabled {
            ram[0xFFC0..].copy_from_slice(&IPL_ROM);
        }
        ram[0xF0] = self.test;
        ram[0xF1] = self.control;
        ram[0xF2] = self.dsp_addr;
        ram[0xF3] = self.dsp.read(self.dsp_addr);
        ram[0xF4..0xF8].copy_from_slice(&self.port_in);
        for i in 0..3 {
            ram[0xFA + i] = self.timers[i].target;
            ram[0xFD + i] = self.timers[i].counter;
        }
        let c = self.cpu;
        crate::spc_file::SpcFile {
            regs: crate::spc_file::CpuRegs { pc: c.pc, a: c.a, x: c.x, y: c.y, psw: c.psw, sp: c.sp },
            ram,
            dsp: self.dsp.regs,
            extra_ram: extra,
            tags,
            sequence: None,
            script: None,
            has_id666: true,
        }
    }

    // ---------------------------------------------------------------- bus

    #[inline]
    pub fn read(&mut self, addr: u16) -> u8 {
        self.count_access();
        #[cfg(test)]
        if self.bus.is_some() {
            self.bus_log.push('R');
        }
        if let Some(t) = self.touched.as_mut() {
            t[addr as usize] = true;
        }
        match addr {
            0x00F0..=0x00FF => self.read_reg(addr),
            0xFFC0..=0xFFFF if self.ipl_enabled => IPL_ROM[(addr - 0xFFC0) as usize],
            _ => self.ram[addr as usize],
        }
    }

    /// Read without side effects (for debuggers and displays).
    pub fn peek(&self, addr: u16) -> u8 {
        match addr {
            0x00F2 => self.dsp_addr,
            0x00F3 => self.dsp.read(self.dsp_addr),
            0x00F4..=0x00F7 => self.port_in[(addr - 0xF4) as usize],
            0x00FD..=0x00FF => self.timers[(addr - 0xFD) as usize].counter,
            0x00F0 | 0x00F1 | 0x00FA..=0x00FC => 0,
            0xFFC0..=0xFFFF if self.ipl_enabled => IPL_ROM[(addr - 0xFFC0) as usize],
            _ => self.ram[addr as usize],
        }
    }

    fn read_reg(&mut self, addr: u16) -> u8 {
        match addr & 0x0F {
            0x2 => self.dsp_addr,
            0x3 => {
                self.sync_dsp();
                self.dsp.read(self.dsp_addr)
            }
            0x4..=0x7 => {
                if let Some(s) = &mut self.script {
                    s.port((addr & 3) as u8);
                }
                self.port_in[(addr & 3) as usize]
            }
            0x8 | 0x9 => self.ram[addr as usize],
            0xD..=0xF => {
                self.sync_timers();
                let t = &mut self.timers[(addr - 0xFD) as usize];
                let v = t.counter;
                t.counter = 0;
                v
            }
            _ => 0,
        }
    }

    #[inline]
    pub fn write(&mut self, addr: u16, value: u8) {
        self.count_access();
        #[cfg(test)]
        if self.bus.is_some() {
            self.bus_log.push('W');
        }
        if let Some(t) = self.touched.as_mut() {
            t[addr as usize] = true;
        }
        // The DSP reads sample data and the echo buffer from RAM: bring it up to
        // this bus cycle first, so it sees the byte change exactly when the chip would.
        self.sync_dsp();
        self.ram[addr as usize] = value;
        if (0x00F0..=0x00FF).contains(&addr) {
            self.write_reg(addr, value);
        }
    }

    fn write_reg(&mut self, addr: u16, v: u8) {
        if matches!(addr & 0x0F, 0x1 | 0xA..=0xF) {
            self.sync_timers();
        }
        match addr & 0x0F {
            0x0 => self.test = v,
            0x1 => {
                for i in 0..3 {
                    let en = v & (1 << i) != 0;
                    if en && !self.timers[i].enabled {
                        self.timers[i].stage = 0;
                        self.timers[i].counter = 0;
                    }
                    self.timers[i].enabled = en;
                }
                if v & 0x10 != 0 {
                    self.port_in[0] = 0;
                    self.port_in[1] = 0;
                }
                if v & 0x20 != 0 {
                    self.port_in[2] = 0;
                    self.port_in[3] = 0;
                }
                self.ipl_enabled = v & 0x80 != 0;
                self.control = v;
            }
            0x2 => self.dsp_addr = v,
            0x3 => {
                self.sync_dsp();
                if self.dsp_addr < 0x80 {
                    self.dsp.write(self.dsp_addr, v);
                    for &(r, val) in &self.dsp_cheats {
                        if r & 0x7F == self.dsp_addr {
                            self.dsp.write(r, val);
                        }
                    }
                }
            }
            0x4..=0x7 => {
                if let Some(s) = &mut self.script {
                    s.port((addr & 3) as u8 + 4);
                }
                self.port_out[(addr & 3) as usize] = v
            }
            0xA..=0xC => self.timers[(addr - 0xFA) as usize].target = v,
            // Writing a counter register clears it.
            0xD..=0xF => self.timers[(addr - 0xFD) as usize].counter = 0,
            _ => {}
        }
    }

    /// Timers only matter when the program touches them, so elapsed cycles are
    /// accumulated and applied in one go on access.
    #[inline]
    fn tick_timers(&mut self, cycles: u32) {
        self.timer_pending += cycles as i32;
    }

    #[inline]
    fn count_access(&mut self) {
        if let Some((_, n)) = self.bus.as_mut() {
            *n = n.wrapping_add(1);
        }
    }

    /// Bring the timers up to the bus cycle of the register access in progress.
    /// Outside an instruction (debuggers, loading) that is simply the present.
    fn sync_timers(&mut self) {
        if let Some((op, n)) = self.bus {
            // `n` already counts this access.
            let ahead = access_cycle(op, n.wrapping_sub(1)) as i32;
            self.timer_pending += ahead;
            self.flush_timers();
            self.timer_pending = -ahead;
        } else {
            self.flush_timers();
        }
    }

    fn flush_timers(&mut self) {
        let cycles = std::mem::take(&mut self.timer_pending);
        if cycles <= 0 {
            self.timer_pending = cycles;
            return;
        }
        let cycles = cycles as u32;
        for (i, t) in self.timers.iter_mut().enumerate() {
            let prescaler = if i == 2 { 16 } else { 128 };
            t.acc += cycles;
            let mut ticks = t.acc / prescaler;
            t.acc %= prescaler;
            if !t.enabled || ticks == 0 {
                continue;
            }
            // The 8-bit stage counts up (wrapping at 256) and fires on reaching the
            // target (0 = 256), then restarts from 0.
            let period = if t.target == 0 { 256 } else { t.target as u32 };
            let stage = t.stage as u32;
            let first = if stage < period { period - stage } else { 256 - stage + period };
            if ticks < first {
                t.stage = ((stage + ticks) & 0xFF) as u8;
                continue;
            }
            ticks -= first;
            let fires = 1 + ticks / period;
            t.counter = ((t.counter as u32 + fires) & 0x0F) as u8;
            t.stage = (ticks % period) as u8;
        }
    }

    // ---------------------------------------------------------------- run

    /// Run the CPU for one sample period and produce one stereo frame.
    pub fn run_sample(&mut self) -> (i16, i16) {
        if let Some(seq) = &mut self.sequence {
            seq.tick(self.cycles / 32, &mut self.dsp);
        }
        if let Some(s) = &mut self.script {
            s.tick(self.cycles * 2, &mut self.port_in, &self.port_out, &mut self.ram);
        }
        // Unspent budget means the CPU is behind: the period began that much later.
        // The DSP may already be into this sample (single steps from the debugger).
        self.dsp_ran = self.dsp.phase();
        self.sample_origin = self.cycles as f64 + self.cycle_budget - self.dsp_ran as f64 * self.tempo;
        self.cycle_budget += CYCLES_PER_SAMPLE * self.tempo;
        loop {
            if let Some(bp) = self.breakpoint {
                if self.cpu.pc == bp && !self.break_hit && !self.cpu.halted {
                    self.break_hit = true;
                }
            }
            if self.break_hit {
                self.cycle_budget = 0.0;
                break;
            }
            if self.cpu.halted {
                // Nothing runs but the timers: spend the whole budget at once.
                let c = (self.cycle_budget / 2.0).floor() as u32 * 2;
                self.cycles += c as u64;
                self.tick_timers(c);
                self.cycle_budget -= c as f64;
                break;
            }
            // Only start an instruction that fits in this sample period; the rest
            // of the budget carries over to the next sample.
            let need = opcode_cycles(self.peek(self.cpu.pc));
            if self.cycle_budget < need as f64 {
                break;
            }
            let c = self.step();
            self.cycle_budget -= c as f64;
        }
        self.dsp.run(&mut self.ram, crate::dsp::CLOCKS_PER_SAMPLE - self.dsp_ran);
        self.dsp_ran = crate::dsp::CLOCKS_PER_SAMPLE;
        self.dsp.take_output().unwrap_or_default()
    }

    /// Run the DSP up to the bus cycle of the CPU access in progress, so the
    /// register is read or written on the right clock of the sample.
    fn sync_dsp(&mut self) {
        let mut now = self.cycles as f64;
        if let Some((op, n)) = self.bus {
            now += access_cycle(op, n.wrapping_sub(1)) as f64;
        }
        let clocks = ((now - self.sample_origin) / self.tempo).floor();
        let target = clocks.clamp(0.0, crate::dsp::CLOCKS_PER_SAMPLE as f64) as u32;
        if target > self.dsp_ran {
            self.dsp.run(&mut self.ram, target - self.dsp_ran);
            self.dsp_ran = target;
        }
    }

    /// Fill `out` with interleaved stereo frames.
    pub fn render(&mut self, out: &mut [i16]) {
        for frame in out.chunks_exact_mut(2) {
            let (l, r) = self.run_sample();
            frame[0] = l;
            frame[1] = r;
        }
    }

    /// Run without keeping the audio (seeking).
    pub fn skip_samples(&mut self, n: u64) {
        for _ in 0..n {
            self.run_sample();
        }
    }

    // ---------------------------------------------------------------- CPU helpers

    #[inline]
    fn flag(&self, f: u8) -> bool {
        self.cpu.psw & f != 0
    }
    #[inline]
    fn set_flag(&mut self, f: u8, on: bool) {
        if on {
            self.cpu.psw |= f
        } else {
            self.cpu.psw &= !f
        }
    }
    #[inline]
    fn set_nz(&mut self, v: u8) {
        self.set_flag(FLAG_N, v & 0x80 != 0);
        self.set_flag(FLAG_Z, v == 0);
    }
    #[inline]
    fn set_nz16(&mut self, v: u16) {
        self.set_flag(FLAG_N, v & 0x8000 != 0);
        self.set_flag(FLAG_Z, v == 0);
    }
    #[inline]
    fn fetch(&mut self) -> u8 {
        let bus = self.bus.take();
        let v = self.read(self.cpu.pc);
        self.bus = bus;
        self.cpu.pc = self.cpu.pc.wrapping_add(1);
        v
    }
    #[inline]
    fn fetch16(&mut self) -> u16 {
        let lo = self.fetch() as u16;
        let hi = self.fetch() as u16;
        lo | (hi << 8)
    }
    #[inline]
    fn dp(&self, a: u8) -> u16 {
        if self.cpu.psw & FLAG_P != 0 {
            0x100 | a as u16
        } else {
            a as u16
        }
    }
    #[inline]
    fn read_dp(&mut self, a: u8) -> u8 {
        let ad = self.dp(a);
        self.read(ad)
    }
    #[inline]
    fn write_dp(&mut self, a: u8, v: u8) {
        let ad = self.dp(a);
        self.write(ad, v)
    }
    fn read16_dp(&mut self, a: u8) -> u16 {
        let lo = self.read_dp(a) as u16;
        let hi = self.read_dp(a.wrapping_add(1)) as u16;
        lo | (hi << 8)
    }
    fn read16(&mut self, a: u16) -> u16 {
        let lo = self.read(a) as u16;
        let hi = self.read(a.wrapping_add(1)) as u16;
        lo | (hi << 8)
    }
    fn push(&mut self, v: u8) {
        let a = 0x100 | self.cpu.sp as u16;
        self.write(a, v);
        self.cpu.sp = self.cpu.sp.wrapping_sub(1);
    }
    fn pop(&mut self) -> u8 {
        self.cpu.sp = self.cpu.sp.wrapping_add(1);
        let a = 0x100 | self.cpu.sp as u16;
        self.read(a)
    }
    fn push16(&mut self, v: u16) {
        self.push((v >> 8) as u8);
        self.push(v as u8);
    }
    fn pop16(&mut self) -> u16 {
        let lo = self.pop() as u16;
        let hi = self.pop() as u16;
        lo | (hi << 8)
    }
    fn ya(&self) -> u16 {
        ((self.cpu.y as u16) << 8) | self.cpu.a as u16
    }
    fn set_ya(&mut self, v: u16) {
        self.cpu.a = v as u8;
        self.cpu.y = (v >> 8) as u8;
    }

    // ALU
    fn adc(&mut self, a: u8, b: u8) -> u8 {
        let c = self.flag(FLAG_C) as u16;
        let r = a as u16 + b as u16 + c;
        let r8 = r as u8;
        self.set_flag(FLAG_V, (!(a ^ b) & (a ^ r8) & 0x80) != 0);
        self.set_flag(FLAG_H, ((a ^ b ^ r8) & 0x10) != 0);
        self.set_flag(FLAG_C, r > 0xFF);
        self.set_nz(r8);
        r8
    }
    fn sbc(&mut self, a: u8, b: u8) -> u8 {
        self.adc(a, !b)
    }
    fn cmp(&mut self, a: u8, b: u8) {
        let r = (a as i16) - (b as i16);
        self.set_flag(FLAG_C, r >= 0);
        self.set_nz(r as u8);
    }
    fn alu(&mut self, op: u8, a: u8, b: u8) -> Option<u8> {
        match op {
            0 => {
                let r = a | b;
                self.set_nz(r);
                Some(r)
            }
            1 => {
                let r = a & b;
                self.set_nz(r);
                Some(r)
            }
            2 => {
                let r = a ^ b;
                self.set_nz(r);
                Some(r)
            }
            3 => {
                self.cmp(a, b);
                None
            }
            4 => Some(self.adc(a, b)),
            _ => Some(self.sbc(a, b)),
        }
    }
    fn asl(&mut self, v: u8) -> u8 {
        self.set_flag(FLAG_C, v & 0x80 != 0);
        let r = v << 1;
        self.set_nz(r);
        r
    }
    fn rol(&mut self, v: u8) -> u8 {
        let c = self.flag(FLAG_C) as u8;
        self.set_flag(FLAG_C, v & 0x80 != 0);
        let r = (v << 1) | c;
        self.set_nz(r);
        r
    }
    fn lsr(&mut self, v: u8) -> u8 {
        self.set_flag(FLAG_C, v & 1 != 0);
        let r = v >> 1;
        self.set_nz(r);
        r
    }
    fn ror(&mut self, v: u8) -> u8 {
        let c = (self.flag(FLAG_C) as u8) << 7;
        self.set_flag(FLAG_C, v & 1 != 0);
        let r = (v >> 1) | c;
        self.set_nz(r);
        r
    }
    fn inc(&mut self, v: u8) -> u8 {
        let r = v.wrapping_add(1);
        self.set_nz(r);
        r
    }
    fn dec(&mut self, v: u8) -> u8 {
        let r = v.wrapping_sub(1);
        self.set_nz(r);
        r
    }
    fn branch(&mut self, cond: bool) -> u32 {
        let rel = self.fetch() as i8;
        if cond {
            self.cpu.pc = self.cpu.pc.wrapping_add(rel as i16 as u16);
            4
        } else {
            2
        }
    }
    /// Decode a `m.b` operand: 13-bit address and 3-bit bit index.
    fn membit(&mut self) -> (u16, u8) {
        let w = self.fetch16();
        (w & 0x1FFF, (w >> 13) as u8)
    }

    /// Effective address for the A-register ALU/MOV addressing column of `op`.
    /// Returns (address, extra cycles over the base of the column).
    fn ea_for(&mut self, low: u8) -> u16 {
        match low {
            0x04 => {
                let d = self.fetch();
                self.dp(d)
            }
            0x14 => {
                let d = self.fetch().wrapping_add(self.cpu.x);
                self.dp(d)
            }
            0x05 => self.fetch16(),
            0x15 => self.fetch16().wrapping_add(self.cpu.x as u16),
            0x06 => self.dp(self.cpu.x),
            0x16 => self.fetch16().wrapping_add(self.cpu.y as u16),
            0x07 => {
                let d = self.fetch().wrapping_add(self.cpu.x);
                self.read16_dp(d)
            }
            0x17 => {
                let d = self.fetch();
                self.read16_dp(d).wrapping_add(self.cpu.y as u16)
            }
            _ => unreachable!(),
        }
    }

    /// Execute one instruction; returns the cycles it took.
    pub fn step(&mut self) -> u32 {
        if self.cpu.halted {
            self.cycles += 2;
            self.tick_timers(2);
            return 2;
        }
        let op = self.fetch();
        self.bus = Some((op, 0));
        let c = self.exec(op);
        self.bus = None;
        self.cycles += c as u64;
        self.tick_timers(c);
        c
    }

    fn exec(&mut self, op: u8) -> u32 {
        let lo = op & 0x0F;
        // The OR/AND/EOR/CMP/ADC/SBC block ($00-$BF, columns 4-9).
        if op < 0xC0 && (4..=9).contains(&lo) {
            let alu_op = op >> 5;
            let col = op & 0x1F;
            return match col {
                0x04 | 0x14 | 0x05 | 0x15 | 0x06 | 0x16 | 0x07 | 0x17 => {
                    let ea = self.ea_for(col);
                    let b = self.read(ea);
                    if let Some(r) = self.alu(alu_op, self.cpu.a, b) {
                        self.cpu.a = r;
                    }
                    match col {
                        0x04 | 0x06 => 3,
                        0x14 | 0x05 => 4,
                        0x15 | 0x16 => 5,
                        _ => 6,
                    }
                }
                0x08 => {
                    let b = self.fetch();
                    if let Some(r) = self.alu(alu_op, self.cpu.a, b) {
                        self.cpu.a = r;
                    }
                    2
                }
                0x18 => {
                    // dp,#imm
                    let imm = self.fetch();
                    let d = self.fetch();
                    let a = self.read_dp(d);
                    if let Some(r) = self.alu(alu_op, a, imm) {
                        self.write_dp(d, r);
                    }
                    5
                }
                0x09 => {
                    // dd,ds
                    let s = self.fetch();
                    let b = self.read_dp(s);
                    let d = self.fetch();
                    let a = self.read_dp(d);
                    if let Some(r) = self.alu(alu_op, a, b) {
                        self.write_dp(d, r);
                        6
                    } else {
                        6
                    }
                }
                0x19 => {
                    // (X),(Y)
                    let b = self.read_dp(self.cpu.y);
                    let a = self.read_dp(self.cpu.x);
                    if let Some(r) = self.alu(alu_op, a, b) {
                        self.write_dp(self.cpu.x, r);
                    }
                    5
                }
                _ => unreachable!(),
            };
        }

        match op {
            // --- column 0: flags and branches
            0x00 => 2,
            0x10 => self.branch(!self.flag(FLAG_N)),
            0x20 => {
                self.set_flag(FLAG_P, false);
                2
            }
            0x30 => self.branch(self.flag(FLAG_N)),
            0x40 => {
                self.set_flag(FLAG_P, true);
                2
            }
            0x50 => self.branch(!self.flag(FLAG_V)),
            0x60 => {
                self.set_flag(FLAG_C, false);
                2
            }
            0x70 => self.branch(self.flag(FLAG_V)),
            0x80 => {
                self.set_flag(FLAG_C, true);
                2
            }
            0x90 => self.branch(!self.flag(FLAG_C)),
            0xA0 => {
                self.set_flag(FLAG_I, true);
                3
            }
            0xB0 => self.branch(self.flag(FLAG_C)),
            0xC0 => {
                self.set_flag(FLAG_I, false);
                3
            }
            0xD0 => self.branch(!self.flag(FLAG_Z)),
            0xE0 => {
                self.set_flag(FLAG_V, false);
                self.set_flag(FLAG_H, false);
                2
            }
            0xF0 => self.branch(self.flag(FLAG_Z)),

            // --- column 1: TCALL n
            _ if lo == 0x01 => {
                let n = (op >> 4) as u16;
                let pc = self.cpu.pc;
                self.push16(pc);
                self.cpu.pc = self.read16(0xFFDE - n * 2);
                8
            }
            // --- column 2: SET1 / CLR1 dp.bit
            _ if lo == 0x02 => {
                let d = self.fetch();
                let bit = 1u8 << (op >> 5);
                let v = self.read_dp(d);
                let r = if op & 0x10 == 0 { v | bit } else { v & !bit };
                self.write_dp(d, r);
                4
            }
            // --- column 3: BBS / BBC dp.bit,rel
            _ if lo == 0x03 => {
                let d = self.fetch();
                let v = self.read_dp(d);
                let set = v & (1 << (op >> 5)) != 0;
                let cond = if op & 0x10 == 0 { set } else { !set };
                self.branch(cond) + 3
            }

            // --- MOV A <- / -> memory (rows C/D/E/F, columns 4-7)
            0xC4 | 0xD4 | 0xC5 | 0xD5 | 0xC6 | 0xD6 | 0xC7 | 0xD7 => {
                let ea = self.ea_for(op & 0x1F);
                self.read(ea); // dummy read before write
                self.write(ea, self.cpu.a);
                match op {
                    0xC4 | 0xC6 => 4,
                    0xD4 | 0xC5 => 5,
                    0xD5 | 0xD6 => 6,
                    _ => 7,
                }
            }
            0xE4 | 0xF4 | 0xE5 | 0xF5 | 0xE6 | 0xF6 | 0xE7 | 0xF7 => {
                let ea = self.ea_for(op & 0x1F);
                let v = self.read(ea);
                self.cpu.a = v;
                self.set_nz(v);
                match op {
                    0xE4 | 0xE6 => 3,
                    0xF4 | 0xE5 => 4,
                    0xF5 | 0xF6 => 5,
                    _ => 6,
                }
            }

            // --- column 8 (rows C-F)
            0xC8 => {
                let b = self.fetch();
                self.cmp(self.cpu.x, b);
                2
            }
            0xD8 => {
                let d = self.fetch();
                self.read_dp(d);
                self.write_dp(d, self.cpu.x);
                4
            }
            0xE8 => {
                let v = self.fetch();
                self.cpu.a = v;
                self.set_nz(v);
                2
            }
            0xF8 => {
                let d = self.fetch();
                let v = self.read_dp(d);
                self.cpu.x = v;
                self.set_nz(v);
                3
            }
            // --- column 9 (rows C-F)
            0xC9 => {
                let a = self.fetch16();
                self.read(a);
                self.write(a, self.cpu.x);
                5
            }
            0xD9 => {
                let d = self.fetch().wrapping_add(self.cpu.y);
                self.read_dp(d);
                self.write_dp(d, self.cpu.x);
                5
            }
            0xE9 => {
                let a = self.fetch16();
                let v = self.read(a);
                self.cpu.x = v;
                self.set_nz(v);
                4
            }
            0xF9 => {
                let d = self.fetch().wrapping_add(self.cpu.y);
                let v = self.read_dp(d);
                self.cpu.x = v;
                self.set_nz(v);
                4
            }

            // --- column A
            0x0A | 0x2A | 0x4A | 0x6A | 0x8A | 0xAA => {
                let (a, b) = self.membit();
                let bit = (self.read(a) >> b) & 1 != 0;
                let c = self.flag(FLAG_C);
                let (r, cyc) = match op {
                    0x0A => (c | bit, 5),
                    0x2A => (c | !bit, 5),
                    0x4A => (c & bit, 4),
                    0x6A => (c & !bit, 4),
                    0x8A => (c ^ bit, 5),
                    _ => (bit, 4),
                };
                self.set_flag(FLAG_C, r);
                cyc
            }
            0xCA => {
                let (a, b) = self.membit();
                let v = self.read(a);
                let r = if self.flag(FLAG_C) { v | (1 << b) } else { v & !(1 << b) };
                self.write(a, r);
                6
            }
            0xEA => {
                let (a, b) = self.membit();
                let v = self.read(a);
                self.write(a, v ^ (1 << b));
                5
            }
            0x1A | 0x3A => {
                // Bus order of the chip: low byte read and written, then the high byte.
                let d = self.fetch();
                let lo = self.read_dp(d) as u16;
                let lo = if op == 0x1A { lo.wrapping_sub(1) } else { lo + 1 };
                self.write_dp(d, lo as u8);
                let hi = self.read_dp(d.wrapping_add(1)) as u16;
                let r = (hi << 8).wrapping_add(lo & 0xFF00).wrapping_add(lo & 0xFF);
                self.write_dp(d.wrapping_add(1), (r >> 8) as u8);
                self.set_nz16(r);
                6
            }
            0x5A => {
                let d = self.fetch();
                let w = self.read16_dp(d);
                let ya = self.ya();
                let r = ya.wrapping_sub(w);
                self.set_flag(FLAG_C, ya >= w);
                self.set_nz16(r);
                4
            }
            0x7A => {
                let d = self.fetch();
                let w = self.read16_dp(d);
                let ya = self.ya();
                let r32 = ya as u32 + w as u32;
                let r = r32 as u16;
                self.set_flag(FLAG_C, r32 > 0xFFFF);
                self.set_flag(FLAG_V, (!(ya ^ w) & (ya ^ r) & 0x8000) != 0);
                self.set_flag(FLAG_H, ((ya ^ w ^ r) & 0x1000) != 0);
                self.set_nz16(r);
                self.set_ya(r);
                5
            }
            0x9A => {
                let d = self.fetch();
                let w = self.read16_dp(d);
                let ya = self.ya();
                let r = ya.wrapping_sub(w);
                self.set_flag(FLAG_C, ya >= w);
                self.set_flag(FLAG_V, ((ya ^ w) & (ya ^ r) & 0x8000) != 0);
                self.set_flag(FLAG_H, ((ya ^ w ^ r) & 0x1000) == 0);
                self.set_nz16(r);
                self.set_ya(r);
                5
            }
            0xBA => {
                let d = self.fetch();
                let w = self.read16_dp(d);
                self.set_ya(w);
                self.set_nz16(w);
                5
            }
            0xDA => {
                let d = self.fetch();
                self.read_dp(d);
                self.write_dp(d, self.cpu.a);
                self.write_dp(d.wrapping_add(1), self.cpu.y);
                5
            }
            0xFA => {
                let s = self.fetch();
                let v = self.read_dp(s);
                let d = self.fetch();
                self.write_dp(d, v);
                5
            }

            // --- column B: shifts / inc / dec on dp, dp+X; MOV Y
            0x0B | 0x1B | 0x2B | 0x3B | 0x4B | 0x5B | 0x6B | 0x7B | 0x8B | 0x9B | 0xAB | 0xBB => {
                let d0 = self.fetch();
                let indexed = op & 0x10 != 0;
                let d = if indexed { d0.wrapping_add(self.cpu.x) } else { d0 };
                let v = self.read_dp(d);
                let r = match op >> 5 {
                    0 => self.asl(v),
                    1 => self.rol(v),
                    2 => self.lsr(v),
                    3 => self.ror(v),
                    4 => self.dec(v),
                    _ => self.inc(v),
                };
                self.write_dp(d, r);
                if indexed {
                    5
                } else {
                    4
                }
            }
            0xCB => {
                let d = self.fetch();
                self.read_dp(d);
                self.write_dp(d, self.cpu.y);
                4
            }
            0xDB => {
                let d = self.fetch().wrapping_add(self.cpu.x);
                self.read_dp(d);
                self.write_dp(d, self.cpu.y);
                5
            }
            0xEB => {
                let d = self.fetch();
                let v = self.read_dp(d);
                self.cpu.y = v;
                self.set_nz(v);
                3
            }
            0xFB => {
                let d = self.fetch().wrapping_add(self.cpu.x);
                let v = self.read_dp(d);
                self.cpu.y = v;
                self.set_nz(v);
                4
            }

            // --- column C: shifts on !abs and A; MOV Y; INC/DEC registers
            0x0C | 0x2C | 0x4C | 0x6C | 0x8C | 0xAC => {
                let a = self.fetch16();
                let v = self.read(a);
                let r = match op >> 5 {
                    0 => self.asl(v),
                    1 => self.rol(v),
                    2 => self.lsr(v),
                    3 => self.ror(v),
                    4 => self.dec(v),
                    _ => self.inc(v),
                };
                self.write(a, r);
                5
            }
            0x1C | 0x3C | 0x5C | 0x7C | 0x9C | 0xBC => {
                let v = self.cpu.a;
                self.cpu.a = match op >> 5 {
                    0 => self.asl(v),
                    1 => self.rol(v),
                    2 => self.lsr(v),
                    3 => self.ror(v),
                    4 => self.dec(v),
                    _ => self.inc(v),
                };
                2
            }
            0xCC => {
                let a = self.fetch16();
                self.read(a);
                self.write(a, self.cpu.y);
                5
            }
            0xDC => {
                self.cpu.y = self.dec(self.cpu.y);
                2
            }
            0xEC => {
                let a = self.fetch16();
                let v = self.read(a);
                self.cpu.y = v;
                self.set_nz(v);
                4
            }
            0xFC => {
                self.cpu.y = self.inc(self.cpu.y);
                2
            }

            // --- column D: stack and register moves
            0x0D => {
                self.push(self.cpu.psw);
                4
            }
            0x2D => {
                self.push(self.cpu.a);
                4
            }
            0x4D => {
                self.push(self.cpu.x);
                4
            }
            0x6D => {
                self.push(self.cpu.y);
                4
            }
            0x1D => {
                self.cpu.x = self.dec(self.cpu.x);
                2
            }
            0x3D => {
                self.cpu.x = self.inc(self.cpu.x);
                2
            }
            0x5D => {
                self.cpu.x = self.cpu.a;
                self.set_nz(self.cpu.x);
                2
            }
            0x7D => {
                self.cpu.a = self.cpu.x;
                self.set_nz(self.cpu.a);
                2
            }
            0x8D => {
                let v = self.fetch();
                self.cpu.y = v;
                self.set_nz(v);
                2
            }
            0x9D => {
                self.cpu.x = self.cpu.sp;
                self.set_nz(self.cpu.x);
                2
            }
            0xAD => {
                let b = self.fetch();
                self.cmp(self.cpu.y, b);
                2
            }
            0xBD => {
                self.cpu.sp = self.cpu.x;
                2
            }
            0xCD => {
                let v = self.fetch();
                self.cpu.x = v;
                self.set_nz(v);
                2
            }
            0xDD => {
                self.cpu.a = self.cpu.y;
                self.set_nz(self.cpu.a);
                2
            }
            0xED => {
                let c = self.flag(FLAG_C);
                self.set_flag(FLAG_C, !c);
                3
            }
            0xFD => {
                self.cpu.y = self.cpu.a;
                self.set_nz(self.cpu.y);
                2
            }

            // --- column E
            0x0E | 0x4E => {
                let a = self.fetch16();
                let v = self.read(a);
                let t = self.cpu.a.wrapping_sub(v);
                self.set_nz(t);
                let r = if op == 0x0E { v | self.cpu.a } else { v & !self.cpu.a };
                self.write(a, r);
                6
            }
            0x1E => {
                let a = self.fetch16();
                let v = self.read(a);
                self.cmp(self.cpu.x, v);
                4
            }
            0x3E => {
                let d = self.fetch();
                let v = self.read_dp(d);
                self.cmp(self.cpu.x, v);
                3
            }
            0x5E => {
                let a = self.fetch16();
                let v = self.read(a);
                self.cmp(self.cpu.y, v);
                4
            }
            0x7E => {
                let d = self.fetch();
                let v = self.read_dp(d);
                self.cmp(self.cpu.y, v);
                3
            }
            0x2E => {
                let d = self.fetch();
                let v = self.read_dp(d);
                self.branch(self.cpu.a != v) + 3
            }
            0xDE => {
                let d = self.fetch().wrapping_add(self.cpu.x);
                let v = self.read_dp(d);
                self.branch(self.cpu.a != v) + 4
            }
            0x6E => {
                let d = self.fetch();
                let v = self.read_dp(d).wrapping_sub(1);
                self.write_dp(d, v);
                self.branch(v != 0) + 3
            }
            0xFE => {
                self.cpu.y = self.cpu.y.wrapping_sub(1);
                let y = self.cpu.y;
                self.branch(y != 0) + 2
            }
            0x8E => {
                self.cpu.psw = self.pop();
                4
            }
            0xAE => {
                self.cpu.a = self.pop();
                4
            }
            0xCE => {
                self.cpu.x = self.pop();
                4
            }
            0xEE => {
                self.cpu.y = self.pop();
                4
            }
            0x9E => {
                // DIV YA,X (with the hardware's odd overflow behaviour)
                let ya = self.ya() as u32;
                let x = self.cpu.x as u32;
                let y = self.cpu.y as u32;
                self.set_flag(FLAG_H, (y & 15) >= (x & 15));
                self.set_flag(FLAG_V, y >= x);
                if y < (x << 1) {
                    self.cpu.a = (ya / x) as u8;
                    self.cpu.y = (ya % x) as u8;
                } else {
                    self.cpu.a = (255 - (ya - (x << 9)) / (256 - x)) as u8;
                    self.cpu.y = (x + (ya - (x << 9)) % (256 - x)) as u8;
                }
                self.set_nz(self.cpu.a);
                12
            }
            0xBE => {
                // DAS
                let mut a = self.cpu.a;
                if !self.flag(FLAG_C) || a > 0x99 {
                    a = a.wrapping_sub(0x60);
                    self.set_flag(FLAG_C, false);
                }
                if !self.flag(FLAG_H) || (a & 15) > 9 {
                    a = a.wrapping_sub(6);
                }
                self.cpu.a = a;
                self.set_nz(a);
                3
            }

            // --- column F
            0x0F => {
                let pc = self.cpu.pc;
                self.push16(pc);
                self.push(self.cpu.psw);
                self.set_flag(FLAG_B, true);
                self.set_flag(FLAG_I, false);
                self.cpu.pc = self.read16(0xFFDE);
                8
            }
            0x1F => {
                let a = self.fetch16().wrapping_add(self.cpu.x as u16);
                self.cpu.pc = self.read16(a);
                6
            }
            0x2F => self.branch(true),
            0x3F => {
                let a = self.fetch16();
                let pc = self.cpu.pc;
                self.push16(pc);
                self.cpu.pc = a;
                8
            }
            0x4F => {
                let u = self.fetch();
                let pc = self.cpu.pc;
                self.push16(pc);
                self.cpu.pc = 0xFF00 | u as u16;
                6
            }
            0x5F => {
                self.cpu.pc = self.fetch16();
                3
            }
            0x6F => {
                self.cpu.pc = self.pop16();
                5
            }
            0x7F => {
                self.cpu.psw = self.pop();
                self.cpu.pc = self.pop16();
                6
            }
            0x8F => {
                let imm = self.fetch();
                let d = self.fetch();
                self.read_dp(d);
                self.write_dp(d, imm);
                5
            }
            0x9F => {
                let a = self.cpu.a;
                self.cpu.a = a.rotate_left(4);
                self.set_nz(self.cpu.a);
                5
            }
            0xAF => {
                self.write_dp(self.cpu.x, self.cpu.a);
                self.cpu.x = self.cpu.x.wrapping_add(1);
                4
            }
            0xBF => {
                let v = self.read_dp(self.cpu.x);
                self.cpu.x = self.cpu.x.wrapping_add(1);
                self.cpu.a = v;
                self.set_nz(v);
                4
            }
            0xCF => {
                let r = self.cpu.y as u16 * self.cpu.a as u16;
                self.set_ya(r);
                self.set_nz(self.cpu.y);
                9
            }
            0xDF => {
                // DAA
                let mut a = self.cpu.a;
                if self.flag(FLAG_C) || a > 0x99 {
                    a = a.wrapping_add(0x60);
                    self.set_flag(FLAG_C, true);
                }
                if self.flag(FLAG_H) || (a & 15) > 9 {
                    a = a.wrapping_add(6);
                }
                self.cpu.a = a;
                self.set_nz(a);
                3
            }
            0xEF | 0xFF => {
                // SLEEP/STOP: the CPU stops with PC still on the opcode.
                self.cpu.halted = true;
                self.cpu.pc = self.cpu.pc.wrapping_sub(1);
                3
            }
            _ => unreachable!("opcode {op:02X} not decoded"),
        }
    }
}

impl Default for Apu {
    fn default() -> Self {
        Self::new()
    }
}

/// Data accesses (reads and writes after the opcode and operand bytes) whose bus
/// cycle comes before the end of the instruction, as cycles before that end.
/// The end is the cycle count of `opcode_cycles` (conditional branches taken).
/// Any other access happens on the last cycle. Values from blargg's snes_spc,
/// whose timing was checked against hardware.
const fn access_offsets(op: u8) -> &'static [u8] {
    match op {
        // OR/AND/EOR/CMP/ADC/SBC dp,dp: source, destination, result.
        0x09 | 0x29 | 0x49 | 0x69 | 0x89 | 0xA9 => &[3, 1, 0],
        // ... (X),(Y)
        0x19 | 0x39 | 0x59 | 0x79 | 0x99 | 0xB9 => &[2, 1, 0],
        // ... dp,#imm; read-modify-write of INC/DEC/shifts and SET1/CLR1.
        0x18 | 0x38 | 0x58 | 0x78 | 0x98 | 0xB8 => &[1, 0],
        0x8B | 0xAB | 0x9B | 0xBB | 0x8C | 0xAC => &[1, 0],
        0x0B | 0x1B | 0x2B | 0x3B | 0x4B | 0x5B | 0x6B | 0x7B | 0x0C | 0x2C | 0x4C | 0x6C => &[1, 0],
        op if op & 0x0F == 0x02 => &[1, 0],
        0xBF => &[1],         // MOV A,(X)+
        0xFA => &[2, 0],      // MOV dp,dp
        0xBA | 0x7A | 0x9A => &[2, 0], // MOVW/ADDW/SUBW YA,dp
        0xDA => &[2, 1, 0],   // MOVW dp,YA: dummy read of the low byte, then both writes
        0x5A => &[1, 0],      // CMPW YA,dp
        0x1A | 0x3A => &[3, 2, 1, 0],  // DECW/INCW dp
        op if op & 0x0F == 0x03 => &[4], // BBS/BBC dp.bit
        0x2E | 0xDE => &[4],  // CBNE
        0x6E => &[4, 3],      // DBNZ dp
        0x0E | 0x4E | 0xCA => &[2, 0], // TSET1, TCLR1, MOV1 mem.bit,C
        0x0A | 0x2A | 0x8A => &[1],    // OR1/EOR1 C,mem.bit
        0xEA => &[1, 0],      // NOT1 mem.bit
        _ => &[],
    }
}

/// Cycle, from the start of the instruction, of its data access number `n`.
fn access_cycle(op: u8, n: u8) -> u32 {
    let end = opcode_cycles(op) as u32;
    end - access_offsets(op).get(n as usize).copied().unwrap_or(0) as u32
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The offsets table assumes this order of data reads and writes.
    #[test]
    fn timed_accesses_follow_the_bus_order() {
        let expected: &[(&[u8], &str)] = &[
            (&[0x09, 0x29, 0x49, 0x89, 0xA9, 0x19, 0x39, 0x59, 0x99, 0xB9], "RRW"),
            (&[0x69, 0x79, 0xBA, 0x7A, 0x9A, 0x5A], "RR"),
            (&[0x18, 0x38, 0x58, 0x98, 0xB8, 0x8B, 0xAB, 0x9B, 0xBB, 0x8C, 0xAC, 0xFA], "RW"),
            (&[0x0B, 0x1B, 0x2B, 0x3B, 0x4B, 0x5B, 0x6B, 0x7B, 0x0C, 0x2C, 0x4C, 0x6C], "RW"),
            (&[0x02, 0x12, 0x22, 0x32, 0x42, 0x52, 0x62, 0x72, 0x82, 0x92, 0xA2, 0xB2, 0xC2, 0xD2, 0xE2, 0xF2], "RW"),
            (&[0x0E, 0x4E, 0xCA, 0xEA, 0x6E], "RW"),
            (&[0x78, 0xBF, 0x2E, 0xDE, 0x0A, 0x2A, 0x8A], "R"),
            (&[0x03, 0x13, 0x23, 0x33, 0x43, 0x53, 0x63, 0x73, 0x83, 0x93, 0xA3, 0xB3, 0xC3, 0xD3, 0xE3, 0xF3], "R"),
            (&[0xDA], "RWW"),
            (&[0x1A, 0x3A], "RWRW"),
        ];
        let mut covered = 0;
        for &(ops, kinds) in expected {
            for &op in ops {
                let mut apu = Apu::new();
                apu.cpu.pc = 0x0400;
                apu.ram[0x0400] = op;
                apu.ram[0x0401] = 0x40;
                apu.ram[0x0402] = 0x41;
                apu.cpu.x = 0x42;
                apu.cpu.y = 0x43;
                apu.step();
                let log: String = apu.bus_log.iter().collect();
                assert_eq!(log, kinds, "opcode {op:02X}");
                assert!(access_offsets(op).len() >= kinds.len(), "opcode {op:02X}");
                covered += 1;
            }
        }
        let timed = (0..=255u8).filter(|&op| !access_offsets(op).is_empty()).count();
        assert_eq!(covered, timed);
    }

    #[test]
    fn incw_decw_match_16_bit_arithmetic() {
        for op in [0x1Au8, 0x3A] {
            for w in (0..=0xFFFFu32).step_by(0x55).chain([0x00FF, 0x0100, 0xFFFF, 0x0000, 0x7FFF, 0x8000]) {
                let mut apu = Apu::new();
                apu.cpu.pc = 0x0400;
                apu.ram[0x0400..0x0402].copy_from_slice(&[op, 0x40]);
                apu.ram[0x40] = w as u8;
                apu.ram[0x41] = (w >> 8) as u8;
                apu.step();
                let w = w as u16;
                let r = if op == 0x1A { w.wrapping_sub(1) } else { w.wrapping_add(1) };
                assert_eq!(u16::from_le_bytes([apu.ram[0x40], apu.ram[0x41]]), r, "{op:02X} {w:04X}");
                assert_eq!(apu.cpu.psw & FLAG_Z != 0, r == 0);
                assert_eq!(apu.cpu.psw & FLAG_N != 0, r & 0x8000 != 0);
            }
        }
    }

    /// A timer counter read on the last cycle of `MOV Y,dp` sees a tick that
    /// happens during the instruction.
    #[test]
    fn timer_read_sees_tick_within_instruction() {
        let mut apu = Apu::new();
        apu.control = 0x01;
        apu.timers[0] = Timer { enabled: true, target: 1, stage: 0, counter: 0, acc: 0 };
        // MOV Y,$FD at cycle 126: the tick at cycle 128 falls on its read.
        apu.tick_timers(126);
        apu.cpu.pc = 0x0400;
        apu.ram[0x0400..0x0402].copy_from_slice(&[0xEB, 0xFD]);
        apu.step();
        assert_eq!(apu.cpu.y, 1);
        // Same read one cycle earlier misses it.
        let mut apu2 = Apu::new();
        apu2.control = 0x01;
        apu2.timers[0] = Timer { enabled: true, target: 1, stage: 0, counter: 0, acc: 0 };
        apu2.tick_timers(124);
        apu2.cpu.pc = 0x0400;
        apu2.ram[0x0400..0x0402].copy_from_slice(&[0xEB, 0xFD]);
        apu2.step();
        assert_eq!(apu2.cpu.y, 0);
        // The cycles of the instruction are not counted twice.
        apu2.flush_timers();
        assert_eq!(apu2.timers[0].acc, 127);
    }

    #[test]
    fn dsp_runs_to_the_bus_cycle_of_each_access() {
        let mut apu = Apu::new();
        apu.cpu.pc = 0x0400;
        // NOP ×3 (6 cycles), MOV A,$F3, MOV $20,A.
        apu.ram[0x0400..0x0409].copy_from_slice(&[0x00, 0x00, 0x00, 0xE4, 0xF3, 0xC4, 0x20, 0x00, 0x00]);
        for _ in 0..3 {
            apu.step();
        }
        assert_eq!(apu.dsp.phase(), 0, "NOP doesn't touch the DSP");
        apu.step();
        assert_eq!(apu.dsp.phase(), 6 + access_cycle(0xE4, 0));
        let before = apu.cycles as u32;
        apu.step();
        assert_eq!(apu.dsp.phase(), before + access_cycle(0xC4, 0), "a RAM write brings the DSP up to date");
        // The rest of the sample still runs: exactly 32 clocks per sample.
        apu.run_sample();
        assert_eq!(apu.dsp.phase(), 0);
    }

    /// Base cycle count (branches not taken) of every opcode, cross-checked
    /// against published SPC700 timing tables.
    fn cycles_of(op: u8, taken: bool) -> u32 {
        let mut apu = Apu::new();
        apu.cpu.psw = 0;
        // Arrange flags so conditional branches go the requested way.
        let flags_for_taken: u8 = match op {
            0x10 => 0,
            0x30 => FLAG_N,
            0x50 => 0,
            0x70 => FLAG_V,
            0x90 => 0,
            0xB0 => FLAG_C,
            0xD0 => 0,
            0xF0 => FLAG_Z,
            _ => 0,
        };
        apu.cpu.psw = if taken { flags_for_taken } else { flags_for_taken ^ 0xC3 };
        apu.cpu.pc = 0x0400;
        apu.cpu.x = 1;
        apu.cpu.y = 1;
        apu.cpu.a = if taken { 1 } else { 0 };
        // operand bytes all zero → dp $00, abs $0000
        apu.ram[0x0400] = op;
        apu.ram[0x0000] = if taken { 0xFF } else { 0x01 };
        apu.ram[0x0001] = 0xFF;
        apu.step()
    }

    #[test]
    fn cycle_counts_match_reference() {
        // Reference: high nibble = even opcode, low nibble = odd opcode; branches as taken.
        const TABLE: [u8; 128] = [
            0x28, 0x47, 0x34, 0x36, 0x26, 0x54, 0x54, 0x68, 0x48, 0x47, 0x45, 0x56, 0x55, 0x65, 0x22, 0x46, //
            0x28, 0x47, 0x34, 0x36, 0x26, 0x54, 0x54, 0x74, 0x48, 0x47, 0x45, 0x56, 0x55, 0x65, 0x22, 0x38, //
            0x28, 0x47, 0x34, 0x36, 0x26, 0x44, 0x54, 0x66, 0x48, 0x47, 0x45, 0x56, 0x55, 0x45, 0x22, 0x43, //
            0x28, 0x47, 0x34, 0x36, 0x26, 0x44, 0x54, 0x75, 0x48, 0x47, 0x45, 0x56, 0x55, 0x55, 0x22, 0x36, //
            0x28, 0x47, 0x34, 0x36, 0x26, 0x54, 0x52, 0x45, 0x48, 0x47, 0x45, 0x56, 0x55, 0x55, 0x22, 0xC5, //
            0x38, 0x47, 0x34, 0x36, 0x26, 0x44, 0x52, 0x44, 0x48, 0x47, 0x45, 0x56, 0x55, 0x55, 0x22, 0x34, //
            0x38, 0x47, 0x45, 0x47, 0x25, 0x64, 0x52, 0x49, 0x48, 0x47, 0x56, 0x67, 0x45, 0x55, 0x22, 0x83, //
            0x28, 0x47, 0x34, 0x36, 0x24, 0x53, 0x43, 0x40, 0x48, 0x47, 0x45, 0x56, 0x34, 0x54, 0x22, 0x60, //
        ];
        let mut bad = Vec::new();
        for op in 0..=255u8 {
            if op == 0xEF || op == 0xFF {
                continue; // SLEEP/STOP
            }
            let b = TABLE[op as usize / 2];
            let expected = if op & 1 == 0 { b >> 4 } else { b & 0x0F } as u32;
            let got = cycles_of(op, true);
            let is_branch = (op & 0x1F) == 0x10 || (op & 0x0F) == 0x03 || matches!(op, 0x2E | 0xDE | 0x6E | 0xFE);
            if got != expected && !(is_branch && got + 2 == expected) {
                bad.push(format!("{op:02X}: got {got}, want {expected}"));
            }
        }
        assert!(bad.is_empty(), "cycle mismatches:\n{}", bad.join("\n"));
    }
}
