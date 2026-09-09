//! A genuine vertical fader with proper drag math (not a rotated horizontal [`ParamSlider`] -
//! that was tried first and doesn't work: rotating an element only changes what's painted, not
//! how it interprets mouse deltas, so a "rotated" slider still reads horizontal movement while
//! looking vertical). This mirrors `ParamSlider`'s own mouse handling, using
//! `nih_plug_vizia::widgets::util`'s y-axis coordinate remapping (built for exactly this) instead
//! of its x-axis one.
//!
//! Also draws the "level meter inside the slider" Denoiser Pro describes: a highlighted band
//! between the lowest and highest values seen recently for some other per-band quantity (input
//! level for a Threshold fader, applied gain for a Range fader), mapped onto the same vertical
//! scale as the fader's own value via the parameter's own `preview_normalized`.

use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::Arc;

use nih_plug::prelude::Param;
use nih_plug_vizia::vizia::prelude::*;
use nih_plug_vizia::vizia::vg;
use nih_plug_vizia::widgets::param_base::ParamWidgetBase;
use nih_plug_vizia::widgets::util::{self, ModifiersExt};

use crate::crossover::NUM_PROCESSED_BANDS;

pub struct VerticalFader {
    param_base: ParamWidgetBase,
    drag_active: bool,
    meter_min: Arc<[AtomicU32; NUM_PROCESSED_BANDS]>,
    meter_max: Arc<[AtomicU32; NUM_PROCESSED_BANDS]>,
    /// The instantaneous "live" value: input level for Threshold, current applied gain for Range -
    /// both already in the same sign/scale as this fader's own parameter, so no conversion is
    /// needed to place them on it.
    live_value: Arc<[AtomicU32; NUM_PROCESSED_BANDS]>,
    /// Whether the meter's displayed range is physically capped by this fader's own current
    /// value. True for Range: applied gain reduction can never exceed the currently-set Range
    /// value (the gain computer hard-clamps to it, with `0 dB` as the fixed other end - going
    /// "no reduction"), so the meter must never show more than that even while its hold is still
    /// decaying down from a larger value Range used to allow. False for Threshold: detected input
    /// level is completely independent of where the Threshold slider sits.
    physically_bounded: bool,
    band_index: usize,
}

impl VerticalFader {
    #[allow(clippy::too_many_arguments)]
    pub fn new<L, Params, P, FMap>(
        cx: &mut Context,
        params: L,
        params_to_param: FMap,
        meter_min: Arc<[AtomicU32; NUM_PROCESSED_BANDS]>,
        meter_max: Arc<[AtomicU32; NUM_PROCESSED_BANDS]>,
        live_value: Arc<[AtomicU32; NUM_PROCESSED_BANDS]>,
        physically_bounded: bool,
        band_index: usize,
    ) -> Handle<'_, Self>
    where
        L: Lens<Target = Params> + Clone,
        Params: 'static,
        P: Param + 'static,
        FMap: Fn(&Params) -> &P + Copy + 'static,
    {
        Self {
            param_base: ParamWidgetBase::new(cx, params, params_to_param),
            drag_active: false,
            meter_min,
            meter_max,
            live_value,
            physically_bounded,
            band_index,
        }
        .build(cx, |_| {})
    }
}

impl View for VerticalFader {
    fn element(&self) -> Option<&'static str> {
        Some("vertical-fader")
    }

    fn event(&mut self, cx: &mut EventContext, event: &mut Event) {
        event.map(|window_event, meta| match window_event {
            WindowEvent::MouseDown(MouseButton::Left)
            | WindowEvent::MouseTripleClick(MouseButton::Left) => {
                if cx.modifiers().command() {
                    self.param_base.begin_set_parameter(cx);
                    self.param_base
                        .set_normalized_value(cx, self.param_base.default_normalized_value());
                    self.param_base.end_set_parameter(cx);
                } else {
                    self.drag_active = true;
                    cx.capture();
                    cx.focus();
                    cx.set_active(true);

                    self.param_base.begin_set_parameter(cx);
                    // `remap_current_entity_y_coordinate` returns 0 at the top and 1 at the
                    // bottom (its doc comment claims the opposite, but that's wrong - traced
                    // through the actual arithmetic). Invert so up = higher value, as any fader
                    // should behave.
                    let t = util::remap_current_entity_y_coordinate(cx, cx.mouse().cursory);
                    self.param_base.set_normalized_value(cx, 1.0 - t);
                }

                meta.consume();
            }
            WindowEvent::MouseDoubleClick(MouseButton::Left)
            | WindowEvent::MouseDown(MouseButton::Right)
            | WindowEvent::MouseDoubleClick(MouseButton::Right) => {
                self.param_base.begin_set_parameter(cx);
                self.param_base
                    .set_normalized_value(cx, self.param_base.default_normalized_value());
                self.param_base.end_set_parameter(cx);

                meta.consume();
            }
            WindowEvent::MouseUp(MouseButton::Left) => {
                if self.drag_active {
                    self.drag_active = false;
                    cx.release();
                    cx.set_active(false);
                    self.param_base.end_set_parameter(cx);

                    meta.consume();
                }
            }
            WindowEvent::MouseMove(_x, y) => {
                if self.drag_active {
                    let t = util::remap_current_entity_y_coordinate(cx, *y);
                    self.param_base.set_normalized_value(cx, 1.0 - t);

                    meta.consume();
                }
            }
            WindowEvent::MouseScroll(_, scroll_y) => {
                let current = self.param_base.unmodulated_normalized_value();
                let step = 0.02 * scroll_y.signum();
                self.param_base.begin_set_parameter(cx);
                self.param_base
                    .set_normalized_value(cx, (current + step).clamp(0.0, 1.0));
                self.param_base.end_set_parameter(cx);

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

        let t = self.param_base.unmodulated_normalized_value().clamp(0.0, 1.0);
        let opacity = cx.opacity();

        // For a physically-bounded fader (Range), clamp meter values in plain dB space to what's
        // actually achievable right now: the gain computer applies exactly `0.0` (gate open) or
        // the fader's own current value (gate closed) - Range is signed and can be a boost
        // (positive, up to `+6`) as well as a reduction (negative, down to `-24`) - so the
        // achievable band is always between `0.0` and the fader's current value, whichever order
        // that puts them in. Doing this in dB space rather than normalized 0..1 space keeps it
        // correct regardless of which end of the fader's own scale is "more extreme".
        let clamp_db = |value: f32| -> f32 {
            if self.physically_bounded {
                let current = self.param_base.unmodulated_plain_value();
                value.clamp(current.min(0.0), current.max(0.0))
            } else {
                value
            }
        };

        // A meter reading of exactly `MINUS_INFINITY_DB` is real (that's what true digital
        // silence measures as) but not meaningful to a viewer - without this, the meter would
        // show a permanent small fill the instant any silent buffer is processed, before any
        // real signal has ever played.
        let is_meaningful = |value: f32| value.is_finite() && value > nih_plug::util::MINUS_INFINITY_DB;

        let rect = |x: f32, y: f32, w: f32, h: f32| -> vg::Path {
            let mut path = vg::Path::new();
            path.move_to(x, y);
            path.line_to(x + w, y);
            path.line_to(x + w, y + h);
            path.line_to(x, y + h);
            path.close();
            path
        };

        // A thin center track rather than the whole width, Denoiser Pro style.
        let track_w = (bounds.w * 0.34).max(2.0);
        let track_x = bounds.x + (bounds.w - track_w) / 2.0;

        let mut track_color: vg::Color = cx.background_color().into();
        track_color.set_alphaf(track_color.a * opacity);
        canvas.fill_path(
            &rect(track_x, bounds.y, track_w, bounds.h),
            &vg::Paint::color(track_color),
        );

        // The level meter: unlike a floating tick, Denoiser Pro's meter is a solid bar filled
        // from a fixed origin - the bottom for Threshold (input level ascends from silence), the
        // `0 dB` reference for Range (reduction descends from "no reduction"). Drawn as two
        // stacked fills sharing that same origin: a dim one out to the highest/lowest recent
        // extent (the "hold"), and a brighter one on top out to the current live value, so the
        // live value always reads as "how full the meter currently is", not a disconnected dot.
        let origin_t = if self.physically_bounded {
            self.param_base.preview_normalized(0.0).clamp(0.0, 1.0)
        } else {
            0.0
        };
        let origin_y = bounds.y + bounds.h * (1.0 - origin_t);
        // Only the Range fader has a meaningful "boost" direction (past the `0 dB` origin,
        // toward `+6`) - confirmed against Denoiser Pro's own display, boosting whatever falls
        // below threshold rather than being a dead zone. Threshold has no such second direction
        // (its origin is just its own minimum), so it always uses the ordinary hold/live colors.
        let boost_base: vg::Color = cx.outline_color().into();

        let mut fill_from_origin = |extent_t: f32, normal_color: vg::Color, boost_alpha_mul: f32| {
            let ascending = self.physically_bounded && extent_t > origin_t;
            let color = if ascending {
                let mut c = boost_base;
                c.set_alphaf(c.a * opacity * boost_alpha_mul);
                c
            } else {
                normal_color
            };

            let extent_y = bounds.y + bounds.h * (1.0 - extent_t);
            let (top, height) = if extent_y <= origin_y {
                (extent_y, origin_y - extent_y)
            } else {
                (origin_y, extent_y - origin_y)
            };
            // Skip drawing entirely when the extent is (near enough) exactly at the origin - e.g.
            // Range reading `0 dB` at rest - rather than forcing a minimum-visibility hairline
            // that reads as a permanent tiny "reduction" even when there genuinely isn't one. Only
            // clamp up to a visible minimum once there's some real, sub-pixel magnitude to show.
            if height < 0.5 {
                return;
            }
            canvas.fill_path(
                &rect(track_x, top, track_w, height.max(1.5)),
                &vg::Paint::color(color),
            );
        };

        let min_raw = f32::from_bits(self.meter_min[self.band_index].load(Ordering::Relaxed));
        let max_raw = f32::from_bits(self.meter_max[self.band_index].load(Ordering::Relaxed));
        if is_meaningful(min_raw) && is_meaningful(max_raw) {
            let min_t = self.param_base.preview_normalized(clamp_db(min_raw)).clamp(0.0, 1.0);
            let max_t = self.param_base.preview_normalized(clamp_db(max_raw)).clamp(0.0, 1.0);
            // Whichever of the two is farther from the origin is the hold extent to fill out to.
            let hold_t = if (max_t - origin_t).abs() >= (min_t - origin_t).abs() {
                max_t
            } else {
                min_t
            };

            let mut hold_color: vg::Color = cx.selection_color().into();
            hold_color.set_alphaf(hold_color.a * opacity);
            fill_from_origin(hold_t, hold_color, 0.6);
        }

        let live_raw = f32::from_bits(self.live_value[self.band_index].load(Ordering::Relaxed));
        if is_meaningful(live_raw) {
            let live_t = self.param_base.preview_normalized(clamp_db(live_raw)).clamp(0.0, 1.0);

            let mut live_color: vg::Color = cx.caret_color().into();
            live_color.set_alphaf((live_color.a * opacity).min(1.0));
            fill_from_origin(live_t, live_color, 1.0);
        }

        // The draggable dot/handle itself - deliberately no fill trailing it back to an origin.
        // The only fill on the track is the meter above; the handle just marks the set value.
        //
        // Deliberately well short of half the hit box's own width (was `0.46`, i.e. a circle
        // filling ~92% of the widget's width with only ~1px of margin either side): any sub-pixel
        // layout rounding could then put part of the visibly-drawn rim outside the actual
        // clickable rectangle, which is what made the outer edge of the dot unreliable to
        // grab/drag while its center always worked fine.
        let handle_r = (bounds.w * 0.32).max(3.0);
        // Inset the handle's travel by its own radius on each end, rather than letting its center
        // reach the track's literal top/bottom edge: without this, at t=0/t=1 the drawn circle's
        // center sits exactly on the widget's own bounds edge, so half the circle is drawn (and
        // hoverable) outside those bounds - Vizia's hover hit-test only covers the actual bounds
        // rectangle - which meant only the half of the dot facing back toward the center of the
        // track ever highlighted on hover/drag near either extreme.
        let travel_h = (bounds.h - 2.0 * handle_r).max(0.0);
        let handle_y = bounds.y + handle_r + travel_h * (1.0 - t);
        let mut handle_color: vg::Color = cx.border_color().into();
        handle_color.set_alphaf(handle_color.a * opacity);
        let mut handle_path = vg::Path::new();
        handle_path.circle(bounds.x + bounds.w / 2.0, handle_y, handle_r);
        canvas.fill_path(&handle_path, &vg::Paint::color(handle_color));
    }
}
