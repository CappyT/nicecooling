//! The ring gauge of a Dashboard Tile: a track of 270 degrees and its filled part.

use gpui::prelude::*;
use gpui::{AnyElement, Hsla, canvas, px};

use crate::widgets::paint::{at, polyline};

/// The angle where the arc starts, in degrees: the lower left. 0 is at the right and the angle
/// grows clockwise.
const START: f64 = 135.0;
const SWEEP: f64 = 270.0;
/// The straight segments of a full arc.
const SEGMENTS: f64 = 96.0;

/// The points of the arc for a fraction from 0 to 1, around the center (0, 0). No point for a
/// fraction of 0.
pub fn arc_points(fraction: f64, radius: f32) -> Vec<(f32, f32)> {
    let fraction = fraction.clamp(0.0, 1.0);
    if fraction <= 0.0 {
        return Vec::new();
    }
    let segments = (fraction * SEGMENTS).ceil() as usize;
    (0..=segments)
        .map(|index| {
            let part = fraction * index as f64 / segments as f64;
            let angle = (START + SWEEP * part).to_radians();
            (radius * angle.cos() as f32, radius * angle.sin() as f32)
        })
        .collect()
}

/// A ring with this outer diameter and this width. `fraction` is the filled part.
pub fn ring_gauge(
    fraction: Option<f64>,
    diameter: f32,
    width: f32,
    filled: Hsla,
    track: Hsla,
) -> AnyElement {
    canvas(
        |_, _, _| (),
        move |bounds, _, window, _| {
            let radius = (diameter - width) / 2.0;
            let mut arc = |fraction: f64, color: Hsla| {
                let points: Vec<_> = arc_points(fraction, radius)
                    .into_iter()
                    .map(|(x, y)| at(bounds.origin, diameter / 2.0 + x, diameter / 2.0 + y))
                    .collect();
                polyline(window, &points, width, color, None);
            };
            arc(1.0, track);
            arc(fraction.unwrap_or(0.0), filled);
        },
    )
    .size(px(diameter))
    .into_any_element()
}
