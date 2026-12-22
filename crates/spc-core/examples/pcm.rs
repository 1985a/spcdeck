//! Short, dry stereo renders for the libgme regression check.
use spc_core::{Apu, SpcFile, SAMPLE_RATE};
use std::{
    env, fs,
    io::{self, Write},
};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut args = env::args_os().skip(1);
    let data = fs::read(args.next().ok_or("falta la ruta del SPC")?)?;
    let seconds: usize = args.next().ok_or("faltan los segundos")?.to_string_lossy().parse()?;
    if !(1..=180).contains(&seconds) {
        return Err("duración de 1 a 180 segundos".into());
    }
    let mut apu = Apu::from_spc(&SpcFile::parse(&data)?);
    let mut pcm = vec![0i16; 2 * SAMPLE_RATE as usize * seconds];
    apu.render(&mut pcm);
    let bytes: Vec<u8> = pcm.into_iter().flat_map(i16::to_le_bytes).collect();
    io::stdout().lock().write_all(&bytes)?;
    Ok(())
}
