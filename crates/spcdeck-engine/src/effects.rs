//! Output post-processing: bass boost, hardware-like low-pass, stereo swap.

#[derive(Clone, Copy, Debug, Default)]
pub struct Biquad {
    b0: f32,
    b1: f32,
    b2: f32,
    a1: f32,
    a2: f32,
    z1: [f32; 2],
    z2: [f32; 2],
}

impl Biquad {
    pub fn lowpass(rate: f32, freq: f32, q: f32) -> Self {
        let w = 2.0 * std::f32::consts::PI * freq / rate;
        let (s, c) = w.sin_cos();
        let alpha = s / (2.0 * q);
        let a0 = 1.0 + alpha;
        Biquad {
            b0: (1.0 - c) / 2.0 / a0,
            b1: (1.0 - c) / a0,
            b2: (1.0 - c) / 2.0 / a0,
            a1: -2.0 * c / a0,
            a2: (1.0 - alpha) / a0,
            ..Default::default()
        }
    }

    /// Low shelf (RBJ cookbook), `gain_db` boost below `freq`.
    pub fn low_shelf(rate: f32, freq: f32, gain_db: f32) -> Self {
        let a = 10f32.powf(gain_db / 40.0);
        let w = 2.0 * std::f32::consts::PI * freq / rate;
        let (s, c) = w.sin_cos();
        let alpha = s / 2.0 * (2.0f32).sqrt();
        let sq = 2.0 * a.sqrt() * alpha;
        let a0 = (a + 1.0) + (a - 1.0) * c + sq;
        Biquad {
            b0: a * ((a + 1.0) - (a - 1.0) * c + sq) / a0,
            b1: 2.0 * a * ((a - 1.0) - (a + 1.0) * c) / a0,
            b2: a * ((a + 1.0) - (a - 1.0) * c - sq) / a0,
            a1: -2.0 * ((a - 1.0) + (a + 1.0) * c) / a0,
            a2: ((a + 1.0) + (a - 1.0) * c - sq) / a0,
            ..Default::default()
        }
    }

    #[inline]
    pub fn process(&mut self, ch: usize, x: f32) -> f32 {
        let y = self.b0 * x + self.z1[ch];
        self.z1[ch] = self.b1 * x - self.a1 * y + self.z2[ch];
        self.z2[ch] = self.b2 * x - self.a2 * y;
        y
    }
}

/// The chain applied to the native 32 kHz output.
#[derive(Clone, Debug)]
pub struct Effects {
    bass: Biquad,
    lowpass: Biquad,
}

impl Default for Effects {
    fn default() -> Self {
        Effects {
            bass: Biquad::low_shelf(32000.0, 160.0, 6.0),
            // The console's analog output stage rolls off the top end.
            lowpass: Biquad::lowpass(32000.0, 11500.0, 0.6),
        }
    }
}

impl Effects {
    #[inline]
    pub fn process(&mut self, l: f32, r: f32, bass: bool, lowpass: bool, swap: bool) -> (f32, f32) {
        let (mut l, mut r) = if swap { (r, l) } else { (l, r) };
        if bass {
            l = self.bass.process(0, l);
            r = self.bass.process(1, r);
        }
        if lowpass {
            l = self.lowpass.process(0, l);
            r = self.lowpass.process(1, r);
        }
        (l, r)
    }
}
