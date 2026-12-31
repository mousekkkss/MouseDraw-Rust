//! Short-lived, screen-space brush feedback for the unconfirmed part of a stroke.
//!
//! Install once on each new renderer. Submit a single polyline per pending span.
//! The caller removes confirmed samples when the canonical tiles become visible.
//! This crate never writes to document layers, the undo history or project data.

mod dabs;
mod geometry;
mod renderer;
#[cfg(feature="diagnostics")]
pub mod diagnostics;

pub use dabs::{paint_dabs, paint_liquid, paint_liquid_with_baseline, set_material_budget, supports_backdrop};
pub use geometry::Point;
pub use renderer::{install, trim};

use egui::{Painter, Pos2};

/// Draw a round, solid-colour preview in logical screen coordinates.
/// Colour is straight sRGB RGBA8. Opacity and hardness are in [0, 1].
pub fn paint(painter: &Painter, points: &[Point], color: [u8; 4], hardness: f32) {
    submit(painter, points, color, hardness, None, None);
}

/// As [paint], with additional clipping to four successive corners of the
/// paper. Clockwise and counter-clockwise corners are both accepted.
pub fn paint_clipped(
    painter: &Painter,
    points: &[Point],
    color: [u8; 4],
    hardness: f32,
    corners: [Pos2; 4],
) {
    submit(painter, points, color, hardness, Some(corners), None);
}

/// Continue a stroke whose first point already appears on the canvas.
/// The first round cap supplies coverage to subtract from this preview only.
/// Subsequent points are pending or predicted. A lone confirmed point does no work.
pub fn paint_tail(
    painter: &Painter,
    points: &[Point],
    color: [u8; 4],
    hardness: f32,
    corners: [Pos2; 4],
) {
    if points.len() < 2 {
        return;
    }
    submit(
        painter,
        points,
        color,
        hardness,
        Some(corners),
        Some(points[0]),
    );
}

fn submit(
    painter: &Painter,
    points: &[Point],
    color: [u8; 4],
    hardness: f32,
    paper: Option<[Pos2; 4]>,
    confirmed: Option<Point>,
) {
    if color[3] == 0 {
        return;
    }
    let Some(path) = geometry::Path::build(
        points,
        painter.clip_rect(),
        painter.ctx().pixels_per_point(),
        paper,
    ) else {
        return;
    };
    let area = path.area;
    let callback = renderer::Stroke::new(path, color, hardness, confirmed);
    painter.add(egui_wgpu::Callback::new_paint_callback(area, callback));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_tail_requires_at_least_one_unconfirmed_sample() {
        let ctx = egui::Context::default();
        let p = Point {
            x: 20.0,
            y: 20.0,
            radius: 3.0,
            opacity: 0.5,
        };
        let q = Point { x: 60.0, ..p };
        let corners = [
            egui::pos2(0.0, 0.0),
            egui::pos2(100.0, 0.0),
            egui::pos2(100.0, 100.0),
            egui::pos2(0.0, 100.0),
        ];
        let out = ctx.run(egui::RawInput::default(), |ctx| {
            let painter = ctx.layer_painter(egui::LayerId::background());
            for points in [&[][..], &[p][..], &[p, q][..]] {
                paint_tail(&painter, points, [0, 0, 0, 128], 0.5, corners);
            }
        });
        assert_eq!(
            out.shapes
                .iter()
                .filter(|s| matches!(s.shape, egui::Shape::Callback(_)))
                .count(),
            1
        );
    }
}
