//! Bounded Script700 interpreter for port-driven SPC files. No external includes,
//! native code or host I/O. Time is quantised to one DSP sample (64 script clocks).
use spcdeck_i18n::{tr, trf};
use std::{collections::BTreeMap, sync::Arc};

#[derive(Clone, Copy, Debug)]
enum Value {
    Literal(u32),
    Work(usize),
    In(usize),
    Out(usize),
    Ram(usize, usize),
    Elapsed,
}
#[derive(Clone, Copy, Debug)]
enum Op {
    Wait(Value),
    Access(u8),
    Set(Value, Value, u8),
    Compare(Value, Value),
    Jump(u32, u8),
    Return,
    Remember(bool),
    Buffer(bool),
    Flush,
    Stop,
}
#[derive(Clone, Debug)]
pub struct Program {
    pub text: String,
    ops: Vec<Op>,
    labels: BTreeMap<u32, usize>,
}
#[derive(Clone)]
pub struct Machine {
    prog: Arc<Program>,
    pc: usize,
    work: [u32; 8],
    cmp: [u32; 2],
    wait_until: u64,
    wait_access: u8,
    access: u8,
    sync: bool,
    waiting_since: u64,
    remember: bool,
    returns: Vec<usize>,
    pending: Option<[u8; 4]>,
}
fn num(s: &str) -> Result<u32, String> {
    let s = s.trim_start_matches('#');
    let r = if let Some(x) = s.strip_prefix("0x").or_else(|| s.strip_prefix('$')) {
        u32::from_str_radix(x, 16)
    } else {
        s.parse::<i64>().map(|v| v as u32)
    };
    r.map_err(|_| trf!("Número Script700 no válido · {s}", s))
}
fn value(s: &str, dest: bool, imm: bool) -> Result<Value, String> {
    use Value::*;
    if s == "#?" {
        return Ok(Elapsed);
    }
    if s.starts_with('#') {
        return Ok(Literal(num(s)?));
    }
    for (prefix, bytes) in [("rb", 1), ("rw", 2), ("rd", 4)] {
        if let Some(x) = s.strip_prefix(prefix) {
            return Ok(Ram(num(x)? as usize & 65535, bytes));
        }
    }
    if let Some(x) = s.strip_prefix('w') {
        return Ok(Work(num(x)? as usize & 7));
    }
    if let Some(x) = s.strip_prefix('i') {
        return Ok(In(num(x)? as usize & 3));
    }
    if let Some(x) = s.strip_prefix('o') {
        return Ok(Out(num(x)? as usize & 3));
    }
    let n = num(s)?;
    Ok(if imm {
        Literal(n)
    } else if dest {
        In(n as usize & 3)
    } else {
        Out(n as usize & 3)
    })
}
impl Program {
    pub fn parse(text: String) -> Result<Arc<Self>, String> {
        let mut ops = Vec::new();
        let mut labels = BTreeMap::new();
        let mut end = false;
        for (i, line) in text.lines().enumerate() {
            let s = line.trim_start_matches('\u{feff}').split(';').next().unwrap().to_ascii_lowercase();
            let mut v = s.split_whitespace().collect::<Vec<_>>();
            if v.is_empty() {
                continue;
            }
            if v[0] == "e" || v[0] == "::" {
                end = true;
                continue;
            }
            let err = || trf!("Script700 · instrucción no admitida en línea {}", i + 1);
            if end {
                return Err(err());
            }
            if let Some(l) = v[0].strip_prefix(':') {
                labels.insert(num(l)?, ops.len());
                v.remove(0);
            }
            use Op::*;
            let src = |x: &str| value(x, false, false);
            let op = match v.as_slice() {
                [] | ["nop"] => continue,
                ["q"] => Stop,
                ["w", x] => Wait(value(x, false, true)?),
                [op @ ("wi" | "wo"), x] => Access(1 << ((num(x)? & 3) + if *op == "wo" { 4 } else { 0 })),
                ["c", a, b] => Compare(src(a)?, src(b)?),
                [op @ ("m" | "a" | "s" | "u" | "d"), a, b] => Set(src(a)?, value(b, true, false)?, op.as_bytes()[0]),
                [k, n] if k.starts_with('b') => {
                    let cond =
                        ["bra", "beq", "bne", "bge", "ble", "bgt", "blt", "bcc", "blo", "bhi", "bcs"].iter().position(|x| x == k).ok_or_else(err)?;
                    Jump(num(n)?, cond as u8)
                }
                ["r"] => Return,
                ["r0"] => Remember(false),
                ["r1"] => Remember(true),
                ["f0"] => Buffer(true),
                ["f1"] => Buffer(false),
                ["f"] => Flush,
                _ => return Err(err()),
            };
            ops.push(op);
        }
        if ops.iter().any(|op| matches!(op,Op::Jump(n,_) if !labels.contains_key(n))) {
            return Err(tr("Script700 · destino desconocido").into());
        }
        Ok(Arc::new(Self { text, ops, labels }))
    }
}
impl Machine {
    pub fn new(prog: Arc<Program>) -> Self {
        Self {
            prog,
            pc: 0,
            work: [0; 8],
            cmp: [0; 2],
            wait_until: 0,
            wait_access: 0,
            access: 0,
            sync: false,
            waiting_since: 0,
            remember: true,
            returns: Vec::with_capacity(63),
            pending: None,
        }
    }
    pub(crate) fn port(&mut self, index: u8) {
        self.access |= 1 << index;
    }
    pub(crate) fn tick(&mut self, clock: u64, input: &mut [u8; 4], output: &[u8; 4], ram: &mut [u8; 65536]) {
        if clock < self.wait_until {
            return;
        }
        if self.wait_access != 0 || self.sync {
            if (self.sync && input[0] != output[0]) || (self.wait_access != 0 && self.access & self.wait_access == 0) {
                return;
            }
            self.cmp[0] = clock.saturating_sub(self.waiting_since) as u32;
            self.wait_access = 0;
            self.sync = false;
        }
        for _ in 0..2048 {
            let Some(&op) = self.prog.ops.get(self.pc) else { return };
            self.pc += 1;
            use Value::*;
            let read = |v| match v {
                Literal(n) => n,
                Work(i) => self.work[i],
                In(i) => input[i] as u32,
                Out(i) => output[i] as u32,
                Ram(i, n) => (0..n).fold(0, |a, j| a | ((ram[(i + j) & 65535] as u32) << (8 * j))),
                Elapsed => self.cmp[0],
            };
            match op {
                Op::Wait(x) => {
                    self.wait_until = clock + read(x) as u64;
                    return;
                }
                Op::Access(m) => {
                    self.access = 0;
                    self.wait_access = m;
                    self.waiting_since = clock;
                    return;
                }
                Op::Set(a, b, k) => {
                    let (x, y) = (read(a), read(b));
                    let result = match k {
                        b'a' => y.wrapping_add(x),
                        b's' => y.wrapping_sub(x),
                        b'u' => y.wrapping_mul(x),
                        b'd' => y.checked_div(x).unwrap_or(0),
                        _ => x,
                    };
                    match b {
                        Work(i) => self.work[i] = result,
                        In(i) => self.pending.as_mut().unwrap_or(input)[i] = result as u8,
                        Ram(i, n) => {
                            for j in 0..n {
                                ram[(i + j) & 65535] = (result >> (j * 8)) as u8;
                            }
                        }
                        _ => {}
                    }
                }
                Op::Compare(a, b) => self.cmp = [read(a), read(b)],
                Op::Jump(label, cond) => {
                    let [x, y] = self.cmp;
                    let (a, b) = (x as i32, y as i32);
                    if [true, x == y, x != y, a <= b, a >= b, a < b, a > b, x <= y, x >= y, x < y, x > y][cond as usize] {
                        if self.remember && self.returns.len() < 63 {
                            self.returns.push(self.pc);
                        }
                        self.pc = self.prog.labels[&label];
                    }
                }
                Op::Return => {
                    self.remember = true;
                    self.pc = self.returns.pop().unwrap_or(self.prog.ops.len());
                }
                Op::Remember(on) => self.remember = on,
                Op::Buffer(on) => self.pending = on.then_some(*input),
                Op::Flush => {
                    if let Some(p) = self.pending.take() {
                        *input = p;
                    }
                    self.sync = true;
                    self.waiting_since = clock;
                    return;
                }
                Op::Stop => break,
            }
        }
        self.pc = self.prog.ops.len();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn commands_and_timing() {
        let mut s = crate::demo::demo_spc();
        s.script = Some(Program::parse("m #4 w0\n:2 a #1 w0\nm w0 i2\nw 512\nbra 2".into()).unwrap());
        let mut a = crate::Apu::from_spc(&s);
        a.run_sample();
        assert_eq!(a.port_in[2], 5);
        for _ in 0..9 {
            a.run_sample();
        }
        assert_eq!(a.port_in[2], 6);
        assert!(Program::parse("#i other.700".into()).is_err());
    }
}
