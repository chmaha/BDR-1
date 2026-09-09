//! A minimal biquad implementation used to build the Linkwitz-Riley crossover filter bank.
//!
//! Coefficients follow the RBJ Audio EQ Cookbook. Two cascaded Butterworth-Q (1/sqrt(2)) biquads
//! give a 4th-order (24 dB/octave) Linkwitz-Riley response when a low-pass and a high-pass branch
//! are summed back together.

use std::f32::consts::TAU;

pub const NEUTRAL_Q: f32 = std::f32::consts::FRAC_1_SQRT_2;

#[derive(Clone, Copy, Debug)]
pub struct BiquadCoeffs {
    b0: f32,
    b1: f32,
    b2: f32,
    a1: f32,
    a2: f32,
}

impl BiquadCoeffs {
    pub fn identity() -> Self {
        Self {
            b0: 1.0,
            b1: 0.0,
            b2: 0.0,
            a1: 0.0,
            a2: 0.0,
        }
    }

    pub fn lowpass(sample_rate: f32, frequency: f32, q: f32) -> Self {
        let frequency = frequency.clamp(1.0, sample_rate * 0.49);
        let omega0 = TAU * (frequency / sample_rate);
        let cos_omega0 = omega0.cos();
        let alpha = omega0.sin() / (2.0 * q);

        let a0 = 1.0 + alpha;
        let b0 = ((1.0 - cos_omega0) / 2.0) / a0;
        let b1 = (1.0 - cos_omega0) / a0;
        let b2 = ((1.0 - cos_omega0) / 2.0) / a0;
        let a1 = (-2.0 * cos_omega0) / a0;
        let a2 = (1.0 - alpha) / a0;

        Self { b0, b1, b2, a1, a2 }
    }

    pub fn highpass(sample_rate: f32, frequency: f32, q: f32) -> Self {
        let frequency = frequency.clamp(1.0, sample_rate * 0.49);
        let omega0 = TAU * (frequency / sample_rate);
        let cos_omega0 = omega0.cos();
        let alpha = omega0.sin() / (2.0 * q);

        let a0 = 1.0 + alpha;
        let b0 = ((1.0 + cos_omega0) / 2.0) / a0;
        let b1 = -(1.0 + cos_omega0) / a0;
        let b2 = ((1.0 + cos_omega0) / 2.0) / a0;
        let a1 = (-2.0 * cos_omega0) / a0;
        let a2 = (1.0 - alpha) / a0;

        Self { b0, b1, b2, a1, a2 }
    }

    pub fn allpass(sample_rate: f32, frequency: f32, q: f32) -> Self {
        let frequency = frequency.clamp(1.0, sample_rate * 0.49);
        let omega0 = TAU * (frequency / sample_rate);
        let cos_omega0 = omega0.cos();
        let alpha = omega0.sin() / (2.0 * q);

        let a0 = 1.0 + alpha;
        let b0 = (1.0 - alpha) / a0;
        let b1 = (-2.0 * cos_omega0) / a0;
        let b2 = (1.0 + alpha) / a0;
        let a1 = (-2.0 * cos_omega0) / a0;
        let a2 = (1.0 - alpha) / a0;

        Self { b0, b1, b2, a1, a2 }
    }
}

/// A transposed direct form II biquad, processed one sample at a time.
#[derive(Clone, Copy, Debug)]
pub struct Biquad {
    pub coefficients: BiquadCoeffs,
    s1: f32,
    s2: f32,
}

impl Default for Biquad {
    fn default() -> Self {
        Self {
            coefficients: BiquadCoeffs::identity(),
            s1: 0.0,
            s2: 0.0,
        }
    }
}

impl Biquad {
    #[inline]
    pub fn process(&mut self, sample: f32) -> f32 {
        let c = &self.coefficients;
        let result = c.b0 * sample + self.s1;
        self.s1 = c.b1 * sample - c.a1 * result + self.s2;
        self.s2 = c.b2 * sample - c.a2 * result;
        result
    }

    pub fn reset(&mut self) {
        self.s1 = 0.0;
        self.s2 = 0.0;
    }
}
