use nih_plug::prelude::*;
use nih_plug_vizia::ViziaState;
use std::sync::Arc;

use crate::crossover::NUM_PROCESSED_BANDS;
use crate::editor;

/// In Manual mode, [`BandParams::threshold`] is used directly as an absolute dB value. In Auto
/// mode, the same parameter instead biases the tracked noise floor - computed as this value's
/// offset from this reference point, matching Denoiser Pro's "zero-centered bias slider" behavior.
/// A value equal to this constant means "no bias" in Auto.
///
/// [`BandParams::threshold`] itself now defaults fully down (`-140`, "nothing considered as
/// noise" - Denoiser Pro's own documented starting point), not to this reference point. That
/// means Auto starts with a large *negative* default bias (well below any real noise floor), so
/// out of the box Auto is just as inert as Manual until the user actually raises Threshold or
/// Sensitivity - deliberately safe-by-default, matching the user guide's opening warning that
/// noise reduction "can be a very damaging process."
pub const THRESHOLD_BIAS_REFERENCE_DB: f32 = -50.0;

/// `(min, max)` for [`BandParams::threshold`], reused by the editor's "nudge all" buttons so they
/// clamp to the same range the parameter itself enforces.
pub const THRESHOLD_LIMITS: (f32, f32) = (-140.0, 0.0);
/// `(min, max)` for [`BandParams::range`], matching Denoiser Pro's actual scale: a signed gain
/// value applied directly once the gate closes. Negative (down to `-24`) reduces; positive (up to
/// `+6`) genuinely boosts whatever falls below threshold.
pub const RANGE_LIMITS: (f32, f32) = (-24.0, 6.0);

#[derive(Params)]
pub struct BandParams {
    #[id = "thresh"]
    pub threshold: FloatParam,
    #[id = "range"]
    pub range: FloatParam,
}

impl BandParams {
    fn new(index: usize) -> Self {
        let band_no = index + 1;
        Self {
            threshold: FloatParam::new(
                format!("Band {band_no} Threshold"),
                // Fully down: "nothing considered as noise" (see THRESHOLD_BIAS_REFERENCE_DB's
                // doc comment for what this means for Auto mode's default bias).
                THRESHOLD_LIMITS.0,
                FloatRange::Linear {
                    min: THRESHOLD_LIMITS.0,
                    max: THRESHOLD_LIMITS.1,
                },
            )
            .with_unit(" dB")
            .with_value_to_string(formatters::v2s_f32_rounded(1)),
            range: FloatParam::new(
                format!("Band {band_no} Range"),
                // Fully down (`-24`, the most aggressive setting), exactly matching Denoiser
                // Pro's own documented starting state ("Set the six gain range sliders and the
                // threshold slider fully down"). This is safe as a default specifically *because*
                // Threshold also defaults fully down: with the gate never triggering, Range's
                // value is moot until the user actually raises Threshold/Sensitivity.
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

    #[id = "auto"]
    pub auto_mode: BoolParam,
    #[id = "slow"]
    pub slow: BoolParam,
    /// Only used in Auto mode: an offset applied on top of every band's own Threshold, so there's
    /// a single macro "how much to trust the detector" control - the automatic part is the noise
    /// floor detection itself, not how aggressively to act on it, which is a taste call no
    /// algorithm can correctly infer on its own.
    #[id = "sensitivity"]
    pub sensitivity: FloatParam,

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
            auto_mode: BoolParam::new("Auto", true),
            slow: BoolParam::new("Slow", false),
            sensitivity: FloatParam::new(
                "Sensitivity",
                0.0,
                FloatRange::Linear {
                    min: -24.0,
                    max: 24.0,
                },
            )
            .with_unit(" dB")
            .with_value_to_string(formatters::v2s_f32_rounded(1)),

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
