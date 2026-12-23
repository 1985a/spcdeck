//! Studio-quality sample-rate conversion for exports: a Kaiser-windowed sinc
//! with one exact filter phase per output position (the rate ratio is
//! rational), so there is no interpolation between phases.

/// Input samples on each side of the output point (for upsampling).
const HALF: usize = 32;
/// Kaiser β ≈ 9: about -90 dB of stopband.
const BETA: f64 = 9.0;
/// Pass band as a fraction of the lower Nyquist frequency.
const PASS: f64 = 0.97;

fn gcd(a: u64, b: u64) -> u64 {
    if b == 0 {
        a
    } else {
        gcd(b, a % b)
    }
}

/// Modified Bessel function of the first kind, order 0.
fn bessel_i0(x: f64) -> f64 {
    let (mut sum, mut term) = (1.0, 1.0);
    let q = x * x / 4.0;
    for k in 1..64 {
        term *= q / (k * k) as f64;
        sum += term;
        if term < sum * 1e-17 {
            break;
        }
    }
    sum
}

/// Convert interleaved audio with `channels` channels from `from` Hz to `to` Hz.
pub fn resample(input: &[f32], channels: usize, from: u32, to: u32) -> Vec<f32> {
    if from == to || input.is_empty() {
        return input.to_vec();
    }
    let g = gcd(from as u64, to as u64);
    let (up, down) = (to as u64 / g, from as u64 / g);
    let ratio = to as f64 / from as f64;
    // Cutoff in cycles per input sample, and the kernel widened when downsampling.
    let cutoff = 0.5 * PASS * ratio.min(1.0);
    let half = (HALF as f64 / ratio.min(1.0)).ceil() as usize;
    let taps = 2 * half;
    let i0b = bessel_i0(BETA);
    // Phase p is the output point at fraction p/up past an input sample.
    let table: Vec<Vec<f32>> = (0..up)
        .map(|p| {
            let frac = p as f64 / up as f64;
            let mut h: Vec<f64> = (0..taps)
                .map(|j| {
                    // Tap j reads input i - half + 1 + j; x is its distance from the output point.
                    let x = (j as f64 - (half as f64 - 1.0)) - frac;
                    let t = x / half as f64;
                    let w = if t.abs() >= 1.0 { 0.0 } else { bessel_i0(BETA * (1.0 - t * t).sqrt()) / i0b };
                    let a = 2.0 * cutoff * x;
                    let sinc = if a.abs() < 1e-12 { 1.0 } else { (std::f64::consts::PI * a).sin() / (std::f64::consts::PI * a) };
                    2.0 * cutoff * sinc * w
                })
                .collect();
            let sum: f64 = h.iter().sum();
            h.iter_mut().for_each(|v| *v /= sum);
            h.into_iter().map(|v| v as f32).collect()
        })
        .collect();
    let frames_in = input.len() / channels;
    let frames_out = (frames_in as u64 * up).div_ceil(down) as usize;
    let mut out = vec![0f32; frames_out * channels];
    for (n, frame) in out.chunks_exact_mut(channels).enumerate() {
        let pos = n as u64 * down;
        let i = (pos / up) as usize;
        let h = &table[(pos % up) as usize];
        let first = i as isize - half as isize + 1;
        for (c, y) in frame.iter_mut().enumerate() {
            let mut acc = 0f32;
            if first >= 0 && (first as usize + taps) <= frames_in {
                let base = first as usize;
                for (j, k) in h.iter().enumerate() {
                    acc += input[(base + j) * channels + c] * k;
                }
            } else {
                for (j, k) in h.iter().enumerate() {
                    let at = first + j as isize;
                    if at >= 0 && (at as usize) < frames_in {
                        acc += input[at as usize * channels + c] * k;
                    }
                }
            }
            *y = acc;
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sine(hz: f64, rate: u32, frames: usize) -> Vec<f32> {
        (0..frames).flat_map(|i| {
            let v = (std::f64::consts::TAU * hz * i as f64 / rate as f64).sin() as f32 * 0.5;
            [v, -v]
        })
        .collect()
    }

    #[test]
    fn tones_keep_their_level_and_shape_at_common_rates() {
        for to in [44100, 48000, 96000] {
            for hz in [100.0, 1000.0, 12000.0] {
                let input = sine(hz, 32000, 32000);
                let out = resample(&input, 2, 32000, to);
                assert_eq!(out.len() / 2, (32000u64 * to as u64).div_ceil(32000) as usize);
                let expect = sine(hz, to, out.len() / 2);
                // Away from the edges the result matches the ideal tone (error under -86 dB of full scale).
                let mid = (to as usize / 10)..(out.len() / 2 - to as usize / 10);
                let err = mid.clone().map(|i| (out[i * 2] - expect[i * 2]).abs()).fold(0f32, f32::max);
                eprintln!("{to} Hz, {hz} Hz: error {err}");
                assert!(err < 5e-5, "{to} Hz, {hz} Hz: error {err}");
                assert!(mid.map(|i| (out[i * 2] + out[i * 2 + 1]).abs()).fold(0f32, f32::max) < 1e-6);
            }
        }
    }

    #[test]
    fn same_rate_is_untouched_and_dc_stays_flat() {
        let x = vec![0.25f32; 2000];
        assert_eq!(resample(&x, 2, 32000, 32000), x);
        let y = resample(&x, 2, 32000, 48000);
        let n = y.len() / 2;
        assert!(y[n / 4 * 2..n * 3 / 4 * 2].iter().all(|v| (v - 0.25).abs() < 1e-5));
    }

    #[test]
    fn downsampling_removes_what_does_not_fit() {
        // 20 kHz cannot exist at 32 kHz.
        let input = sine(20000.0, 48000, 48000);
        let out = resample(&input, 2, 48000, 32000);
        let peak = out[3200..out.len() - 3200].iter().fold(0f32, |m, v| m.max(v.abs()));
        assert!(peak < 1e-3, "{peak}");
    }
}
