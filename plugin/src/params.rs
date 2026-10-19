use nih_plug::prelude::*;
use nih_plug_vizia::ViziaState;
use std::sync::Arc;

use crate::crossover::NUM_PROCESSED_BANDS;
use crate::editor;

pub const THRESHOLD_LIMITS: (f32, f32) = (-140.0, 0.0);

pub const BIAS_LIMITS: (f32, f32) = (-24.0, 24.0);

pub const RANGE_LIMITS: (f32, f32) = (-24.0, 6.0);

#[derive(Params)]
pub struct BandParams {
    #[id = "thresh"]
    pub threshold: FloatParam,

    #[id = "threshbias"]
    pub threshold_bias: FloatParam,
    #[id = "range"]
    pub range: FloatParam,
}

impl BandParams {
    fn new(index: usize) -> Self {
        let band_no = index + 1;
        Self {
            threshold: FloatParam::new(
                format!("Band {band_no} Threshold"),

                THRESHOLD_LIMITS.0,
                FloatRange::Linear {
                    min: THRESHOLD_LIMITS.0,
                    max: THRESHOLD_LIMITS.1,
                },
            )
            .with_unit(" dB")
            .with_value_to_string(formatters::v2s_f32_rounded(1)),
            threshold_bias: FloatParam::new(
                format!("Band {band_no} Threshold Bias"),

                0.0,
                FloatRange::Linear {
                    min: BIAS_LIMITS.0,
                    max: BIAS_LIMITS.1,
                },
            )
            .with_unit(" dB")
            .with_value_to_string(formatters::v2s_f32_rounded(1)),
            range: FloatParam::new(
                format!("Band {band_no} Range"),

                RANGE_LIMITS.0,
                FloatRange::Linear {
                    min: RANGE_LIMITS.0,
                    max: RANGE_LIMITS.1,
                },
            )
            .with_unit(" dB")
            .with_value_to_string(formatters::v2s_f32_rounded(1)),
        }
    }
}

#[derive(Params)]
pub struct Bdr1Params {
    #[persist = "editor-state"]
    pub editor_state: Arc<ViziaState>,

    #[id = "bypass"]
    pub bypass: BoolParam,

    #[id = "adaptive"]
    pub adaptive: BoolParam,

    #[id = "slow"]
    pub slow: BoolParam,

    #[id = "lowfreq"]
    pub low_freq: FloatParam,
    #[id = "highfreq"]
    pub high_freq: FloatParam,
    #[id = "hp"]
    pub hp_enabled: BoolParam,
    #[id = "lp"]
    pub lp_enabled: BoolParam,

    #[id = "hfbias"]
    pub hf_bias: FloatParam,
    #[id = "stlink"]
    pub stereo_link: FloatParam,

    #[id = "mix"]
    pub mix: FloatParam,
    #[id = "output"]
    pub output_gain: FloatParam,

    #[nested(array, group = "Bands")]
    pub bands: [BandParams; NUM_PROCESSED_BANDS],
}

impl Default for Bdr1Params {
    fn default() -> Self {
        let freq_range = FloatRange::Skewed {
            min: 20.0,
            max: 20_000.0,
            factor: FloatRange::skew_factor(-1.5),
        };
        let freq_value_to_string = formatters::v2s_f32_hz_then_khz(0);
        let freq_string_to_value = formatters::s2v_f32_hz_then_khz();

        Self {
            editor_state: editor::default_state(),

            bypass: BoolParam::new("Bypass", false),
            adaptive: BoolParam::new("Adaptive", false),
            slow: BoolParam::new("Slow", false),

            low_freq: FloatParam::new("Low Freq", 25.0, freq_range)
                .with_smoother(SmoothingStyle::Logarithmic(50.0))
                .with_value_to_string(freq_value_to_string.clone())
                .with_string_to_value(freq_string_to_value.clone()),
            high_freq: FloatParam::new("High Freq", 16_000.0, freq_range)
                .with_smoother(SmoothingStyle::Logarithmic(50.0))
                .with_value_to_string(freq_value_to_string)
                .with_string_to_value(freq_string_to_value),
            hp_enabled: BoolParam::new("HP", false),
            lp_enabled: BoolParam::new("LP", false),

            hf_bias: FloatParam::new(
                "HF Bias",
                0.0,
                FloatRange::Linear {
                    min: -12.0,
                    max: 12.0,
                },
            )
            .with_unit(" dB")
            .with_value_to_string(formatters::v2s_f32_rounded(1)),
            stereo_link: FloatParam::new(
                "St. Link",
                0.0,
                FloatRange::Linear {
                    min: 0.0,
                    max: 100.0,
                },
            )
            .with_unit("%")
            .with_value_to_string(formatters::v2s_f32_rounded(0)),

            mix: FloatParam::new(
                "Mix",
                100.0,
                FloatRange::Linear {
                    min: 0.0,
                    max: 100.0,
                },
            )
            .with_unit("%")
            .with_value_to_string(formatters::v2s_f32_rounded(0)),
            output_gain: FloatParam::new(
                "Output",
                0.0,
                FloatRange::Linear {
                    min: -24.0,
                    max: 24.0,
                },
            )
            .with_unit(" dB")
            .with_smoother(SmoothingStyle::Linear(20.0))
            .with_value_to_string(formatters::v2s_f32_rounded(1)),

            bands: [0, 1, 2, 3, 4, 5].map(BandParams::new),
        }
    }
}
