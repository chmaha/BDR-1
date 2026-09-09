use nih_plug::prelude::*;
use nih_plug_vizia::ViziaState;
use std::sync::Arc;

use crate::crossover::NUM_PROCESSED_BANDS;
use crate::editor;

/// `(min, max)` for [`BandParams::threshold`], reused by the editor's "nudge all" buttons so they
/// clamp to the same range the parameter itself enforces.
pub const THRESHOLD_LIMITS: (f32, f32) = (-140.0, 0.0);
/// `(min, max)` for [`BandParams::threshold_bias`] - deliberately symmetric around `0.0` ("no
/// bias"), unlike [`THRESHOLD_LIMITS`], since this *is* a zero-centered offset, not an absolute
/// level. `24` (not a wider range like `60`) matches [`RANGE_LIMITS`]'s own cut-side magnitude:
/// applied on top of a realistic tracked floor (roughly `-70` to `-20`), it moves the effective
/// threshold across the actual range where "is this noise or program material" judgment calls
/// happen, rather than mostly-unusable travel that pushes the threshold above 0 dBFS or below any
/// plausible floor reading.
pub const BIAS_LIMITS: (f32, f32) = (-24.0, 24.0);
/// `(min, max)` for [`BandParams::range`], matching Denoiser Pro's actual scale: a signed gain
/// value applied directly once the gate closes. Negative (down to `-24`) reduces; positive (up to
/// `+6`) genuinely boosts whatever falls below threshold.
pub const RANGE_LIMITS: (f32, f32) = (-24.0, 6.0);

#[derive(Params)]
pub struct BandParams {
    #[id = "thresh"]
    pub threshold: FloatParam,
    /// A second, independent parameter from `threshold` - not just a different *reading* of the
    /// same value - so that switching `adaptive` on/off recalls whichever slider position was
    /// last left in that mode, rather than reinterpreting one shared value as a completely
    /// different quantity (an absolute threshold and a floor-tracking bias have no meaningful
    /// correspondence to each other; sharing a single stored value made toggling `adaptive` move
    /// the *effective* setting around unpredictably even though the fader itself never moved).
    /// Only read by the DSP when `adaptive` is on; only shown by the editor's Threshold fader in
    /// that same state (see `band_column`).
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
                // Fully down: "nothing considered as noise", Denoiser Pro's own documented
                // starting point.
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
                // Zero: "no bias" - deliberately the true center of `BIAS_LIMITS`, so the fader
                // rests in the middle of its travel the first time `adaptive` is switched on.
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
                // Fully down (`-24`, the most aggressive setting), exactly matching Denoiser
                // Pro's own documented starting state ("Set the six gain range sliders and the
                // threshold slider fully down"). This is safe as a default specifically *because*
                // Threshold also defaults fully down: with the gate never triggering, Range's
                // value is moot until the user actually raises Threshold.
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

    /// Opts the per-band Threshold sliders (and Slow/Reset) into floor-tracking bias math instead
    /// of being literal absolute thresholds - the one control that used to require leaving for a
    /// separate Auto-mode-only view. Defaults off so existing sessions keep reading their sliders
    /// as literal absolute thresholds, unchanged.
    #[id = "adaptive"]
    pub adaptive: BoolParam,
    /// Only used with `adaptive` on: slows the floor tracker's own rise/fall time constants, for
    /// noise that doesn't change quickly or wanted material with sustained pitches, where a fast
    /// tracker would otherwise start reacting to the signal itself rather than just the floor.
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
