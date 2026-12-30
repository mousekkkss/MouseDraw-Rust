use bytemuck::{Pod, Zeroable};
use egui::{Pos2, Rect, Vec2, pos2};

/// One centreline sample in logical screen points, with straight opacity in [0, 1].
#[derive(Debug, Default, PartialEq, Clone, Copy, Pod, Zeroable)]
#[repr(C)]
pub struct Point {
    pub x: f32,
    pub y: f32,
    pub radius: f32,
    pub opacity: f32,
}

impl Point {
    /// CPU-only separator. Path::build splits here before any GPU upload.
    pub const BREAK:Self=Self{x:0.,y:0.,radius:-1.,opacity:0.};

    pub(crate) fn valid(self) -> bool {
        self.x.is_finite()
            && self.y.is_finite()
            && self.radius.is_finite()
            && self.radius >= 0.0
            && self.opacity.is_finite()
    }

    fn bounds(self) -> Rect {
        let r = Vec2::splat(self.radius);
        let p = pos2(self.x, self.y);
        Rect::from_min_max(p - r, p + r)
    }
}

#[derive(Clone, Copy, Pod, Zeroable)]
#[repr(C)]
pub(crate) struct Segment {
    pub a: Point,
    pub b: Point,
}

pub(crate) struct Path {
    pub area: Rect,
    pub segments: Vec<Segment>,
    pub clip: [[f32; 4]; 4],
}

// The half-plane distance is positive inside the paper. Using the centre to
// orient each normal also handles reflected views with reversed winding.
fn half_planes(corners: [Pos2; 4]) -> Option<[[f32; 4]; 4]> {
    let centre = corners[0] + (corners[2] - corners[0]) * 0.5;
    let mut planes = [[0.0; 4]; 4];
    for i in 0..4 {
        let a = corners[i];
        let tangent = corners[(i + 1) & 3] - a;
        let length = tangent.length();
        if !length.is_finite() || length <= 0.0 {
            return None;
        }
        let mut inward = egui::vec2(-tangent.y, tangent.x) / length;
        let separation = inward.dot(centre - a);
        if !separation.is_finite() || separation == 0.0 {
            return None;
        }
        if separation < 0.0 {
            inward = -inward;
        }
        planes[i] = [inward.x, inward.y, -inward.dot(a.to_vec2()), 0.0];
    }
    Some(planes)
}

impl Path {
    pub fn build(
        points: &[Point],
        viewport: Rect,
        pixels_per_point: f32,
        paper: Option<[Pos2; 4]>,
    ) -> Option<Self> {
        if points.is_empty() || !pixels_per_point.is_finite() || pixels_per_point <= 0.0 {
            return None;
        }
        // One physical pixel for the subpixel nib and AA fringe, plus
        // half a pixel because egui rounds each viewport boundary.
        let margin = 1.5 / pixels_per_point;
        let (viewport, clip) = if let Some(corners) = paper {
            (
                viewport.intersect(Rect::from_points(&corners).expand(margin)),
                half_planes(corners)?,
            )
        } else {
            (viewport, [[0.0, 0.0, 1.0, 0.0]; 4])
        };
        if !viewport.is_positive() {
            return None;
        }
        let mut area = Rect::NOTHING;
        let mut segments = Vec::with_capacity(points.len().clamp(1, 128));
        let mut add = |a: Point, b: Point| {
            if a.opacity.max(b.opacity) <= 0.0 || a.radius.max(b.radius) <= 0.0 {
                return;
            }
            // Both centre and radius change linearly, so extrema in each
            // axis can only occur at one of the two endpoints.
            let bounds = a
                .bounds()
                .union(b.bounds())
                .expand(margin)
                .intersect(viewport);
            if bounds.is_positive() && bounds.is_finite() {
                area = area.union(bounds);
                segments.push(Segment { a, b });
            }
        };
        // Corrupt or missing samples separate spans. Never bridge a gap.
        for span in points.split(|p| !p.valid()) {
            if let [only] = span {
                add(*only, *only);
            } else {
                for pair in span.windows(2) {
                    add(pair[0], pair[1]);
                }
            }
        }
        if segments.is_empty() {
            return None;
        }
        Some(Self {
            area,
            segments,
            clip,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn point(x: f32, y: f32, radius: f32) -> Point {
        Point {
            x,
            y,
            radius,
            opacity: 0.5,
        }
    }

    fn view() -> Rect {
        Rect::from_min_max(pos2(0.0, 0.0), pos2(400.0, 300.0))
    }

    #[test]
    fn dots_and_pressure_sweeps_have_tight_dpi_aware_bounds() {
        let p = point(40.0, 60.0, 2.0);
        let dot = Path::build(&[p], view(), 2.0, None).unwrap();
        assert_eq!(dot.segments.len(), 1);
        assert_eq!(dot.segments[0].a, dot.segments[0].b);
        assert_eq!(dot.area.min, pos2(37.25, 57.25));
        assert_eq!(dot.area.max, pos2(42.75, 62.75));

        let q = point(390.0, 100.0, 20.0);
        let path = Path::build(&[p, q], view(), 1.0, None).unwrap();
        assert_eq!(path.area.min, pos2(36.5, 56.5));
        assert_eq!(path.area.max, pos2(400.0, 121.5));
    }

    #[test]
    fn offscreen_endpoints_can_span_the_view() {
        let a = point(-800.0, 90.0, 4.0);
        let b = point(1100.0, 91.0, 0.0);
        let p = Path::build(&[a, b], view(), 1.5, None).unwrap();
        assert_eq!(p.area.width(), 400.0);
        assert!(p.area.height() < 12.0);
        assert!(Path::build(&[a], view(), 1.5, None).is_none());
    }

    #[test]
    fn invalid_packets_do_not_join_unrelated_strokes() {
        let a = point(10.0, 30.0, 4.0);
        let b = point(100.0, 120.0, 2.0);
        let invalid = point(50.0, f32::NAN, 1.0);
        let p = Path::build(&[a, invalid, b], view(), 1.0, None).unwrap();
        assert_eq!(p.segments.len(), 2);
        assert!(p.segments.iter().all(|s| s.a == s.b));
        assert!(Path::build(&[], view(), 1.0, None).is_none());
        assert!(Path::build(&[Point::default()], view(), 1.0, None).is_none());
    }

    #[test]
    fn rotated_paper_clips_in_both_windings() {
        let mut corners = [
            pos2(100.0, 50.0),
            pos2(150.0, 100.0),
            pos2(100.0, 150.0),
            pos2(50.0, 100.0),
        ];
        for _ in 0..2 {
            let planes = half_planes(corners).unwrap();
            let inside = |x, y| planes.iter().all(|v| v[0] * x + v[1] * y + v[2] > 0.0);
            assert!(inside(100.0, 100.0));
            assert!(!inside(55.0, 55.0));
            assert!(!inside(135.0, 130.0));
            corners.reverse();
        }
        assert!(half_planes([Pos2::ZERO; 4]).is_none());
    }
}
