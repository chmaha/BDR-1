use nih_plug::util::{db_to_gain, gain_to_db, MINUS_INFINITY_DB};

#[inline]
fn time_constant_coefficient(sample_rate: f32, time_ms: f32) -> f32 {
    if time_ms <= 0.0 {
        return 0.0;
    }
    (-1.0 / (time_ms * 0.001 * sample_rate)).exp()
}

#[derive(Clone, Copy)]
pub struct EnvelopeFollower {
    value: f32,
    coefficient: f32,
}

impl EnvelopeFollower {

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

#[derive(Clone, Copy)]
pub struct BandDynamicsSettings {
    pub threshold_db: f32,
    pub range_db: f32,
}

const ATTACK_MS: f32 = 5.0;
const RELEASE_MS: f32 = 150.0;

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

    #[inline]
    pub fn process(&mut self, level_db: f32, settings: &BandDynamicsSettings, sample_rate: f32) -> f32 {
        let target_gain_db = if level_db >= settings.threshold_db {
            0.0
        } else {
            settings.range_db
        };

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
