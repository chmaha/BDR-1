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
use crate::params::{Bdr1Params, BIAS_LIMITS, RANGE_LIMITS, THRESHOLD_LIMITS};
use crate::BandMeterRange;
use noise_curve::{tick_positions, NoiseCurve, GR_AXIS_TICKS};
use vertical_fader::VerticalFader;

const WINDOW_WIDTH: u32 = 1040;

const WINDOW_HEIGHT: u32 = 833;

const THRESHOLD_TICKS: [i32; 8] = [0, -20, -40, -60, -80, -100, -120, -140];
const RANGE_TICKS: [i32; 6] = [6, 0, -6, -12, -18, -24];

const BIAS_TICKS: [i32; 7] = [24, 16, 8, 0, -8, -16, -24];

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

        cx.set_default_font(&[assets::NOTO_SANS]);

        if let Err(err) = cx.add_stylesheet(include_style!("src/editor/theme.css")) {
            nih_error!("Failed to load stylesheet: {err:?}");
        }

        Data {
            params: params.clone(),
            show_about: false,
        }
        .build(cx);

        ZStack::new(cx, |cx| {
            VStack::new(cx, |cx| {
                header(cx);

                curve_with_axis(cx, gain_reduction_db.clone());

                manual_top_controls(cx, reset_floor_requested.clone());

                VStack::new(cx, |cx| {
                    let gain_reduction_db = gain_reduction_db.clone();
                    let live_level_db = live_level_db.clone();
                    let level_range = level_range.clone();
                    let gr_range = gr_range.clone();
                    ScrollView::new(cx, 0.0, 0.0, false, true, move |cx| {
                        manual_controls(
                            cx,
                            gain_reduction_db.clone(),
                            live_level_db.clone(),
                            level_range.clone(),
                            gr_range.clone(),
                        );
                    })
                    .class("band-scroll");
                })
                .class("band-grid");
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

fn curve_with_axis(cx: &mut Context, gain_reduction_db: Arc<[AtomicU32; NUM_PROCESSED_BANDS]>) {
    VStack::new(cx, |cx| {
        HStack::new(cx, |cx| {
            db_axis(cx, &GR_AXIS_TICKS, true);

            NoiseCurve::new(cx, Data::params.get(cx), gain_reduction_db)
                .class("noise-curve")
                .class("curve-plot");
        })
        .class("curve-row");

        HStack::new(cx, |cx| {
            for (_, label) in tick_positions() {
                Label::new(cx, &label).class("axis-tick").hoverable(false);
            }
        })
        .class("axis-row");

        Label::new(cx, "GAIN REDUCTION").class("curve-heading").hoverable(false);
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

            VStack::new(cx, |cx| {
                Label::new(cx, "Broadband Denoise & Restoration").class("subtitle");
            })
            .height(Stretch(1.0))
            .child_top(Stretch(1.0));
        })
        .class("title-block");

        HStack::new(cx, |cx| {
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

fn global_controls_row(cx: &mut Context, show_adaptive: bool) {
    HStack::new(cx, |cx| {
        labeled_param(cx, "Low Freq", |p| &p.low_freq);
        labeled_param(cx, "High Freq", |p| &p.high_freq);
        VStack::new(cx, |cx| {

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
        if show_adaptive {
            VStack::new(cx, |cx| {
                Label::new(cx, " ").class("param-label");
                ParamButton::new(cx, Data::params, |p| &p.adaptive);
            })
            .class("param-cell");
        }
    })
    .class("controls-row");
}

fn adaptive_controls_row(cx: &mut Context, reset_floor_requested: Arc<AtomicBool>) {
    HStack::new(cx, |cx| {
        VStack::new(cx, |cx| {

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
    })
    .class("controls-row")
    .toggle_class("inactive", Data::params.map(|p| !p.adaptive.value()));
}

fn manual_top_controls(cx: &mut Context, reset_floor_requested: Arc<AtomicBool>) {
    VStack::new(cx, |cx| {
        global_controls_row(cx, true);
        adaptive_controls_row(cx, reset_floor_requested);
    })
    .class("controls-panel");
}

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
            if params.adaptive.value() {
                &params.bands[band].threshold_bias
            } else {
                &params.bands[band].threshold
            }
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

                    let delta_db = (self.start_y - *y) * 0.2;
                    let params = Data::params.get(cx);
                    let (min, max) = if self.is_threshold {
                        if params.adaptive.value() {
                            BIAS_LIMITS
                        } else {
                            THRESHOLD_LIMITS
                        }
                    } else {
                        RANGE_LIMITS
                    };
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

        let side = 14.0f32;
        let tri_h = side * 0.866;
        let gap = 3.0f32;

        let cx_mid = bounds.x + bounds.w / 2.0;
        let cy_mid = bounds.y + bounds.h / 2.0;
        let half_w = side / 2.0;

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

fn db_axis(cx: &mut Context, values: &[i32], align_right: bool) {
    VStack::new(cx, |cx| {
        for v in values {
            Label::new(cx, &v.to_string()).class("fader-axis-tick");
        }
    })
    .class("fader-axis")
    .class(if align_right { "align-right" } else { "align-left" });
}

fn fader_axis_column(cx: &mut Context, values: &[i32], heading: &str, align_right: bool) {
    VStack::new(cx, |cx| {
        Label::new(cx, " ").class("band-label");

        Label::new(cx, heading).class("fader-name-label");

        db_axis(cx, values, align_right);
    })
    .class("axis-column");
}

fn threshold_axis_column(cx: &mut Context) {
    VStack::new(cx, |cx| {
        Label::new(cx, " ").class("band-label");

        Label::new(
            cx,
            Data::params.map(|p| {
                if p.adaptive.value() {
                    "Bias (dB)".to_string()
                } else {
                    "Threshold (dB)".to_string()
                }
            }),
        )
        .class("fader-name-label");

        Binding::new(
            cx,
            Data::params.map(|p| p.adaptive.value()),
            |cx, is_adaptive| {
                let ticks: &'static [i32] = if is_adaptive.get(cx) {
                    &BIAS_TICKS
                } else {
                    &THRESHOLD_TICKS
                };
                db_axis(cx, ticks, true);
            },
        );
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

        threshold_axis_column(cx);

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
        format!("{:.1} kHz", hz / 1_000.0)
    } else {
        format!("{hz:.0} Hz")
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

        HStack::new(cx, |cx| {

            let level_range = level_range.clone();
            let live_level_db = live_level_db.clone();
            Binding::new(
                cx,
                Data::params.map(|p| p.adaptive.value()),
                move |cx, is_adaptive| {
                    if is_adaptive.get(cx) {
                        VerticalFader::new(
                            cx,
                            Data::params,
                            move |p: &Arc<Bdr1Params>| &p.bands[index].threshold_bias,
                            level_range.min.clone(),
                            level_range.max.clone(),
                            live_level_db.clone(),
                            false,
                            index,
                        )
                        .class("vertical-fader")
                        .width(Pixels(24.0))
                        .height(Percentage(100.0));
                    } else {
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
                    }
                },
            );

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
