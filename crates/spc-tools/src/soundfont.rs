//! Sampler instruments from a song's BRR samples: a SoundFont 2 bank (.sf2)
//! and SFZ files, with root key, fine tuning, loop and an approximation of
//! the SNES envelope (ADSR or GAIN) the song uses for each sample.

use spcdeck_i18n::tr;
use std::io::{self, Write};
use std::path::Path;

/// Envelope periods in 32 kHz samples for rates 0..31 (0 = never).
const RATES: [u32; 32] =
    [0, 2048, 1536, 1280, 1024, 768, 640, 512, 384, 320, 256, 192, 160, 128, 96, 80, 64, 48, 40, 32, 24, 20, 16, 12, 10, 8, 6, 5, 4, 3, 2, 1];
const SR: f64 = 32000.0;
/// Key-off: the SNES drops the envelope by 8 every sample (2047 → 0 in 8 ms).
const RELEASE_S: f64 = 256.0 / SR;

/// A volume envelope in sampler terms.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Envelope {
    pub attack_s: f64,
    pub decay_s: f64,
    /// Level held while the key is down, 0..1 of full scale.
    pub sustain: f64,
    pub release_s: f64,
}

impl Envelope {
    /// The envelope of one SNES voice from its ADSR1, ADSR2 and GAIN registers.
    pub fn from_snes(adsr1: u8, adsr2: u8, gain: u8) -> Envelope {
        if adsr1 & 0x80 == 0 {
            return gain_envelope(gain);
        }
        let ar = (adsr1 & 0x0F) as usize;
        let attack_s = if ar == 15 { 2.0 / SR } else { 63.0 * RATES[ar * 2 + 1] as f64 / SR };
        let dr = ((adsr1 >> 4) & 7) as usize;
        let sl = (adsr2 >> 5) as i32;
        let sr = (adsr2 & 0x1F) as usize;
        // Decay: exponential steps until the top bits reach the sustain level.
        let mut env = 0x7FFi32;
        let mut decay_steps = 0u32;
        while env >> 8 != sl && env > 0 {
            env -= ((env - 1) >> 8) + 1;
            decay_steps += 1;
        }
        let decay_time = decay_steps as f64 * RATES[dr * 2 + 16] as f64 / SR;
        let sustain = env as f64 / 2047.0;
        if sr == 0 {
            return Envelope { attack_s, decay_s: decay_time, sustain, release_s: RELEASE_S };
        }
        // Sustain keeps falling exponentially while held. Samplers hold a level,
        // so a fall that is heard (under ~4 s to -60 dB) becomes a full decay.
        let mut steps = 0u32;
        let floor = (2047.0 * 0.001) as i32;
        while env > floor {
            env -= ((env - 1) >> 8) + 1;
            steps += 1;
        }
        let fall = steps as f64 * RATES[sr] as f64 / SR;
        if fall > 4.0 {
            Envelope { attack_s, decay_s: decay_time, sustain, release_s: RELEASE_S }
        } else {
            // Sampler decays run to -100 dB; scale the time to -60 dB to that.
            Envelope { attack_s, decay_s: (decay_time + fall) * 100.0 / 60.0, sustain: 0.0, release_s: RELEASE_S }
        }
    }
}

fn gain_envelope(gain: u8) -> Envelope {
    if gain & 0x80 == 0 {
        let level = (gain & 0x7F) as f64 * 16.0 / 2047.0;
        return Envelope { attack_s: 0.0, decay_s: 0.0, sustain: level.min(1.0), release_s: RELEASE_S };
    }
    let period = RATES[(gain & 0x1F) as usize] as f64 / SR;
    match (gain >> 5) & 3 {
        // Linear decrease: -32 per step from the top.
        0 => Envelope { attack_s: 0.0, decay_s: 64.0 * period * 100.0 / 60.0, sustain: 0.0, release_s: RELEASE_S },
        // Exponential decrease, ~-60 dB after about 1770 steps.
        1 => Envelope { attack_s: 0.0, decay_s: 1770.0 * period * 100.0 / 60.0, sustain: 0.0, release_s: RELEASE_S },
        // Linear increase (+32) or bent line (+32 then +8 above 3/4).
        2 => Envelope { attack_s: 64.0 * period, decay_s: 0.0, sustain: 1.0, release_s: RELEASE_S },
        _ => Envelope { attack_s: (48.0 + 64.0) * period, decay_s: 0.0, sustain: 1.0, release_s: RELEASE_S },
    }
}

/// One sampler instrument.
#[derive(Clone, Debug)]
pub struct Instrument {
    /// Name shown in the sampler (ASCII is safest).
    pub name: String,
    /// Mono 16-bit PCM.
    pub pcm: Vec<i16>,
    pub rate: u32,
    pub loop_start: Option<usize>,
    /// MIDI key the sample sounds at when played at `rate`.
    pub root_key: u8,
    /// Correction in cents to add on playback (-50..50).
    pub cents: i8,
    pub envelope: Envelope,
}

impl Instrument {
    /// Root key and correction for a sample that sounds at `midi` (fractional) at `rate`.
    pub fn tuning(midi: f64) -> (u8, i8) {
        let midi = if midi.is_finite() { midi.clamp(0.0, 127.0) } else { 60.0 };
        let root = midi.round();
        (root as u8, ((root - midi) * 100.0).round().clamp(-50.0, 50.0) as i8)
    }
}

/// The SNES noise generator (15-bit LFSR) as a looping one-second sample.
pub fn noise_sample() -> Vec<i16> {
    let mut lfsr: i32 = 0x4000;
    (0..32000)
        .map(|_| {
            let feedback = (lfsr << 13) ^ (lfsr << 14);
            lfsr = (feedback & 0x4000) ^ (lfsr >> 1);
            ((lfsr << 1) as i16) / 2
        })
        .collect()
}

fn ascii(name: &str) -> String {
    name.chars()
        .map(|c| match c {
            'á' | 'à' | 'â' | 'ä' => 'a',
            'é' | 'è' | 'ê' | 'ë' => 'e',
            'í' | 'ì' | 'î' | 'ï' => 'i',
            'ó' | 'ò' | 'ô' | 'ö' => 'o',
            'ú' | 'ù' | 'û' | 'ü' => 'u',
            'Á' => 'A',
            'É' => 'E',
            'Í' => 'I',
            'Ó' => 'O',
            'Ú' => 'U',
            'ñ' => 'n',
            'Ñ' => 'N',
            c if c.is_ascii_graphic() || c == ' ' => c,
            _ => '_',
        })
        .collect()
}

fn name20(name: &str) -> [u8; 20] {
    let mut b = [0u8; 20];
    for (d, s) in b.iter_mut().zip(ascii(name).bytes().take(19)) {
        *d = s;
    }
    b
}

fn timecents(seconds: f64) -> u16 {
    if seconds <= 0.001 {
        return (-12000i16) as u16;
    }
    ((1200.0 * seconds.log2()).round().clamp(-12000.0, 8000.0) as i16) as u16
}

/// Attenuation in centibels for a level 0..1 (SoundFont sustain).
fn centibels(level: f64) -> u16 {
    if level <= 0.00001 {
        return 1000;
    }
    ((-200.0 * level.log10()).round().clamp(0.0, 1000.0)) as u16
}

fn chunk(id: &[u8; 4], body: &[u8]) -> Vec<u8> {
    let mut c = id.to_vec();
    c.extend_from_slice(&(body.len() as u32).to_le_bytes());
    c.extend_from_slice(body);
    if body.len() & 1 == 1 {
        c.push(0);
    }
    c
}

fn list(kind: &[u8; 4], parts: &[Vec<u8>]) -> Vec<u8> {
    let mut body = kind.to_vec();
    for p in parts {
        body.extend_from_slice(p);
    }
    chunk(b"LIST", &body)
}

fn zstr(s: &str) -> Vec<u8> {
    let mut b = ascii(s).into_bytes();
    b.push(0);
    if b.len() & 1 == 1 {
        b.push(0);
    }
    b
}

/// Sample data as stored in the bank: loops shorter than 32 points are
/// repeated (the SoundFont minimum) and 8 points of the loop follow its end
/// so interpolation across the seam stays continuous.
fn bank_pcm(ins: &Instrument) -> (Vec<i16>, Option<(usize, usize)>) {
    let Some(ls) = ins.loop_start.filter(|&ls| ls + 1 < ins.pcm.len()) else {
        return (ins.pcm.clone(), None);
    };
    let one = &ins.pcm[ls..];
    let mut pcm = ins.pcm.clone();
    while pcm.len() - ls < 32 {
        pcm.extend_from_slice(one);
    }
    let end = pcm.len();
    for i in 0..8 {
        pcm.push(one[i % one.len()]);
    }
    (pcm, Some((ls, end)))
}

/// A SoundFont 2.01 bank with one preset per instrument (bank 0, program = index).
pub fn sf2_bytes(bank_name: &str, comment: &str, instruments: &[Instrument]) -> Vec<u8> {
    let info = list(
        b"INFO",
        &[
            chunk(b"ifil", &[2, 0, 1, 0]),
            chunk(b"isng", &zstr("EMU8000")),
            chunk(b"INAM", &zstr(bank_name)),
            chunk(b"ICMT", &zstr(comment)),
            chunk(b"ISFT", &zstr(tr("SPC Deck"))),
        ],
    );
    let mut smpl = Vec::new();
    let mut shdr = Vec::new();
    let mut at = 0u32;
    for ins in instruments {
        let (pcm, lp) = bank_pcm(ins);
        for s in &pcm {
            smpl.extend_from_slice(&s.to_le_bytes());
        }
        smpl.extend_from_slice(&[0u8; 46 * 2]);
        let start = at;
        let end = at + pcm.len() as u32;
        let (ls, le) = match lp {
            Some((a, b)) => (start + a as u32, start + b as u32),
            None => (start, end.saturating_sub(1).max(start)),
        };
        shdr.extend_from_slice(&name20(&ins.name));
        for v in [start, end, ls, le, ins.rate] {
            shdr.extend_from_slice(&v.to_le_bytes());
        }
        shdr.push(ins.root_key);
        shdr.push(ins.cents as u8);
        shdr.extend_from_slice(&0u16.to_le_bytes());
        shdr.extend_from_slice(&1u16.to_le_bytes());
        at = end + 46;
    }
    shdr.extend_from_slice(&name20("EOS"));
    shdr.extend_from_slice(&[0u8; 26]);
    let sdta = list(b"sdta", &[chunk(b"smpl", &smpl)]);

    let (mut phdr, mut pbag, mut pgen) = (Vec::new(), Vec::new(), Vec::new());
    let (mut inst, mut ibag, mut igen) = (Vec::new(), Vec::new(), Vec::new());
    let gen = |out: &mut Vec<u8>, oper: u16, amount: u16| {
        out.extend_from_slice(&oper.to_le_bytes());
        out.extend_from_slice(&amount.to_le_bytes());
    };
    let (mut pgens, mut igens) = (0u16, 0u16);
    for (i, ins) in instruments.iter().enumerate() {
        phdr.extend_from_slice(&name20(&ins.name));
        for v in [i as u16, 0, i as u16] {
            phdr.extend_from_slice(&v.to_le_bytes());
        }
        phdr.extend_from_slice(&[0u8; 12]);
        pbag.extend_from_slice(&pgens.to_le_bytes());
        pbag.extend_from_slice(&0u16.to_le_bytes());
        gen(&mut pgen, 41, i as u16);
        pgens += 1;

        inst.extend_from_slice(&name20(&ins.name));
        inst.extend_from_slice(&(i as u16).to_le_bytes());
        ibag.extend_from_slice(&igens.to_le_bytes());
        ibag.extend_from_slice(&0u16.to_le_bytes());
        let e = ins.envelope;
        let looped = ins.loop_start.is_some_and(|ls| ls + 1 < ins.pcm.len());
        for (oper, amount) in [
            (43, 0x7F00),
            (34, timecents(e.attack_s)),
            (36, timecents(e.decay_s)),
            (37, centibels(e.sustain)),
            (38, timecents(e.release_s)),
            (54, looped as u16),
            (53, i as u16),
        ] {
            gen(&mut igen, oper, amount);
            igens += 1;
        }
    }
    let n = instruments.len() as u16;
    phdr.extend_from_slice(&name20("EOP"));
    phdr.extend_from_slice(&[0u8; 4]);
    phdr.extend_from_slice(&n.to_le_bytes());
    phdr.extend_from_slice(&[0u8; 12]);
    pbag.extend_from_slice(&pgens.to_le_bytes());
    pbag.extend_from_slice(&0u16.to_le_bytes());
    gen(&mut pgen, 0, 0);
    inst.extend_from_slice(&name20("EOI"));
    inst.extend_from_slice(&n.to_le_bytes());
    ibag.extend_from_slice(&igens.to_le_bytes());
    ibag.extend_from_slice(&0u16.to_le_bytes());
    gen(&mut igen, 0, 0);
    let pdta = list(
        b"pdta",
        &[
            chunk(b"phdr", &phdr),
            chunk(b"pbag", &pbag),
            chunk(b"pmod", &[0u8; 10]),
            chunk(b"pgen", &pgen),
            chunk(b"inst", &inst),
            chunk(b"ibag", &ibag),
            chunk(b"imod", &[0u8; 10]),
            chunk(b"igen", &igen),
            chunk(b"shdr", &shdr),
        ],
    );
    let mut body = b"sfbk".to_vec();
    body.extend_from_slice(&info);
    body.extend_from_slice(&sdta);
    body.extend_from_slice(&pdta);
    chunk(b"RIFF", &body)
}

pub fn save_sf2(path: &Path, bank_name: &str, comment: &str, instruments: &[Instrument]) -> io::Result<()> {
    std::fs::write(path, sf2_bytes(bank_name, comment, instruments))
}

/// An SFZ instrument for one sample (`sample` is the WAV path relative to the .sfz).
pub fn sfz_text(ins: &Instrument, sample: &str) -> String {
    let e = ins.envelope;
    let mut s = format!(
        "// {}\n// SPC Deck: muestra original del SNES ({} Hz). Envolvente aproximada a la del juego.\n\n<global>\nampeg_attack={:.4}\nampeg_decay={:.4}\nampeg_sustain={:.2}\nampeg_release={:.4}\n\n<region>\nsample={}\nlokey=0\nhikey=127\npitch_keycenter={}\ntune={}\n",
        ins.name,
        ins.rate,
        e.attack_s,
        e.decay_s,
        e.sustain * 100.0,
        e.release_s,
        sample,
        ins.root_key,
        ins.cents
    );
    match ins.loop_start.filter(|&ls| ls + 1 < ins.pcm.len()) {
        Some(ls) => s.push_str(&format!("loop_mode=loop_continuous\nloop_start={ls}\nloop_end={}\n", ins.pcm.len() - 1)),
        None => s.push_str("loop_mode=no_loop\n"),
    }
    s
}

pub fn save_sfz(path: &Path, ins: &Instrument, sample: &str) -> io::Result<()> {
    let mut f = std::fs::File::create(path)?;
    f.write_all(sfz_text(ins, sample).as_bytes())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tone(len: usize, looped: Option<usize>) -> Instrument {
        Instrument {
            name: "Prueba ñ".into(),
            pcm: (0..len).map(|i| ((i as f32 * 0.3).sin() * 9000.0) as i16).collect(),
            rate: 32000,
            loop_start: looped,
            root_key: 69,
            cents: -12,
            envelope: Envelope::from_snes(0x8F, 0xE0, 0),
        }
    }

    fn u32_at(d: &[u8], p: usize) -> u32 {
        u32::from_le_bytes([d[p], d[p + 1], d[p + 2], d[p + 3]])
    }

    /// Find a chunk by walking the RIFF tree.
    fn find<'a>(d: &'a [u8], id: &[u8; 4]) -> &'a [u8] {
        fn walk<'a>(d: &'a [u8], id: &[u8; 4]) -> Option<&'a [u8]> {
            let mut p = 0;
            while p + 8 <= d.len() {
                let len = u32_at(d, p + 4) as usize;
                let body = &d[p + 8..p + 8 + len];
                if &d[p..p + 4] == id {
                    return Some(body);
                }
                if &d[p..p + 4] == b"LIST" || &d[p..p + 4] == b"RIFF" {
                    if let Some(x) = walk(&body[4..], id) {
                        return Some(x);
                    }
                }
                p += 8 + len + (len & 1);
            }
            None
        }
        walk(d, id).expect("chunk")
    }

    #[test]
    fn bank_has_presets_samples_and_valid_loops() {
        let ins = [tone(160, Some(144)), tone(500, None)];
        let d = sf2_bytes("Banco", "Prueba", &ins);
        assert_eq!(&d[8..12], b"sfbk");
        assert_eq!(u32_at(&d, 4) as usize + 8, d.len());
        let phdr = find(&d, b"phdr");
        assert_eq!(phdr.len(), 38 * 3);
        assert_eq!(&phdr[..6], b"Prueba");
        let shdr = find(&d, b"shdr");
        assert_eq!(shdr.len(), 46 * 3);
        let (start, end, ls, le) = (u32_at(shdr, 20), u32_at(shdr, 24), u32_at(shdr, 28), u32_at(shdr, 32));
        // A 16-point loop is repeated up to 32 and 8 guard points follow it.
        assert_eq!((start, ls), (0, 144));
        assert_eq!(le - ls, 32);
        assert_eq!(end, le + 8);
        assert_eq!((shdr[40], shdr[41] as i8), (69, -12));
        let smpl = find(&d, b"smpl");
        let next = u32_at(shdr, 46 + 20) as usize;
        assert_eq!(next, end as usize + 46);
        assert_eq!(smpl.len(), (next + 500 + 46) * 2);
        // The seam repeats the loop start.
        let at = |i: usize| i16::from_le_bytes([smpl[i * 2], smpl[i * 2 + 1]]);
        assert_eq!(at(le as usize), at(ls as usize));
        let igen = find(&d, b"igen");
        assert_eq!(igen.len(), 4 * (7 * 2 + 1));
        // keyRange first, sampleID last.
        assert_eq!(u16::from_le_bytes([igen[0], igen[1]]), 43);
        assert_eq!(u16::from_le_bytes([igen[24], igen[25]]), 53);
    }

    #[test]
    fn snes_envelopes_map_to_sampler_times() {
        // Fastest attack, no decay to speak of, full sustain.
        let e = Envelope::from_snes(0x8F, 0xE0, 0);
        assert!(e.attack_s < 0.001 && e.sustain > 0.85 && e.decay_s < 0.05);
        // AR=0: 63 steps of 2048 samples ≈ 4.03 s.
        let e = Envelope::from_snes(0x80, 0xE0, 0);
        assert!((e.attack_s - 4.032).abs() < 0.001, "{e:?}");
        // A fast sustain release becomes a full decay.
        let e = Envelope::from_snes(0xFF, 0x1C, 0);
        assert_eq!(e.sustain, 0.0);
        assert!(e.decay_s > 0.01 && e.decay_s < 4.0, "{e:?}");
        // Direct GAIN holds a level.
        let e = Envelope::from_snes(0, 0, 0x40);
        assert!((e.sustain - 1024.0 / 2047.0).abs() < 0.01);
    }

    #[test]
    fn sfz_names_sample_key_and_loop() {
        let t = sfz_text(&tone(160, Some(144)), "muestras/a.wav");
        for line in ["sample=muestras/a.wav", "pitch_keycenter=69", "tune=-12", "loop_start=144", "loop_end=159", "loop_mode=loop_continuous"] {
            assert!(t.contains(line), "{line}\n{t}");
        }
        assert!(sfz_text(&tone(100, None), "b.wav").contains("loop_mode=no_loop"));
    }

    #[test]
    fn tuning_splits_root_and_cents() {
        assert_eq!(Instrument::tuning(60.3), (60, -30));
        assert_eq!(Instrument::tuning(71.6), (72, 40));
        assert_eq!(Instrument::tuning(f64::NAN), (60, 0));
    }
}
