use nih_plug::prelude::*;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::Arc;

mod crossover;
mod dynamics;
mod editor;
mod filter;
mod params;

use crossover::{crossover_frequencies, CrossoverBank, NUM_BANDS, NUM_CROSSOVERS, NUM_PROCESSED_BANDS};
use dynamics::{BandDynamicsSettings, EnvelopeFollower, FloorTracker, GainComputer};
use params::{Bdr1Params, THRESHOLD_BIAS_REFERENCE_DB};

/// We only ever run up to two channels of DSP state (stereo). Mono uses just index 0.
const MAX_CHANNELS: usize = 2;

/// Tracks the lowest/highest values recently seen for a per-band quantity, shared with the editor
/// so each fader can show "the level meter inside the slider" that Denoiser Pro describes for
/// both its Threshold sliders (input level range) and Range sliders (gain reduction range).
///
/// This is a decaying peak/valley hold, not a permanent since-reset extreme: each side jumps
/// quickly toward a new more-extreme value, then slowly releases back when the signal stops
/// reaching that far. A pure ever-widening min/max looks frozen within a second or two of any
/// transient, which reads as "stuck" rather than "live".
#[derive(Clone)]
pub(crate) struct BandMeterRange {
    pub(crate) min: Arc<[AtomicU32; NUM_PROCESSED_BANDS]>,
    pub(crate) max: Arc<[AtomicU32; NUM_PROCESSED_BANDS]>,
}

/// One-pole smoothing time constant applied to the live level/gain-reduction markers before
/// they're published to the GUI (see [`display_smooth`]). Slow enough to settle the ~3ms detector
/// envelope's raw fluctuation into something that reads as a meter rather than jitter, fast enough
/// to still feel live.
const DISPLAY_SMOOTH_MS: f32 = 60.0;

/// A single-pole low-pass toward `value`, used to turn a fast raw detector reading into a display
/// value that doesn't visibly jitter at GUI redraw rate.
#[inline]
fn display_smooth(current: f32, value: f32, sample_rate: f32) -> f32 {
    let coefficient = (-1.0 / (DISPLAY_SMOOTH_MS * 0.001 * sample_rate)).exp();
    value + coefficient * (current - value)
}

impl BandMeterRange {
    /// How quickly each side jumps toward a new, more extreme value.
    const ATTACK_MS: f32 = 60.0;
    /// How slowly each side releases back toward the current value once it's no longer the most
    /// extreme recently seen.
    const RELEASE_MS: f32 = 1_500.0;

    fn new() -> Self {
        Self {
            min: Arc::new(std::array::from_fn(|_| AtomicU32::new(f32::INFINITY.to_bits()))),
            max: Arc::new(std::array::from_fn(|_| AtomicU32::new(f32::NEG_INFINITY.to_bits()))),
        }
    }

    fn reset(&self) {
        for slot in self.min.iter() {
            slot.store(f32::INFINITY.to_bits(), Ordering::Relaxed);
        }
        for slot in self.max.iter() {
            slot.store(f32::NEG_INFINITY.to_bits(), Ordering::Relaxed);
        }
    }

    #[inline]
    fn follow(current: f32, value: f32, sample_rate: f32, attack: bool) -> f32 {
        if !current.is_finite() {
            return value;
        }
        let time_ms = if attack { Self::ATTACK_MS } else { Self::RELEASE_MS };
        let coefficient = (-1.0 / (time_ms * 0.001 * sample_rate)).exp();
        value + coefficient * (current - value)
    }

    #[inline]
    fn update(&self, band: usize, value: f32, sample_rate: f32) {
        let current_min = f32::from_bits(self.min[band].load(Ordering::Relaxed));
        let new_min = Self::follow(current_min, value, sample_rate, value < current_min);
        self.min[band].store(new_min.to_bits(), Ordering::Relaxed);

        let current_max = f32::from_bits(self.max[band].load(Ordering::Relaxed));
        let new_max = Self::follow(current_max, value, sample_rate, value > current_max);
        self.max[band].store(new_max.to_bits(), Ordering::Relaxed);
    }
}

/// Per-channel, per-band DSP state.
struct ChannelBandState {
    envelope: EnvelopeFollower,
    floor: FloorTracker,
    gain: GainComputer,
}

impl ChannelBandState {
    fn new(sample_rate: f32) -> Self {
        Self {
            // ~3 ms fast detector: short enough to catch transients, long enough not to just
            // track individual sample zero-crossings.
            envelope: EnvelopeFollower::new(sample_rate, 3.0),
            floor: FloorTracker::new(),
            gain: GainComputer::new(),
        }
    }

    fn reset(&mut self) {
        self.envelope.reset();
        self.floor.reset();
        self.gain.reset();
    }
}

pub struct Bdr1 {
    params: Arc<Bdr1Params>,

    sample_rate: f32,
    crossovers: [CrossoverBank; MAX_CHANNELS],
    current_crossover_freqs: [f32; NUM_CROSSOVERS],
    /// Geometric-mean center frequency weighting (0..=1) used by HF Bias, one per processed band.
    band_hf_weights: [f32; NUM_PROCESSED_BANDS],

    channel_bands: [[ChannelBandState; NUM_PROCESSED_BANDS]; MAX_CHANNELS],

    /// Current gain reduction per band (dB, `<= 0.0`), shared with the editor for metering. Only
    /// updated while the editor is open. Doubles as the Range fader's *live* marker.
    gain_reduction_db: Arc<[AtomicU32; NUM_PROCESSED_BANDS]>,
    /// Current detected input level per band (dB), shared with the editor for the Threshold
    /// fader's *live* marker. Only updated while the editor is open.
    live_level_db: Arc<[AtomicU32; NUM_PROCESSED_BANDS]>,

    /// Display-rate smoothing applied on top of the (deliberately fast, ~3ms) detector envelope
    /// before it's published to the GUI. The fast envelope is correct for driving the gain
    /// computer, but reading it directly at redraw rate makes the live marker flicker/jitter
    /// rather than read as a meter. Kept separate per band, one-pole toward the raw value each
    /// sample.
    display_level_smooth: [f32; NUM_PROCESSED_BANDS],
    display_gr_smooth: [f32; NUM_PROCESSED_BANDS],

    /// Lowest/highest detected input level per band since the last reset, for the meter inside
    /// each Threshold fader.
    level_range: BandMeterRange,
    /// Lowest/highest gain reduction *magnitude* (a positive number, `0` = no reduction) applied
    /// per band since the last reset, for the meter inside each Range fader.
    gr_range: BandMeterRange,

    /// Set by the editor's "Reset" button to clear the adaptive noise floor back to its initial
    /// state, in case it drifted somewhere unhelpful. Only meaningful in Auto mode.
    reset_floor_requested: Arc<AtomicBool>,
}

impl Default for Bdr1 {
    fn default() -> Self {
        let sample_rate = 44_100.0;
        Self {
            params: Arc::new(Bdr1Params::default()),

            sample_rate,
            crossovers: Default::default(),
            // Deliberately not a valid frequency set: guarantees `update_filters()` performs a
            // real update (and doesn't skip it as a no-op) the first time it's called, since the
            // crossovers otherwise start out as identity (passthrough) filters.
            current_crossover_freqs: [0.0; NUM_CROSSOVERS],
            band_hf_weights: [0.0; NUM_PROCESSED_BANDS],

            channel_bands: std::array::from_fn(|_| {
                std::array::from_fn(|_| ChannelBandState::new(sample_rate))
            }),

            // Both use a genuine non-finite sentinel so the Range/Threshold faders' live meter
            // fill (which only draws once its value is finite) stays hidden until real audio has
            // actually been detected, instead of rendering a permanent fill at some placeholder
            // reading before anything has ever played. `NoiseCurve` (the Auto-mode curve, which
            // shares `gain_reduction_db`) treats non-finite explicitly as "0 dB, flat" itself.
            gain_reduction_db: Arc::new(std::array::from_fn(|_| {
                AtomicU32::new(f32::NEG_INFINITY.to_bits())
            })),
            live_level_db: Arc::new(std::array::from_fn(|_| {
                AtomicU32::new(f32::NEG_INFINITY.to_bits())
            })),
            display_level_smooth: [util::MINUS_INFINITY_DB; NUM_PROCESSED_BANDS],
            display_gr_smooth: [0.0; NUM_PROCESSED_BANDS],
            level_range: BandMeterRange::new(),
            gr_range: BandMeterRange::new(),
            reset_floor_requested: Arc::new(AtomicBool::new(false)),
        }
    }
}

/// Compute each band's center frequency (geometric mean of its edges) as a 0..=1 weighting used
/// by HF Bias: 0 at and below 1 kHz, ramping up to 1 four octaves above (16 kHz), matching
/// Denoiser Pro's "HF Bias" behavior above ~1 kHz.
fn compute_band_hf_weights(freqs: &[f32; NUM_CROSSOVERS]) -> [f32; NUM_PROCESSED_BANDS] {
    std::array::from_fn(|p| {
        let low = freqs[p];
        let high = freqs[p + 1];
        let center = (low * high).sqrt();
        (center / 1_000.0).log2().clamp(0.0, 4.0) / 4.0
    })
}

impl Plugin for Bdr1 {
    const NAME: &'static str = "BDR-1";
    const VENDOR: &'static str = "chmaha";
    const URL: &'static str = "https://github.com/chmaha/noise-reduction-plugin";
    const EMAIL: &'static str = "reaclassical@gmail.com";

    const VERSION: &'static str = env!("CARGO_PKG_VERSION");

    const AUDIO_IO_LAYOUTS: &'static [AudioIOLayout] = &[
        AudioIOLayout {
            main_input_channels: NonZeroU32::new(2),
            main_output_channels: NonZeroU32::new(2),
            ..AudioIOLayout::const_default()
        },
        AudioIOLayout {
            main_input_channels: NonZeroU32::new(1),
            main_output_channels: NonZeroU32::new(1),
            ..AudioIOLayout::const_default()
        },
    ];

    type SysExMessage = ();
    type BackgroundTask = ();

    fn params(&self) -> Arc<dyn Params> {
        self.params.clone()
    }

    fn editor(&mut self, _async_executor: AsyncExecutor<Self>) -> Option<Box<dyn Editor>> {
        editor::create(
            self.params.clone(),
            self.gain_reduction_db.clone(),
            self.live_level_db.clone(),
            self.level_range.clone(),
            self.gr_range.clone(),
            self.reset_floor_requested.clone(),
            self.params.editor_state.clone(),
        )
    }

    fn initialize(
        &mut self,
        _audio_io_layout: &AudioIOLayout,
        buffer_config: &BufferConfig,
        _context: &mut impl InitContext<Self>,
    ) -> bool {
        self.sample_rate = buffer_config.sample_rate;
        self.channel_bands = std::array::from_fn(|_| {
            std::array::from_fn(|_| ChannelBandState::new(self.sample_rate))
        });
        self.update_filters();

        true
    }

    fn reset(&mut self) {
        for crossover in &mut self.crossovers {
            crossover.reset();
        }
        for channel in &mut self.channel_bands {
            for band in channel {
                band.reset();
            }
        }
        // Otherwise the meters/curve would keep showing whatever they last computed before e.g.
        // playback stopped, which reads as a stuck/broken meter rather than "nothing playing
        // right now". Non-finite so the fader meters hide entirely (see the `Default` impl);
        // `NoiseCurve` treats this the same as `0 dB` (flat) itself.
        for slot in self.gain_reduction_db.iter() {
            slot.store(f32::NEG_INFINITY.to_bits(), Ordering::Relaxed);
        }
        for slot in self.live_level_db.iter() {
            slot.store(f32::NEG_INFINITY.to_bits(), Ordering::Relaxed);
        }
        self.level_range.reset();
        self.gr_range.reset();
    }

    fn process(
        &mut self,
        buffer: &mut Buffer,
        _aux: &mut AuxiliaryBuffers,
        context: &mut impl ProcessContext<Self>,
    ) -> ProcessStatus {
        self.process_buffer(buffer, context.transport().playing);
        ProcessStatus::Normal
    }
}

impl Bdr1 {
    /// The actual DSP, factored out of [`Plugin::process`] so it can be exercised directly in
    /// tests without needing a real `ProcessContext`. `playing` gates the meter/curve display
    /// atoms (not the DSP itself): while the host transport isn't playing, they're left untouched
    /// so the GUI holds its last reading instead of drifting down to whatever a continuous stream
    /// of silent buffers measures as (which some hosts keep feeding even while stopped).
    fn process_buffer(&mut self, buffer: &mut Buffer, playing: bool) {
        if self.params.bypass.value() {
            return;
        }

        self.update_filters();

        if self.reset_floor_requested.swap(false, Ordering::Relaxed) {
            for channel in &mut self.channel_bands {
                for band in channel {
                    band.floor.reset();
                }
            }
        }

        let sample_rate = self.sample_rate;
        let auto_mode = self.params.auto_mode.value();
        let slow = self.params.slow.value();
        let sensitivity = self.params.sensitivity.value();
        let hp_enabled = self.params.hp_enabled.value();
        let lp_enabled = self.params.lp_enabled.value();
        let hf_bias = self.params.hf_bias.value();
        let stereo_link = self.params.stereo_link.value() / 100.0;
        let mix = self.params.mix.value() / 100.0;
        let editor_open = self.params.editor_state.is_open() && playing;

        let band_settings: [(f32, f32); NUM_PROCESSED_BANDS] = std::array::from_fn(|p| {
            let band = &self.params.bands[p];
            (band.threshold.value(), band.range.value())
        });

        let mut displayed_gr = [0.0f32; NUM_PROCESSED_BANDS];

        for mut channel_samples in buffer.iter_samples() {
            let num_channels = channel_samples.len().min(MAX_CHANNELS);

            let mut samples = [0.0f32; MAX_CHANNELS];
            for (ch, sample) in channel_samples.iter_mut().enumerate().take(MAX_CHANNELS) {
                samples[ch] = *sample;
            }

            let mut bands = [[0.0f32; NUM_BANDS]; MAX_CHANNELS];
            for ch in 0..num_channels {
                bands[ch] = self.crossovers[ch].process(samples[ch]);
            }

            // `output_gain` is stored (and displayed) in dB, so it needs converting to a linear
            // multiplier before it can be applied to samples.
            let output_gain = util::db_to_gain(self.params.output_gain.smoothed.next());

            let mut wet = [0.0f32; MAX_CHANNELS];

            for p in 0..NUM_PROCESSED_BANDS {
                let band_idx = p + 1;
                let (threshold_db_param, range_db) = band_settings[p];
                let hf_offset = hf_bias * self.band_hf_weights[p];

                let combined_abs = if num_channels == 2 {
                    (bands[0][band_idx].abs() + bands[1][band_idx].abs()) * 0.5
                } else {
                    bands[0][band_idx].abs()
                };

                let mut max_gr_db = 0.0f32;
                let mut max_level_db = util::MINUS_INFINITY_DB;

                for ch in 0..num_channels {
                    let own_abs = bands[ch][band_idx].abs();
                    let blended_abs = own_abs + stereo_link * (combined_abs - own_abs);

                    let state = &mut self.channel_bands[ch][p];
                    let level_db = state.envelope.process_db(blended_abs);
                    max_level_db = max_level_db.max(level_db);

                    // Matching Denoiser Pro: Auto mode thresholds off a continuously-tracked
                    // per-band noise floor, with the Threshold param reinterpreted as a bias
                    // around THRESHOLD_BIAS_REFERENCE_DB (so its default means "no bias"), plus
                    // the global Sensitivity offset applied uniformly across all bands. Manual
                    // mode is a plain, fixed, user-set absolute threshold with no tracking at all.
                    let threshold_db = if auto_mode {
                        let floor_db = state.floor.process(level_db, sample_rate, slow);
                        floor_db + (threshold_db_param - THRESHOLD_BIAS_REFERENCE_DB) + sensitivity
                    } else {
                        threshold_db_param
                    };

                    let settings = BandDynamicsSettings {
                        threshold_db,
                        range_db,
                    };

                    let gain = state.gain.process(level_db + hf_offset, &settings, sample_rate);
                    bands[ch][band_idx] *= gain;

                    if editor_open {
                        max_gr_db = max_gr_db.min(state.gain.current_gain_db());
                        self.level_range.update(p, level_db, sample_rate);
                        // Stored with the same sign as the Range param's own scale (`<= 0.0` =
                        // reduction, matching Denoiser Pro's signed Range control), so the fader
                        // can map it directly with no sign flip.
                        self.gr_range.update(p, state.gain.current_gain_db(), sample_rate);
                    }
                }

                if editor_open {
                    self.display_level_smooth[p] = display_smooth(
                        self.display_level_smooth[p],
                        max_level_db,
                        sample_rate,
                    );
                    self.live_level_db[p]
                        .store(self.display_level_smooth[p].to_bits(), Ordering::Relaxed);
                }

                if editor_open {
                    self.display_gr_smooth[p] =
                        display_smooth(self.display_gr_smooth[p], max_gr_db, sample_rate);
                    displayed_gr[p] = self.display_gr_smooth[p];
                }
            }

            // Matching Denoiser Pro: without HP/LP enabled, content below Low Freq / above High
            // Freq is simply the two outer (unprocessed) bands, left alone. With it enabled,
            // that band is muted instead, cutting that content out entirely. HP and LP are
            // independent, unlike the combined toggle this used to be.
            let low_gain = if hp_enabled { 0.0 } else { 1.0 };
            let high_gain = if lp_enabled { 0.0 } else { 1.0 };
            for ch in 0..num_channels {
                bands[ch][0] *= low_gain;
                bands[ch][NUM_BANDS - 1] *= high_gain;

                wet[ch] = bands[ch].iter().sum();
            }

            for (ch, sample) in channel_samples.iter_mut().enumerate().take(MAX_CHANNELS) {
                let mixed = samples[ch] * (1.0 - mix) + wet[ch] * mix;
                *sample = mixed * output_gain;
            }
        }

        if editor_open {
            for (slot, value) in self.gain_reduction_db.iter().zip(displayed_gr) {
                slot.store(value.to_bits(), Ordering::Relaxed);
            }
        }
    }

    fn update_filters(&mut self) {
        let low = self.params.low_freq.smoothed.next();
        let high = self.params.high_freq.smoothed.next();
        let freqs = crossover_frequencies(low, high);

        if freqs != self.current_crossover_freqs
            || self.params.low_freq.smoothed.is_smoothing()
            || self.params.high_freq.smoothed.is_smoothing()
        {
            for crossover in &mut self.crossovers {
                crossover.update(self.sample_rate, freqs);
            }
            self.band_hf_weights = compute_band_hf_weights(&freqs);
            self.current_crossover_freqs = freqs;
        }
    }
}

impl ClapPlugin for Bdr1 {
    const CLAP_ID: &'static str = "com.chmaha.bdr-1";
    const CLAP_DESCRIPTION: Option<&'static str> =
        Some("Broadband multiband noise reduction with adaptive auto mode");
    const CLAP_MANUAL_URL: Option<&'static str> = Some(Self::URL);
    const CLAP_SUPPORT_URL: Option<&'static str> = None;
    const CLAP_FEATURES: &'static [ClapFeature] = &[
        ClapFeature::AudioEffect,
        ClapFeature::Stereo,
        ClapFeature::Mono,
        ClapFeature::Restoration,
        ClapFeature::Utility,
    ];
}

impl Vst3Plugin for Bdr1 {
    const VST3_CLASS_ID: [u8; 16] = *b"Bdr1DenoiserRvdH";
    const VST3_SUBCATEGORIES: &'static [Vst3SubCategory] =
        &[Vst3SubCategory::Fx, Vst3SubCategory::Restoration];
}

nih_export_clap!(Bdr1);
nih_export_vst3!(Bdr1);

#[cfg(test)]
mod tests {
    use super::*;

    fn rms(samples: &[f32]) -> f32 {
        (samples.iter().map(|x| x * x).sum::<f32>() / samples.len() as f32).sqrt()
    }

    /// Real hosts reset every parameter's smoother to its default value as part of loading the
    /// plugin, before the first `process()` call. Do the same here so this test reflects real
    /// usage instead of nih-plug's internal "uninitialized smoother" representation (0.0).
    fn reset_smoothers_to_defaults(params: &Bdr1Params) {
        params.low_freq.smoothed.reset(params.low_freq.default_plain_value());
        params.high_freq.smoothed.reset(params.high_freq.default_plain_value());
        params.output_gain.smoothed.reset(params.output_gain.default_plain_value());
    }

    #[test]
    fn passes_audio_through_by_default() {
        let mut plugin = Bdr1::default();
        plugin.sample_rate = 44_100.0;
        plugin.channel_bands =
            std::array::from_fn(|_| std::array::from_fn(|_| ChannelBandState::new(44_100.0)));
        reset_smoothers_to_defaults(&plugin.params);
        plugin.update_filters();

        let num_samples = 4096;
        let mut left: Vec<f32> = (0..num_samples)
            .map(|i| {
                let t = i as f32 / 44_100.0;
                (2.0 * std::f32::consts::PI * 1000.0 * t).sin() * 0.5
            })
            .collect();
        let mut right = left.clone();

        let input_rms = rms(&left);

        let mut buffer = Buffer::default();
        unsafe {
            buffer.set_slices(num_samples, |output_slices| {
                *output_slices = vec![left.as_mut_slice(), right.as_mut_slice()];
            });
        }

        plugin.process_buffer(&mut buffer, true);

        let output_rms = rms(&left);
        let right_output_rms = rms(&right);

        println!("input rms = {input_rms}, output rms = {output_rms}");

        assert!(
            output_rms > input_rms * 0.1,
            "expected audio to pass through mostly intact, got input_rms={input_rms} \
             output_rms={output_rms}"
        );
        assert!(
            (output_rms - right_output_rms).abs() < 1e-4,
            "left/right channels diverged unexpectedly: {output_rms} vs {right_output_rms}"
        );
    }

    #[test]
    fn silence_gives_uniform_gain_reduction_across_bands() {
        let mut plugin = Bdr1::default();
        plugin.sample_rate = 44_100.0;
        plugin.channel_bands =
            std::array::from_fn(|_| std::array::from_fn(|_| ChannelBandState::new(44_100.0)));
        reset_smoothers_to_defaults(&plugin.params);
        plugin.update_filters();

        // Enough silent samples for attack/release to fully settle.
        let num_samples = 44_100 / 2;
        let mut left = vec![0.0f32; num_samples];
        let mut right = vec![0.0f32; num_samples];

        let mut buffer = Buffer::default();
        unsafe {
            buffer.set_slices(num_samples, |output_slices| {
                *output_slices = vec![left.as_mut_slice(), right.as_mut_slice()];
            });
        }

        plugin.process_buffer(&mut buffer, true);

        let internal_gr_db: Vec<f32> = plugin.channel_bands[0]
            .iter()
            .map(|band| band.gain.current_gain_db())
            .collect();
        println!("internal gain_db per band (channel 0, auto mode) = {internal_gr_db:?}");

        let first = internal_gr_db[0];
        for (i, &gr) in internal_gr_db.iter().enumerate() {
            assert!(
                (gr - first).abs() < 0.01,
                "expected uniform gain reduction across bands for silence with all-default \
                 params, band 0 = {first}, band {i} = {gr}"
            );
        }
    }
}
