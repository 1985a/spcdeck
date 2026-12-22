//! Stand-alone BRR (Bit Rate Reduction) sample decoding and a simple encoder.

/// A sample decoded from APU RAM.
#[derive(Clone, Debug, Default)]
pub struct DecodedSample {
    /// 16-bit PCM at the sample's native rate (32 kHz at pitch $1000).
    pub pcm: Vec<i16>,
    /// Index into `pcm` where the loop starts, if the sample loops.
    pub loop_start: Option<usize>,
    pub start_addr: u16,
    pub loop_addr: u16,
}

impl DecodedSample {
    pub fn loop_len(&self) -> Option<usize> {
        self.loop_start.map(|s| self.pcm.len() - s)
    }
}

/// Decode a sample the way the DSP would (same filters and clamping).
/// Stops at the end flag or after `max_blocks` blocks.
pub fn decode_sample(ram: &[u8; 0x10000], start: u16, loop_addr: u16, max_blocks: usize) -> DecodedSample {
    let mut pcm: Vec<i16> = Vec::new();
    let (mut p1, mut p2) = (0i32, 0i32); // doubled history, like the hardware buffer
    let mut addr = start;
    let mut loop_start = None;
    let mut blocks = 0;
    loop {
        if addr == loop_addr && loop_start.is_none() {
            loop_start = Some(pcm.len());
        }
        let header = ram[addr as usize];
        let shift = (header >> 4) as u32;
        let filter = header & 0x0C;
        for i in 0..8u16 {
            let byte = ram[addr.wrapping_add(1 + i) as usize];
            for nyb in [byte >> 4, byte & 0x0F] {
                let mut s = ((nyb as i32) << 28) >> 28;
                s = (s << shift) >> 1;
                if shift >= 0xD {
                    s = (s >> 25) << 11;
                }
                let q2 = p2 >> 1;
                if filter >= 8 {
                    s += p1;
                    s -= q2;
                    if filter == 8 {
                        s += q2 >> 4;
                        s += (p1 * -3) >> 6;
                    } else {
                        s += (p1 * -13) >> 7;
                        s += (q2 * 3) >> 4;
                    }
                } else if filter != 0 {
                    s += p1 >> 1;
                    s += (-p1) >> 5;
                }
                s = s.clamp(-32768, 32767);
                let stored = (s * 2) as i16 as i32;
                p2 = p1;
                p1 = stored;
                pcm.push(stored as i16);
            }
        }
        blocks += 1;
        let end = header & 1 != 0;
        let looping = header & 2 != 0;
        addr = addr.wrapping_add(9);
        if end || blocks >= max_blocks {
            if !(end && looping) {
                loop_start = None;
            } else if loop_start.is_none() {
                // Loop points into the middle of the sample we already decoded?
                let off = loop_addr.wrapping_sub(start) as usize;
                if off.is_multiple_of(9) && off / 9 < blocks {
                    loop_start = Some(off / 9 * 16);
                }
            }
            break;
        }
    }
    DecodedSample { pcm, loop_start, start_addr: start, loop_addr }
}

/// Encode 16-bit PCM (same scale as [`decode_sample`] output) into BRR blocks
/// using filter 0 (exact for many synthetic waveforms). `pcm.len()` is padded to
/// a multiple of 16. The last block gets the
/// end flag, and the loop flag when `looping`.
pub fn encode_simple(pcm: &[i16], looping: bool) -> Vec<u8> {
    let mut out = Vec::new();
    let blocks = pcm.len().div_ceil(16).max(1);
    for b in 0..blocks {
        let chunk: Vec<i32> = (0..16).map(|i| *pcm.get(b * 16 + i).unwrap_or(&0) as i32).collect();
        // Pick the smallest shift whose 4-bit range covers the block.
        let peak = chunk.iter().map(|v| v.abs()).max().unwrap_or(0);
        let mut shift = 0u8;
        while shift < 12 && (7i32 << shift) < peak {
            shift += 1;
        }
        let mut header = shift << 4;
        if b == blocks - 1 {
            header |= 1;
            if looping {
                header |= 2;
            }
        }
        out.push(header);
        for pair in chunk.chunks(2) {
            let q = |v: i32| -> u8 {
                let n = (v as f64 / (1i64 << shift) as f64).round() as i32;
                (n.clamp(-8, 7) as u8) & 0x0F
            };
            out.push((q(pair[0]) << 4) | q(pair[1]));
        }
    }
    out
}

/// One BRR sample step exactly as the decoder computes it (doubled scale).
#[inline]
fn brr_step(nyb: i32, shift: u32, filter: u8, p1: i32, p2: i32) -> i32 {
    let mut s = (nyb << shift) >> 1;
    let q2 = p2 >> 1;
    match filter {
        0 => {}
        1 => {
            s += p1 >> 1;
            s += (-p1) >> 5;
        }
        2 => {
            s += p1;
            s -= q2;
            s += q2 >> 4;
            s += (p1 * -3) >> 6;
        }
        _ => {
            s += p1;
            s -= q2;
            s += (p1 * -13) >> 7;
            s += (q2 * 3) >> 4;
        }
    }
    let s = s.clamp(-32768, 32767);
    (s * 2) as i16 as i32
}

/// Best-quality BRR encoding: every block tries all filters and shifts and keeps
/// the one closest to the input (filter 0 on the first and loop blocks, as the
/// hardware needs). `pcm` is 16-bit audio at the rate the sample will play at
/// pitch $1000 (32 kHz). The sample is padded so that `loop_start` falls on a
/// block boundary; returns the BRR data and the byte offset of the loop block.
pub fn encode(pcm: &[i16], loop_start: Option<usize>) -> (Vec<u8>, usize) {
    let pad = loop_start.map(|l| (16 - l % 16) % 16).unwrap_or(0);
    let mut src: Vec<i32> = std::iter::repeat_n(0, pad).chain(pcm.iter().map(|&v| v as i32 & !1)).collect();
    if src.is_empty() {
        src.push(0);
    }
    while !src.len().is_multiple_of(16) {
        src.push(0);
    }
    let loop_block = loop_start.map(|l| (l + pad) / 16);
    let blocks = src.len() / 16;
    let mut out = Vec::with_capacity(blocks * 9);
    let (mut p1, mut p2) = (0i32, 0i32);
    for b in 0..blocks {
        let target = &src[b * 16..b * 16 + 16];
        let filters: &[u8] = if b == 0 || Some(b) == loop_block { &[0] } else { &[0, 1, 2, 3] };
        let mut best: Option<(i64, u8, u32, [u8; 16], i32, i32)> = None;
        for &f in filters {
            for shift in 0..=12u32 {
                let (mut h1, mut h2) = (p1, p2);
                let mut err = 0i64;
                let mut nybs = [0u8; 16];
                for (i, &t) in target.iter().enumerate() {
                    // Prediction alone, then the residual this nybble has to carry.
                    let pred = brr_step(0, shift, f, h1, h2);
                    let step = 1i32 << shift; // decoded scale of one nybble unit
                    let n = (((t - pred) as f64) / step as f64).round().clamp(-8.0, 7.0) as i32;
                    // Rounding can pick a neighbour that clamps better; check n±1.
                    let mut pick = (i64::MAX, n, 0);
                    for cand in [n - 1, n, n + 1] {
                        if !(-8..=7).contains(&cand) {
                            continue;
                        }
                        let v = brr_step(cand, shift, f, h1, h2);
                        let e = ((v - t) as i64).pow(2);
                        if e < pick.0 {
                            pick = (e, cand, v);
                        }
                    }
                    err += pick.0;
                    nybs[i] = (pick.1 as u8) & 0x0F;
                    h2 = h1;
                    h1 = pick.2;
                    if let Some(bst) = &best {
                        if err >= bst.0 {
                            break;
                        }
                    }
                }
                if best.as_ref().map(|bst| err < bst.0).unwrap_or(true) {
                    best = Some((err, f, shift, nybs, h1, h2));
                }
            }
        }
        let (_, f, shift, nybs, h1, h2) = best.unwrap();
        // Recompute history from the chosen nybbles (the early break may have cut it short).
        let (mut q1, mut q2) = (p1, p2);
        for &n in &nybs {
            let v = brr_step(((n as i32) << 28) >> 28, shift, f, q1, q2);
            q2 = q1;
            q1 = v;
        }
        let _ = (h1, h2);
        p1 = q1;
        p2 = q2;
        let mut header = ((shift as u8) << 4) | (f << 2);
        if b == blocks - 1 {
            header |= 1;
            if loop_block.is_some() {
                header |= 2;
            }
        }
        out.push(header);
        for pair in nybs.chunks(2) {
            out.push((pair[0] << 4) | pair[1]);
        }
    }
    (out, loop_block.unwrap_or(0) * 9)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn encoder_is_close_on_a_sine() {
        let pcm: Vec<i16> = (0..2000).map(|i| (12000.0 * (i as f64 * 0.05).sin()) as i16).collect();
        let (brr, loop_off) = encode(&pcm, Some(1000));
        let mut ram = Box::new([0u8; 0x10000]);
        ram[0x2000..0x2000 + brr.len()].copy_from_slice(&brr);
        let dec = decode_sample(&ram, 0x2000, 0x2000 + loop_off as u16, 4096);
        let pad = (16 - 1000 % 16) % 16;
        assert_eq!(dec.loop_start, Some(1000 + pad));
        let mut err = 0f64;
        let mut sig = 0f64;
        for (i, &v) in pcm.iter().enumerate() {
            err += ((dec.pcm[i + pad] - v) as f64).powi(2);
            sig += (v as f64).powi(2);
        }
        let snr = 10.0 * (sig / err).log10();
        assert!(snr > 30.0, "SNR {snr:.1} dB");
    }

    #[test]
    fn roundtrip_square_wave() {
        let pcm: Vec<i16> = (0..32).map(|i| if i < 16 { 7 << 11 } else { -(7 << 11) }).collect();
        let brr = encode_simple(&pcm, true);
        let mut ram = Box::new([0u8; 0x10000]);
        ram[0x1000..0x1000 + brr.len()].copy_from_slice(&brr);
        let dec = decode_sample(&ram, 0x1000, 0x1000, 100);
        assert_eq!(dec.loop_start, Some(0));
        // Decoded values are the hardware's doubled representation.
        assert_eq!(dec.pcm.len(), 32);
        assert_eq!(dec.pcm[0] as i32, 7 << 11);
        assert!(dec.pcm[20] < 0);
    }
}
