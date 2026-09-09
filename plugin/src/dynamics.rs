//! Per-band downward expander / gate, plus the adaptive noise-floor tracker used when `adaptive`
//! is on.
//!
//! Signal flow per band, per sample: [`EnvelopeFollower`] turns the (possibly stereo-linked) band
//! sample into a level in dB -> optionally fed into a [`FloorTracker`] to keep a running noise
//! floor estimate -> [`GainComputer`] compares the level against an effective threshold (either
//! the literal absolute threshold, or the tracked floor plus a bias, both computed by the caller)
//! and produces a smoothed gain reduction.

use nih_plug::util::{db_to_gain, gain_to_db, MINUS_INFINITY_DB};

#[inline]
fn time_constant_coefficient(sample_rate: f32, time_ms: f32) -> f32 {
    if time_ms <= 0.0 {
        return 0.0;
    }
    (-1.0 / (time_ms * 0.001 * sample_rate)).exp()
}

/// A one-pole envelope follower operating on linear amplitude, returning its output in dB.
#[derive(Clone, Copy)]
pub struct EnvelopeFollower {
    value: f32,
    coefficient: f32,
}

impl EnvelopeFollower {
    /// `time_ms` is the time constant for both rising and falling edges - this is a fast,
    /// fixed detector, not the user-facing attack/release.
    pub fn new(sample_rate: f32, time_ms: f32) -> Self {
        Self {
            value: 0.0,
            coefficient: time_constant_coefficient(sample_rate, time_ms),
        }
    }

    #[inline]
    pub fn process_db(&mut self, input_amplitude: f32) -> f32 {
        let input = input_amplitude.abs();
        self.value = input + self.coefficient * (self.value - input);
        gain_to_db(self.value).max(MINUS_INFINITY_DB)
    }

    pub fn reset(&mut self) {
        self.value = 0.0;
    }
}

/// Tracks a slow-moving estimate of a band's noise floor: falls quickly toward the envelope
/// whenever the envelope dips below the current estimate (catching quiet, noise-only stretches),
/// and rises only very slowly otherwise, so that loud transient signal never drags the estimate
/// up. This is what powers adaptive thresholding - no user "learn" step needed.
pub struct FloorTracker {
    floor_db: f32,
}

impl FloorTracker {
    pub fn new() -> Self {
        Self {
            floor_db: MINUS_INFINITY_DB,
        }
    }

    pub fn reset(&mut self) {
        self.floor_db = MINUS_INFINITY_DB;
    }

    /// `slow` lengthens both time constants, for use with the "Slow" adaptiveness option.
    #[inline]
    pub fn process(&mut self, level_db: f32, sample_rate: f32, slow: bool) -> f32 {
        let (falling_ms, rising_ms) = if slow {
            (2_500.0, 25_000.0)
        } else {
            (500.0, 6_000.0)
        };
        let time_ms = if level_db < self.floor_db {
            falling_ms
        } else {
            rising_ms
        };
        let coefficient = time_constant_coefficient(sample_rate, time_ms);
        self.floor_db = level_db + coefficient * (self.floor_db - level_db);
        self.floor_db
    }
}

/// The parameters that drive a single band's gain computer for one sample. Kept as a plain struct
/// so both adaptive and absolute thresholding can produce one of these and share the same gain
/// computation code - only `threshold_db` is actually computed differently between the two.
///
/// No ratio: matching Denoiser Pro, "Range" directly defines the gain applied as a hard gate once
/// the level drops below threshold (not a graduated expansion curve). It's a signed dB value
/// applied as-is: negative (down to `-24`) reduces, and - confirmed against Denoiser Pro's own
/// display - positive (up to `+6`) genuinely boosts whatever falls below threshold, rather than
/// being a dead zone.
#[derive(Clone, Copy)]
pub struct BandDynamicsSettings {
    pub threshold_db: f32,
    pub range_db: f32,
}

/// Fixed (not user-facing) gain smoothing times. A gate/expander like this only needs enough
/// smoothing to avoid audible clicks at the transition - Denoiser Pro doesn't expose these either.
const ATTACK_MS: f32 = 5.0;
const RELEASE_MS: f32 = 150.0;

/// Computes and smooths the gain reduction for one band from an already-detected level.
pub struct GainComputer {
    current_gain_db: f32,
}

impl GainComputer {
    pub fn new() -> Self {
        Self {
            current_gain_db: 0.0,
        }
    }

    pub fn reset(&mut self) {
        self.current_gain_db = 0.0;
    }

    /// Process one sample's worth of already-detected level (in dB) and return the linear gain to
    /// apply.
    #[inline]
    pub fn process(&mut self, level_db: f32, settings: &BandDynamicsSettings, sample_rate: f32) -> f32 {
        let target_gain_db = if level_db >= settings.threshold_db {
            0.0
        } else {
            settings.range_db
        };

        // Attack = gain is increasing (gate opening), release = gain is decreasing (gate
        // closing), matching how attack/release are understood on a gate/expander.
        let time_ms = if target_gain_db > self.current_gain_db {
            ATTACK_MS
        } else {
            RELEASE_MS
        };
        let coefficient = time_constant_coefficient(sample_rate, time_ms);
        self.current_gain_db =
            target_gain_db + coefficient * (self.current_gain_db - target_gain_db);

        db_to_gain(self.current_gain_db)
    }

    pub fn current_gain_db(&self) -> f32 {
        self.current_gain_db
    }
}
