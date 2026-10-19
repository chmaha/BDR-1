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

    live_value: Arc<[AtomicU32; NUM_PROCESSED_BANDS]>,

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

        let clamp_db = |value: f32| -> f32 {
            if self.physically_bounded {
                let current = self.param_base.unmodulated_plain_value();
                value.clamp(current.min(0.0), current.max(0.0))
            } else {
                value
            }
        };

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

        let track_w = (bounds.w * 0.34).max(2.0);
        let track_x = bounds.x + (bounds.w - track_w) / 2.0;

        let mut track_color: vg::Color = cx.background_color().into();
        track_color.set_alphaf(track_color.a * opacity);
        canvas.fill_path(
            &rect(track_x, bounds.y, track_w, bounds.h),
            &vg::Paint::color(track_color),
        );

        let origin_t = if self.physically_bounded {
            self.param_base.preview_normalized(0.0).clamp(0.0, 1.0)
        } else {
            0.0
        };
        let origin_y = bounds.y + bounds.h * (1.0 - origin_t);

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

        let handle_r = (bounds.w * 0.32).max(3.0);

        let travel_h = (bounds.h - 2.0 * handle_r).max(0.0);
        let handle_y = bounds.y + handle_r + travel_h * (1.0 - t);
        let mut handle_color: vg::Color = cx.border_color().into();
        handle_color.set_alphaf(handle_color.a * opacity);
        let mut handle_path = vg::Path::new();
        handle_path.circle(bounds.x + bounds.w / 2.0, handle_y, handle_r);
        canvas.fill_path(&handle_path, &vg::Paint::color(handle_color));
    }
}
