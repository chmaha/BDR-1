use crate::filter::{Biquad, BiquadCoeffs, NEUTRAL_Q};

pub const NUM_PROCESSED_BANDS: usize = 6;

pub const NUM_BANDS: usize = NUM_PROCESSED_BANDS + 2;
pub const NUM_CROSSOVERS: usize = NUM_BANDS - 1;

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

pub struct CrossoverBank {
    stages: [CrossoverStage; NUM_CROSSOVERS],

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
