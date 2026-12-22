//! Rough emulation speed check: cargo run --release -p spc-core --example speed
fn main() {
    let spc = spc_core::demo::demo_spc();
    let mut apu = spc_core::Apu::from_spc(&spc);
    let n = 32000 * 120;
    let t = std::time::Instant::now();
    let mut acc = 0i64;
    for _ in 0..n {
        let (l, _) = apu.run_sample();
        acc += l as i64;
    }
    let secs = t.elapsed().as_secs_f64();
    println!("120 s de audio en {:.3} s → {:.0}× tiempo real ({acc})", secs, 120.0 / secs);
    // DSP alone (CPU halted after the song is running).
    apu.cpu.halted = true;
    let t = std::time::Instant::now();
    for _ in 0..n { apu.run_sample(); }
    let d = t.elapsed().as_secs_f64();
    let mut dsp = apu.dsp.clone();
    let mut ram = apu.ram.clone();
    let t = std::time::Instant::now();
    for _ in 0..n { dsp.run_sample(&mut ram); }
    println!("con CPU detenida: {:.3} s · solo DSP: {:.3} s", d, t.elapsed().as_secs_f64());
}

#[allow(dead_code)]
fn split() {}
