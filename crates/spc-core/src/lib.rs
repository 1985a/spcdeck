//! # spc-core
//!
//! Emulation of the SNES sound module (Sony SPC700 CPU + S-DSP) for playing
//! `.spc` snapshot files. Written from hardware documentation; the Gaussian
//! interpolation table is the hardware ROM content.
//!
//! ```no_run
//! use spc_core::{Apu, SpcFile};
//! let data = std::fs::read("song.spc").unwrap();
//! let spc = SpcFile::parse(&data).unwrap();
//! let mut apu = Apu::from_spc(&spc);
//! let mut buf = vec![0i16; 2 * 32000];
//! apu.render(&mut buf); // one second of 32 kHz stereo audio
//! ```

pub mod apu;
pub mod brr;
pub mod demo;
pub mod dsp;
pub mod spc_file;
pub mod tables;

pub use apu::{Apu, Cpu, SAMPLE_RATE};
pub use dsp::{Dsp, DspEvent, DspOptions, Interpolation, VoiceInfo};
pub use spc_file::{CpuRegs, SpcError, SpcFile, Tags};
pub mod script700;
