//! Splits a single channel of audio into [`NUM_BANDS`] bands using a cascaded tree of
//! Linkwitz-Riley 24 dB/octave crossovers (two cascaded Butterworth biquads per branch). Because
//! later bands pass through more filters than earlier ones, the earlier (lower) bands are run
//! through an all-pass cascade so every band ends up with matching phase, meaning the bands sum
//! back to (approximately) the original signal when no gain reduction is applied.
//!
//! This is a scalar, single-channel port of the crossover approach used in nih-plug's own
//! `crossover` example plugin, minus the SIMD stereo packing (we run one instance per channel
//! instead so this stays on stable Rust).
//!
//! Matching Denoiser Pro: exactly `NUM_PROCESSED_BANDS` bands get their own threshold/range
//! controls, and together they span exactly the Low..High Freq range - achieved by adding two
//! extra bands outside that range (indices `0` and `NUM_BANDS - 1`) that are always passed
//! through unprocessed (or removed entirely when the HP/LP filters are enabled - see
//! `Bdr1::range_filters` in `lib.rs`). Six *processed* bands strictly bounded within an arbitrary
//! `[low_freq, high_freq]` isn't otherwise possible with this cascaded-tree splitting approach,
//! since a tree of N crossovers always produces two bands that extend to DC/Nyquist.

use crate::filter::{Biquad, BiquadCoeffs, NEUTRAL_Q};

/// The number of bands that get their own threshold/range controls.
pub const NUM_PROCESSED_BANDS: usize = 6;
/// Total number of bands the crossover splits audio into: the processed bands, plus one always
/// passed-through band below the frequency range and one above it (indices `0` and
/// `NUM_BANDS - 1`).
pub const NUM_BANDS: usize = NUM_PROCESSED_BANDS + 2;
pub const NUM_CROSSOVERS: usize = NUM_BANDS - 1;

/// Given the low/high edges of the affected frequency range, compute the crossover frequencies
/// for the whole [`NUM_BANDS`]-band split: `frequencies[0] == low_freq`,
/// `frequencies[NUM_CROSSOVERS - 1] == high_freq`, and everything in between is spread evenly in
/// log-frequency so the *processed* bands subdivide the range. This is what makes "changing the
/// frequency range also change the width of each band internally".
pub fn crossover_frequencies(low_freq: f32, high_freq: f32) -> [f32; NUM_CROSSOVERS] {
    let low_freq = low_freq.max(1.0);
    let high_freq = high_freq.max(low_freq * 1.01);
    let log_low = low_freq.ln();
    let log_high = high_freq.ln();

    let mut frequencies = [0.0f32; NUM_CROSSOVERS];
    for (i, f) in frequencies.iter_mut().enumerate() {
        let t = i as f32 / (NUM_CROSSOVERS - 1) as f32;
        *f = (log_low + (log_high - log_low) * t).exp();
    }
    frequencies
}

#[derive(Clone, Default)]
struct CrossoverStage {
    lp: [Biquad; 2],
    hp: [Biquad; 2],
}

impl CrossoverStage {
    #[inline]
    fn process(&mut self, sample: f32) -> (f32, f32) {
        let mut low = sample;
        for f in &mut self.lp {
            low = f.process(low);
        }
        let mut high = sample;
        for f in &mut self.hp {
            high = f.process(high);
        }
        (low, high)
    }

    fn set_coefficients(&mut self, lp: BiquadCoeffs, hp: BiquadCoeffs) {
        for f in &mut self.lp {
            f.coefficients = lp;
        }
        for f in &mut self.hp {
            f.coefficients = hp;
        }
    }

    fn reset(&mut self) {
        for f in &mut self.lp {
            f.reset();
        }
        for f in &mut self.hp {
            f.reset();
        }
    }
}

/// Splits one channel of audio into [`NUM_BANDS`] bands. Create one of these per audio channel.
pub struct CrossoverBank {
    stages: [CrossoverStage; NUM_CROSSOVERS],
    /// `all_pass[crossover_idx][k]` phase-compensates the low-passed output of `crossover_idx`
    /// for the `k`-th crossover after it. Indexed the same way as nih-plug's own crossover
    /// example.
    all_pass: [[Biquad; NUM_BANDS.saturating_sub(2)]; NUM_CROSSOVERS],
}

impl Default for CrossoverBank {
    fn default() -> Self {
        Self {
            stages: Default::default(),
            all_pass: [[Biquad::default(); NUM_BANDS - 2]; NUM_CROSSOVERS],
        }
    }
}

impl CrossoverBank {
    pub fn update(&mut self, sample_rate: f32, frequencies: [f32; NUM_CROSSOVERS]) {
        for (stage, frequency) in self.stages.iter_mut().zip(frequencies) {
            let lp = BiquadCoeffs::lowpass(sample_rate, frequency, NEUTRAL_Q);
            let hp = BiquadCoeffs::highpass(sample_rate, frequency, NEUTRAL_Q);
            stage.set_coefficients(lp, hp);
        }

        // Diagonal fill, matching the pattern: band `crossover_idx`'s low-passed output needs an
        // all-pass for every crossover frequency that comes after it.
        for (crossover_idx, frequency) in frequencies.iter().enumerate().skip(1) {
            let ap = BiquadCoeffs::allpass(sample_rate, *frequency, NEUTRAL_Q);
            for target in 0..crossover_idx {
                self.all_pass[target][crossover_idx - target - 1].coefficients = ap;
            }
        }
    }

    pub fn reset(&mut self) {
        for stage in &mut self.stages {
            stage.reset();
        }
        for filters in &mut self.all_pass {
            for f in filters {
                f.reset();
            }
        }
    }

    /// Split a single input sample into [`NUM_BANDS`] band samples that sum back to (a
    /// phase-aligned version of) the input.
    #[inline]
    pub fn process(&mut self, input: f32) -> [f32; NUM_BANDS] {
        let mut bands = [0.0f32; NUM_BANDS];
        let mut remainder = input;

        for crossover_idx in 0..NUM_CROSSOVERS {
            let (low, high) = self.stages[crossover_idx].process(remainder);

            let mut compensated = low;
            for f in &mut self.all_pass[crossover_idx][..NUM_BANDS - crossover_idx - 2] {
                compensated = f.process(compensated);
            }

            bands[crossover_idx] = compensated;
            remainder = high;
        }

        bands[NUM_BANDS - 1] = remainder;
        bands
    }
}
