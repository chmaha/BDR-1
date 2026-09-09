use nih_plug::debug::*;
use nih_plug::prelude::{Editor, Param};
use nih_plug_vizia::vizia::prelude::*;
use nih_plug_vizia::vizia::vg;
use nih_plug_vizia::widgets::*;
use nih_plug_vizia::{assets, create_vizia_editor, ViziaState, ViziaTheming};
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::Arc;

mod noise_curve;
mod vertical_fader;

use crate::crossover::NUM_PROCESSED_BANDS;
use crate::params::{Bdr1Params, RANGE_LIMITS, THRESHOLD_LIMITS};
use crate::BandMeterRange;
use noise_curve::{tick_positions, NoiseCurve, GR_AXIS_TICKS};
use vertical_fader::VerticalFader;

const WINDOW_WIDTH: u32 = 920;
// Tuned so Auto mode's fixed-height content (header + 280px curve panel + the single combined
// controls panel) leaves a bottom gap matching `.root`'s 20px `child-space` on the other three
// sides. Manual mode's slider area (`.band-grid`, `height: 1s`) just flexes to fill whatever's
// left of this same window height, so it needs no separate tuning.
const WINDOW_HEIGHT: u32 = 553;

/// "Nice" tick values for the dB axis columns flanking the band grid.
const THRESHOLD_TICKS: [i32; 8] = [0, -20, -40, -60, -80, -100, -120, -140];
const RANGE_TICKS: [i32; 6] = [6, 0, -6, -12, -18, -24];

#[derive(Debug)]
enum AppEvent {
    ToggleAbout,
}

#[derive(Lens, Clone)]
pub(crate) struct Data {
    pub(crate) params: Arc<Bdr1Params>,
    show_about: bool,
}

impl Model for Data {
    fn event(&mut self, _cx: &mut EventContext, event: &mut Event) {
        event.map(|app_event, _| match app_event {
            AppEvent::ToggleAbout => self.show_about = !self.show_about,
        });
    }
}

pub(crate) fn default_state() -> Arc<ViziaState> {
    ViziaState::new(|| (WINDOW_WIDTH, WINDOW_HEIGHT))
}

pub(crate) fn create(
    params: Arc<Bdr1Params>,
    gain_reduction_db: Arc<[AtomicU32; NUM_PROCESSED_BANDS]>,
    live_level_db: Arc<[AtomicU32; NUM_PROCESSED_BANDS]>,
    level_range: BandMeterRange,
    gr_range: BandMeterRange,
    reset_floor_requested: Arc<AtomicBool>,
    editor_state: Arc<ViziaState>,
) -> Option<Box<dyn Editor>> {
    create_vizia_editor(editor_state, ViziaTheming::Custom, move |cx, _| {
        assets::register_noto_sans_light(cx);
        assets::register_noto_sans_thin(cx);
        assets::register_noto_sans_regular(cx);
        assets::register_noto_sans_bold(cx);

        // Give every label an explicit, known-good font instead of falling back to whatever
        // cosmic-text finds on the system, which can render inconsistently (or blurrily) if the
        // fallback it picks isn't hinted well at small sizes.
        cx.set_default_font(&[assets::NOTO_SANS]);

        if let Err(err) = cx.add_stylesheet(include_style!("src/editor/theme.css")) {
            nih_error!("Failed to load stylesheet: {err:?}");
        }

        Data {
            params: params.clone(),
            show_about: false,
        }
        .build(cx);

        let reset_floor_requested = reset_floor_requested.clone();
        let level_range = level_range.clone();
        let gr_range = gr_range.clone();
        ZStack::new(cx, |cx| {
            VStack::new(cx, |cx| {
                header(cx);

                let gain_reduction_db = gain_reduction_db.clone();
                let live_level_db = live_level_db.clone();
                let reset_floor_requested = reset_floor_requested.clone();
                let level_range = level_range.clone();
                let gr_range = gr_range.clone();
                Binding::new(
                    cx,
                    Data::params.map(|p| p.auto_mode.value()),
                    move |cx, is_auto| {
                        if is_auto.get(cx) {
                            curve_with_axis(cx, gain_reduction_db.clone());
                            auto_controls(cx, reset_floor_requested.clone());
                        } else {
                            global_controls(cx);
                            let gain_reduction_db = gain_reduction_db.clone();
                            let live_level_db = live_level_db.clone();
                            let level_range = level_range.clone();
                            let gr_range = gr_range.clone();
                            // The bordered/background box lives on this outer wrapper, not on
                            // `ScrollView` or the `manual_controls` HStack inside it: `ScrollView`
                            // reserves its own width for a scrollbar track, so a `width: 1s` box
                            // *inside* it ends up narrower than one that isn't - which is why this
                            // panel used to be visibly narrower than `controls-panel` above it.
                            VStack::new(cx, |cx| {
                                ScrollView::new(cx, 0.0, 0.0, false, true, move |cx| {
                                    manual_controls(
                                        cx,
                                        gain_reduction_db,
                                        live_level_db,
                                        level_range,
                                        gr_range,
                                    );
                                })
                                .class("band-scroll");
                            })
                            .class("band-grid");
                        }
                    },
                );
            })
            .class("root");

            Binding::new(cx, Data::show_about, |cx, show_about| {
                if show_about.get(cx) {
                    about_overlay(cx);
                }
            });

            ResizeHandle::new(cx);
        });
    })
}

/// The live gain-reduction curve (Auto mode only), with a "GAIN REDUCTION" heading (so the panel
/// reads as "a graph" even when there's nothing to show yet) and frequency axis ticks in their
/// own row below the curve, on a fixed 20 Hz - 20 kHz scale that never moves.
///
/// The ticks are a genuinely separate row placed *after* the curve in normal top-to-bottom flow,
/// deliberately not absolute/self-directed positioning: that was tried three times (plain
/// `bottom`, `bottom` + `position-type: self-directed` on the label itself, then again with an
/// explicitly full-size self-directed wrapper) and kept resolving against the wrong frame of
/// reference. Plain document flow can't get this wrong.
fn curve_with_axis(cx: &mut Context, gain_reduction_db: Arc<[AtomicU32; NUM_PROCESSED_BANDS]>) {
    VStack::new(cx, |cx| {
        HStack::new(cx, |cx| {
            db_axis(cx, &GR_AXIS_TICKS, true);

            ZStack::new(cx, |cx| {
                NoiseCurve::new(cx, Data::params.get(cx), gain_reduction_db)
                    .class("noise-curve")
                    .width(Percentage(100.0))
                    .height(Percentage(100.0));

                Label::new(cx, "GAIN REDUCTION")
                    .class("curve-heading")
                    .hoverable(false);
            })
            .class("curve-plot");
        })
        .class("curve-row");

        HStack::new(cx, |cx| {
            for (_, label) in tick_positions() {
                Label::new(cx, &label).class("axis-tick").hoverable(false);
            }
        })
        .class("axis-row");
    })
    .class("curve-panel");
}

fn about_overlay(cx: &mut Context) {
    ZStack::new(cx, |cx| {
        Element::new(cx)
            .class("about-backdrop")
            .on_mouse_down(|cx, _| cx.emit(AppEvent::ToggleAbout));

        VStack::new(cx, |cx| {
            Label::new(cx, "BDR-1")
                .font_family(vec![FamilyOwned::Name(String::from(assets::NOTO_SANS))])
                .font_weight(FontWeightKeyword::Thin)
                .class("about-title");
            Label::new(cx, "Broadband Denoise & Restoration").class("about-subtitle");
            Label::new(cx, &format!("Version {}", env!("CARGO_PKG_VERSION"))).class("about-line");
            Label::new(cx, "\u{00A9} 2026 Acoustic Alchemy. All rights reserved.")
                .class("about-copyright");
            Label::new(cx, "DSP: Christopher Hampson").class("about-line");
            Label::new(cx, "GUI: Chloe Roux").class("about-line");

            Label::new(cx, "Close")
                .class("about-close")
                .on_mouse_down(|cx, _| {
                    cx.emit(AppEvent::ToggleAbout);
                });
        })
        .class("about-card");
    })
    .class("about-overlay");
}

fn header(cx: &mut Context) {
    HStack::new(cx, |cx| {
        HStack::new(cx, |cx| {
            Label::new(cx, "BDR-1")
                .font_family(vec![FamilyOwned::Name(String::from(assets::NOTO_SANS))])
                .font_weight(FontWeightKeyword::Thin)
                .class("title");
            // Wrapped so the subtitle can be pinned to the bottom of the (taller) title's own
            // row, regardless of how the two fonts' line boxes compare.
            VStack::new(cx, |cx| {
                Label::new(cx, "Broadband Denoise & Restoration").class("subtitle");
            })
            .height(Stretch(1.0))
            .child_top(Stretch(1.0));
        })
        .class("title-block");

        HStack::new(cx, |cx| {
            mode_toggle(cx);
            ParamButton::new(cx, Data::params, |p| &p.bypass)
                .for_bypass()
                .with_label("BYPASS");
            Label::new(cx, "i")
                .class("about-toggle")
                .on_mouse_down(|cx, _| cx.emit(AppEvent::ToggleAbout));
        })
        .class("header-buttons");
    })
    .class("header");
}

/// A two-state AUTO/MANUAL toggle. This can't just be a [`ParamButton`] with a fixed label
/// because the label itself needs to reflect which state is active.
fn mode_toggle(cx: &mut Context) {
    Label::new(
        cx,
        Data::params.map(|p| {
            if p.auto_mode.value() {
                "AUTO".to_string()
            } else {
                "MANUAL".to_string()
            }
        }),
    )
    .class("mode-button")
    .toggle_class("checked", Data::params.map(|p| p.auto_mode.value()))
    .on_mouse_down(|cx, _| {
        let params = Data::params.get(cx);
        let new_value = !params.auto_mode.value();
        cx.emit(ParamEvent::BeginSetParameter(&params.auto_mode).upcast());
        cx.emit(ParamEvent::SetParameter(&params.auto_mode, new_value).upcast());
        cx.emit(ParamEvent::EndSetParameter(&params.auto_mode).upcast());
    });
}

fn labeled_param<P, FMap>(cx: &mut Context, label: &str, params_to_param: FMap)
where
    P: Param + 'static,
    FMap: Fn(&Arc<Bdr1Params>) -> &P + Copy + 'static,
{
    VStack::new(cx, |cx| {
        Label::new(cx, label).class("param-label");
        ParamSlider::new(cx, Data::params, params_to_param).set_style(ParamSliderStyle::FromLeft);
    })
    .class("param-cell");
}

fn global_controls_row(cx: &mut Context) {
    HStack::new(cx, |cx| {
        labeled_param(cx, "Low Freq", |p| &p.low_freq);
        labeled_param(cx, "High Freq", |p| &p.high_freq);
        VStack::new(cx, |cx| {
            // No separate label: ParamButton already shows the param's own name ("HP") as its
            // button text. This blank spacer just keeps it vertically aligned with the sliders
            // in the other cells, which do need a label above them.
            Label::new(cx, " ").class("param-label");
            ParamButton::new(cx, Data::params, |p| &p.hp_enabled);
        })
        .class("param-cell");
        VStack::new(cx, |cx| {
            Label::new(cx, " ").class("param-label");
            ParamButton::new(cx, Data::params, |p| &p.lp_enabled);
        })
        .class("param-cell");
        labeled_param(cx, "HF Bias", |p| &p.hf_bias);
        labeled_param(cx, "St. Link", |p| &p.stereo_link);
        labeled_param(cx, "Mix", |p| &p.mix);
        labeled_param(cx, "Output", |p| &p.output_gain);
    })
    .class("controls-row");
}

/// Manual mode's standalone box: just this one row, with its own border/background.
fn global_controls(cx: &mut Context) {
    VStack::new(cx, |cx| {
        global_controls_row(cx);
    })
    .class("controls-panel");
}

/// Auto mode is meant to be hands-off, so this stays fairly sparse: an adaptiveness speed toggle,
/// a way to force a fresh read of the noise floor, and a Sensitivity slider - the one macro
/// control for "how much to trust the detector", since the *amount* of correction to apply is a
/// taste call no algorithm can correctly infer, even though the noise floor detection itself is
/// fully automatic.
fn auto_controls_row(cx: &mut Context, reset_floor_requested: Arc<AtomicBool>) {
    HStack::new(cx, |cx| {
        VStack::new(cx, |cx| {
            // Blank spacer, not a "Slow" label: ParamButton already shows the param's own name.
            // Keeps this aligned with Reset and Sensitivity, which also sit below a spacer/label
            // row of the same height.
            Label::new(cx, " ").class("param-label");
            ParamButton::new(cx, Data::params, |p| &p.slow);
        })
        .class("param-cell");
        VStack::new(cx, |cx| {
            Label::new(cx, " ").class("param-label");
            Label::new(cx, "Reset")
                .class("reset-button")
                .on_mouse_down(move |_, _| {
                    reset_floor_requested.store(true, Ordering::Relaxed);
                });
        })
        .class("param-cell");
        labeled_param(cx, "Sensitivity", |p| &p.sensitivity);
    })
    .class("controls-row");
}

/// Auto mode combines both rows into a single boxed panel (rather than `global_controls` and a
/// separate `auto_controls` box stacked below it) - two side-by-side rows sharing one
/// border/background reads as one control surface instead of two disconnected ones.
fn auto_controls(cx: &mut Context, reset_floor_requested: Arc<AtomicBool>) {
    VStack::new(cx, |cx| {
        global_controls_row(cx);
        auto_controls_row(cx, reset_floor_requested);
    })
    .class("controls-panel");
}

/// A draggable control that nudges every band's Threshold (or Range) by the same amount at once,
/// matching the "triangle" control on Denoiser Pro's fader banks - the replacement for a separate
/// global Sensitivity knob. Deliberately a drag gesture rather than click-to-increment buttons.
struct NudgeDrag {
    is_threshold: bool,
    drag_active: bool,
    start_y: f32,
    start_values: [f32; NUM_PROCESSED_BANDS],
}

impl NudgeDrag {
    fn new(cx: &mut Context, is_threshold: bool) -> Handle<'_, Self> {
        Self {
            is_threshold,
            drag_active: false,
            start_y: 0.0,
            start_values: [0.0; NUM_PROCESSED_BANDS],
        }
        .build(cx, |_| {})
    }

    fn param<'p>(&self, params: &'p Bdr1Params, band: usize) -> &'p nih_plug::prelude::FloatParam {
        if self.is_threshold {
            &params.bands[band].threshold
        } else {
            &params.bands[band].range
        }
    }
}

impl View for NudgeDrag {
    fn element(&self) -> Option<&'static str> {
        Some("nudge-drag")
    }

    fn event(&mut self, cx: &mut EventContext, event: &mut Event) {
        event.map(|window_event, meta| match window_event {
            WindowEvent::MouseDown(MouseButton::Left) => {
                self.drag_active = true;
                cx.capture();
                cx.set_active(true);
                self.start_y = cx.mouse().cursory;

                let params = Data::params.get(cx);
                for band in 0..NUM_PROCESSED_BANDS {
                    let param = self.param(&params, band);
                    self.start_values[band] = param.value();
                    cx.emit(ParamEvent::BeginSetParameter(param).upcast());
                }

                meta.consume();
            }
            WindowEvent::MouseMove(_x, y) => {
                if self.drag_active {
                    // Up increases, matching fader direction. ~0.2 dB per pixel.
                    let delta_db = (self.start_y - *y) * 0.2;
                    let (min, max) = if self.is_threshold {
                        THRESHOLD_LIMITS
                    } else {
                        RANGE_LIMITS
                    };

                    let params = Data::params.get(cx);
                    for band in 0..NUM_PROCESSED_BANDS {
                        let param = self.param(&params, band);
                        let new_value = (self.start_values[band] + delta_db).clamp(min, max);
                        cx.emit(ParamEvent::SetParameter(param, new_value).upcast());
                    }

                    meta.consume();
                }
            }
            WindowEvent::MouseUp(MouseButton::Left) => {
                if self.drag_active {
                    self.drag_active = false;
                    cx.release();
                    cx.set_active(false);

                    let params = Data::params.get(cx);
                    for band in 0..NUM_PROCESSED_BANDS {
                        cx.emit(ParamEvent::EndSetParameter(self.param(&params, band)).upcast());
                    }

                    meta.consume();
                }
            }
            WindowEvent::MouseDoubleClick(MouseButton::Left) => {
                // Reset all bands back to their default value together.
                let params = Data::params.get(cx);
                for band in 0..NUM_PROCESSED_BANDS {
                    let param = self.param(&params, band);
                    cx.emit(ParamEvent::BeginSetParameter(param).upcast());
                    cx.emit(
                        ParamEvent::SetParameterNormalized(param, param.default_normalized_value())
                            .upcast(),
                    );
                    cx.emit(ParamEvent::EndSetParameter(param).upcast());
                }

                meta.consume();
            }
            _ => {}
        });
    }

    fn draw(&self, cx: &mut DrawContext, canvas: &mut Canvas) {
        let bounds = cx.bounds();
        if bounds.w == 0.0 || bounds.h == 0.0 {
            return;
        }

        let opacity = cx.opacity();
        let mut color: vg::Color = cx.border_color().into();
        color.set_alphaf(color.a * opacity);
        let paint = vg::Paint::color(color);

        // A small, fixed-size icon centered in the (tall, easy-to-grab) hit area - not scaled to
        // fill it, which is what made these comically elongated before.
        let side = 14.0f32;
        let tri_h = side * 0.866; // equilateral triangle height = side * sqrt(3)/2
        let gap = 3.0f32;

        let cx_mid = bounds.x + bounds.w / 2.0;
        let cy_mid = bounds.y + bounds.h / 2.0;
        let half_w = side / 2.0;

        // Simple equilateral up-pointing triangle above center, down-pointing below - evoking a
        // draggable up/down handle.
        let mut up = vg::Path::new();
        up.move_to(cx_mid, cy_mid - gap - tri_h);
        up.line_to(cx_mid - half_w, cy_mid - gap);
        up.line_to(cx_mid + half_w, cy_mid - gap);
        up.close();
        canvas.fill_path(&up, &paint);

        let mut down = vg::Path::new();
        down.move_to(cx_mid, cy_mid + gap + tri_h);
        down.line_to(cx_mid - half_w, cy_mid + gap);
        down.line_to(cx_mid + half_w, cy_mid + gap);
        down.close();
        canvas.fill_path(&down, &paint);
    }
}

/// `align_right`: whether the tick numbers should hug the right edge of the (possibly wider than
/// they need, e.g. to fit a heading above) column, rather than sit centered - so they land close
/// to whatever they're labeling on that side, instead of floating in the middle of the gap.
fn db_axis(cx: &mut Context, values: &[i32], align_right: bool) {
    VStack::new(cx, |cx| {
        for v in values {
            Label::new(cx, &v.to_string()).class("fader-axis-tick");
        }
    })
    .class("fader-axis")
    .class(if align_right { "align-right" } else { "align-left" });
}

/// A tick-label axis meant to sit flush next to the band grid's faders, evenly spaced over the
/// *fader's own travel*, not the whole column. A plain [`db_axis`] spread across the whole grid
/// height doesn't line up: each `band-column` has a frequency title above its fader, which eats
/// into its height and pushes the actual fader down from the column's top edge. This mirrors that
/// exact skeleton (same classes, so the same heights) so its own tick column ends up covering
/// precisely the same vertical span the real faders travel over, however that span happens to be
/// sized. `heading` replaces the blank name-row spacer with a real label ("Threshold (dB)"/"Range
/// (dB)"), since this row doesn't need to match anything else's width the way the per-band name
/// labels do.
fn fader_axis_column(cx: &mut Context, values: &[i32], heading: &str, align_right: bool) {
    VStack::new(cx, |cx| {
        Label::new(cx, " ").class("band-label");

        Label::new(cx, heading).class("fader-name-label");

        db_axis(cx, values, align_right);
    })
    .class("axis-column");
}

fn manual_controls(
    cx: &mut Context,
    gain_reduction_db: Arc<[AtomicU32; NUM_PROCESSED_BANDS]>,
    live_level_db: Arc<[AtomicU32; NUM_PROCESSED_BANDS]>,
    level_range: BandMeterRange,
    gr_range: BandMeterRange,
) {
    HStack::new(cx, |cx| {
        VStack::new(cx, |cx| {
            Label::new(cx, "All").class("param-label");
            NudgeDrag::new(cx, true).class("nudge-drag");
        })
        .class("nudge-column");

        fader_axis_column(cx, &THRESHOLD_TICKS, "Threshold (dB)", true);

        Binding::new(
            cx,
            Data::params.map(|p| (p.low_freq.value(), p.high_freq.value())),
            move |cx, freq_range| {
                let (low, high) = freq_range.get(cx);
                let label_freqs = band_label_freqs(low, high);
                for index in 0..NUM_PROCESSED_BANDS {
                    band_column(
                        cx,
                        index,
                        label_freqs[index],
                        gain_reduction_db.clone(),
                        live_level_db.clone(),
                        level_range.clone(),
                        gr_range.clone(),
                    );
                }
            },
        );

        fader_axis_column(cx, &RANGE_TICKS, "Range (dB)", false);

        VStack::new(cx, |cx| {
            Label::new(cx, "All").class("param-label");
            NudgeDrag::new(cx, false).class("nudge-drag");
        })
        .class("nudge-column");
    })
    .class("band-row");
}

/// One reference frequency label per band: `NUM_PROCESSED_BANDS` points evenly spaced in
/// log-frequency across the *whole* Low..High range (5 equal ratio gaps for 6 bands), matching
/// Denoiser Pro's displayed numbers (e.g. 25/91/331/1.2k/4.4k/16k for 25 Hz..16 kHz) exactly.
///
/// This is deliberately independent of `crossover_frequencies` (the actual DSP split points,
/// which need an extra point to carve out the two outer passthrough bands, and so land at
/// slightly different frequencies). Verified numerically that Bertom's displayed numbers can't
/// be reproduced by any evenly-spaced *crossover* point set for a standard N-points-to-N+1-bands
/// tree; they only come out right as independent per-band reference labels like this.
fn band_label_freqs(low: f32, high: f32) -> [f32; NUM_PROCESSED_BANDS] {
    let low = low.max(1.0);
    let high = high.max(low * 1.01);
    let log_low = low.ln();
    let log_high = high.ln();
    std::array::from_fn(|i| {
        let t = i as f32 / (NUM_PROCESSED_BANDS - 1) as f32;
        (log_low + (log_high - log_low) * t).exp()
    })
}

fn format_freq(hz: f32) -> String {
    if hz >= 1_000.0 {
        format!("{:.1}k", hz / 1_000.0)
    } else {
        format!("{hz:.0}")
    }
}

#[allow(clippy::too_many_arguments)]
fn band_column(
    cx: &mut Context,
    index: usize,
    low_edge_hz: f32,
    gain_reduction_db: Arc<[AtomicU32; NUM_PROCESSED_BANDS]>,
    live_level_db: Arc<[AtomicU32; NUM_PROCESSED_BANDS]>,
    level_range: BandMeterRange,
    gr_range: BandMeterRange,
) {
    VStack::new(cx, |cx| {
        Label::new(cx, &format_freq(low_edge_hz)).class("band-label");

        HStack::new(cx, |cx| {
            Label::new(cx, "Thres.").class("fader-name-label").width(Pixels(24.0));
            Label::new(cx, "Range").class("fader-name-label").width(Pixels(24.0));
        })
        .class("fader-name-row");

        // Deliberately flat: `VerticalFader` sits directly in `fader-pair` with no wrapping
        // per-column `VStack` (that was tried, to attach the "Thres."/"Range" labels right above
        // each fader, but it broke drag/click hit-testing down to roughly the handle's own
        // painted circle instead of the fader's full height - nesting `height: Stretch(1.0)`
        // another level down through an `auto`-width `VStack` didn't propagate the way `1s` does
        // one level up. The name labels now live in their own row above instead.
        //
        // `height(Percentage(100.0))` here, not `Stretch(1.0)`: `Stretch` is a *cross-axis*
        // request for a child of this `HStack` (whose main axis is horizontal), and for a custom,
        // childless `View` that never resolved reliably - the actual layout/hit-test height ended
        // up hugging something close to the handle's own size rather than the full row, which is
        // why hovering (and, less consistently, dragging) only worked near wherever the dot
        // happened to currently be instead of anywhere along the track. `Percentage` resolves
        // directly against the parent's already-known height instead of going through stretch's
        // flexible-space distribution, which is what `NoiseCurve` already relies on successfully
        // elsewhere in this file.
        HStack::new(cx, |cx| {
            VerticalFader::new(
                cx,
                Data::params,
                move |p: &Arc<Bdr1Params>| &p.bands[index].threshold,
                level_range.min.clone(),
                level_range.max.clone(),
                live_level_db.clone(),
                false,
                index,
            )
            .class("vertical-fader")
            .width(Pixels(24.0))
            .height(Percentage(100.0));

            VerticalFader::new(
                cx,
                Data::params,
                move |p: &Arc<Bdr1Params>| &p.bands[index].range,
                gr_range.min.clone(),
                gr_range.max.clone(),
                gain_reduction_db.clone(),
                true,
                index,
            )
            .class("vertical-fader")
            .width(Pixels(24.0))
            .height(Percentage(100.0));
        })
        .class("fader-pair");
    })
    .class("band-column");
}
