//! A compact, always-visible ribbon across the spectrum showing how much gain reduction is
//! currently being applied in each band. Full height (top) means "open" (0 dB reduction); the
//! ribbon dips down wherever noise is being removed - and isn't drawn at all while nothing is,
//! rather than sitting there as a static flat line across the top of the panel.
//!
//! The frequency axis is a *fixed* 20 Hz - 20 kHz scale, deliberately not tied to the current
//! Low/High Freq range: a moving axis makes it impossible to build a stable mental map of where
//! things are on screen. Content outside the active Low/High Freq range is simply drawn flat (no
//! reduction), since it isn't being processed at all.

use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::Arc;

use nih_plug_vizia::vizia::prelude::*;
use nih_plug_vizia::vizia::vg;

use crate::crossover::{crossover_frequencies, NUM_PROCESSED_BANDS};
use crate::params::Bdr1Params;

/// The gain reduction value (dB, `<= 0.0`) that maps to the very bottom of the ribbon.
const MAX_DISPLAY_RANGE_DB: f32 = 24.0;

/// Tick values for the gain-reduction (vertical) axis alongside the curve, evenly spaced from 0
/// down to [`MAX_DISPLAY_RANGE_DB`].
pub const GR_AXIS_TICKS: [i32; 5] = [0, -6, -12, -18, -24];

/// The fixed frequency axis, independent of the current Low/High Freq range.
const DISPLAY_LOW_HZ: f32 = 20.0;
const DISPLAY_HIGH_HZ: f32 = 20_000.0;

/// Reference gridlines drawn faintly across the panel (as fractions of [`MAX_DISPLAY_RANGE_DB`])
/// so the panel reads as "a graph" even when nothing is currently being reduced.
const GRIDLINE_FRACTIONS: [f32; 2] = [1.0 / 3.0, 2.0 / 3.0];

/// "Nice" frequency tick candidates (Hz), always shown at the same fixed positions on the axis.
const TICK_CANDIDATES: [f32; 8] = [
    50.0, 100.0, 500.0, 1_000.0, 2_000.0, 5_000.0, 10_000.0, 20_000.0,
];

fn display_x_fraction(freq: f32) -> f32 {
    let log_low = DISPLAY_LOW_HZ.ln();
    let log_high = DISPLAY_HIGH_HZ.ln();
    ((freq.max(DISPLAY_LOW_HZ).ln() - log_low) / (log_high - log_low)).clamp(0.0, 1.0)
}

/// Compute `(x_fraction, label)` pairs for the fixed frequency axis ticks, for use by a label
/// overlay in `mod.rs`.
pub fn tick_positions() -> Vec<(f32, String)> {
    TICK_CANDIDATES
        .iter()
        .map(|&f| {
            let label = if f >= 1_000.0 {
                format!("{:.0}k", f / 1_000.0)
            } else {
                format!("{f:.0}")
            };
            (display_x_fraction(f), label)
        })
        .collect()
}

pub struct NoiseCurve {
    params: Arc<Bdr1Params>,
    gain_reduction_db: Arc<[AtomicU32; NUM_PROCESSED_BANDS]>,
}

impl NoiseCurve {
    pub fn new(
        cx: &mut Context,
        params: Arc<Bdr1Params>,
        gain_reduction_db: Arc<[AtomicU32; NUM_PROCESSED_BANDS]>,
    ) -> Handle<'_, Self> {
        Self {
            params,
            gain_reduction_db,
        }
        .build(cx, |_| {})
    }
}

/// Convert a poly-line into a smooth path using Catmull-Rom -> cubic Bezier control points, and
/// add it to `path` starting with a `move_to` on the first point.
fn add_smooth_line(path: &mut vg::Path, points: &[(f32, f32)]) {
    if points.is_empty() {
        return;
    }

    path.move_to(points[0].0, points[0].1);
    append_smooth_curve(path, points);
}

/// The bezier-segment part of [`add_smooth_line`], without the leading `move_to` - for callers
/// that have already positioned the path cursor at `points[0]` themselves (e.g. because they
/// needed to get there via a `line_to` from somewhere else, as part of a single subpath).
fn append_smooth_curve(path: &mut vg::Path, points: &[(f32, f32)]) {
    if points.len() < 2 {
        return;
    }

    let at = |i: isize| -> (f32, f32) {
        points[i.clamp(0, points.len() as isize - 1) as usize]
    };

    for i in 0..points.len() - 1 {
        let p0 = at(i as isize - 1);
        let p1 = at(i as isize);
        let p2 = at(i as isize + 1);
        let p3 = at(i as isize + 2);

        let c1 = (p1.0 + (p2.0 - p0.0) / 6.0, p1.1 + (p2.1 - p0.1) / 6.0);
        let c2 = (p2.0 - (p3.0 - p1.0) / 6.0, p2.1 - (p3.1 - p1.1) / 6.0);

        path.bezier_to(c1.0, c1.1, c2.0, c2.1, p2.0, p2.1);
    }
}

impl View for NoiseCurve {
    fn element(&self) -> Option<&'static str> {
        Some("noise-curve")
    }

    fn draw(&self, cx: &mut DrawContext, canvas: &mut Canvas) {
        let bounds = cx.bounds();
        if bounds.w == 0.0 || bounds.h == 0.0 {
            return;
        }

        let low_freq = self.params.low_freq.value();
        let high_freq = self.params.high_freq.value();
        let edges = crossover_frequencies(low_freq, high_freq);

        // Flat (no reduction) anchors at the fixed display edges, then flat-at-the-active-edge
        // anchors right at Low/High Freq (so the curve steps from "inactive" to "active" right at
        // the boundary), then one point per band at its center frequency.
        let mut norm_points: Vec<(f32, f32)> = Vec::with_capacity(NUM_PROCESSED_BANDS + 4);
        norm_points.push((display_x_fraction(DISPLAY_LOW_HZ), 0.0));
        norm_points.push((display_x_fraction(low_freq), 0.0));

        for p in 0..NUM_PROCESSED_BANDS {
            let center = (edges[p] * edges[p + 1]).sqrt();
            let raw = f32::from_bits(self.gain_reduction_db[p].load(Ordering::Relaxed));
            // Non-finite means "nothing detected yet" (no audio has played) - treat that the same
            // as `0 dB`/flat, rather than letting a `NEG_INFINITY` sentinel clamp to the bottom of
            // the display range and draw a curve that looks like full reduction is already active.
            let gr = if raw.is_finite() { raw } else { 0.0 }.clamp(-MAX_DISPLAY_RANGE_DB, 0.0);
            norm_points.push((display_x_fraction(center), -gr / MAX_DISPLAY_RANGE_DB));
        }

        norm_points.push((display_x_fraction(high_freq), 0.0));
        norm_points.push((display_x_fraction(DISPLAY_HIGH_HZ), 0.0));

        let to_screen = |(x, y): (f32, f32)| -> (f32, f32) {
            (bounds.x + x * bounds.w, bounds.y + y * bounds.h)
        };
        let screen_points: Vec<(f32, f32)> = norm_points.iter().copied().map(to_screen).collect();

        let opacity = cx.opacity();

        // Faint reference gridlines, drawn first so the curve/fill sit on top of them. These give
        // the panel graph-like structure even when the curve is flat.
        let mut grid_color: vg::Color = cx.font_color().into();
        grid_color.set_alphaf(grid_color.a * opacity * 0.12);
        let mut grid_paint = vg::Paint::color(grid_color);
        grid_paint.set_line_width(1.0);
        for fraction in GRIDLINE_FRACTIONS {
            let y = bounds.y + fraction * bounds.h;
            let mut line = vg::Path::new();
            line.move_to(bounds.x, y);
            line.line_to(bounds.x + bounds.w, y);
            canvas.stroke_path(&line, &grid_paint);
        }

        // Skip the fill/stroke entirely when nothing is currently being reduced anywhere: with
        // every point flat at `0 dB`, they'd draw as a static horizontal line doing nothing but
        // sitting there - not informative, and not needed for the panel to read as "a graph"
        // (gridlines already give it that structure). Only worth drawing once there's an actual
        // dip to show.
        let has_reduction = norm_points.iter().any(|&(_, y)| y > 0.001);
        if has_reduction {
            // Fill from the top edge down to the curve. Single continuous subpath: top-left ->
            // down to the curve's start -> along the curve -> up to top-right -> closed back to
            // top-left.
            let mut fill_path = vg::Path::new();
            fill_path.move_to(bounds.x, bounds.y);
            fill_path.line_to(screen_points[0].0, screen_points[0].1);
            append_smooth_curve(&mut fill_path, &screen_points);
            fill_path.line_to(bounds.x + bounds.w, bounds.y);
            fill_path.close();

            let mut fill_color: vg::Color = cx.border_color().into();
            fill_color.set_alphaf(fill_color.a * opacity * 0.35);
            canvas.fill_path(&fill_path, &vg::Paint::color(fill_color));

            // Stroke the curve itself.
            let mut stroke_path = vg::Path::new();
            add_smooth_line(&mut stroke_path, &screen_points);

            let mut stroke_color: vg::Color = cx.border_color().into();
            stroke_color.set_alphaf(stroke_color.a * opacity);
            let mut paint = vg::Paint::color(stroke_color);
            paint.set_line_width(2.0);
            canvas.stroke_path(&stroke_path, &paint);
        }
    }
}
