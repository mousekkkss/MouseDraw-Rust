//! Schedule soft-head pickup boundaries independently of the rasterizer.
//! One reported corner always ends a subdivision. Batching multiple reports
//! into one frame must not rotate or shorten a displacement.

use crate::{Brush, Dab, Dynamics, InkPoint, Symmetry, TipShape, Tool};

impl Brush {
    /// General tips use a sparse mask per measured pickup. An earlier
    /// renderer moved pigment between consecutive (even scattered) dabs,
    /// so these strokes must use authoritative tiles on the old protocol.
    pub fn requires_smudge_tiles(&self) -> bool {
        Pull::for_tool(self, Tool::Smudge).is_none()
    }

    #[inline]
    pub fn smudge_flow(&self) -> f32 {
        self.controls.smudge_flow.unwrap_or(1.)
    }

    pub fn set_smudge_flow(&mut self, value: f32) {
        let flow = crate::finite(value, 1.).clamp(0., 1.);
        self.controls.smudge_flow = (flow < 1.).then_some(flow);
    }

    /// The tool strength and preset transport flow are independent. Even
    /// at maximum values a single pickup keeps 17% of the destination.
    #[inline]
    pub fn smudge_gain(&self) -> f64 {
        f64::from(self.opacity) * f64::from(self.smudge_strength) * f64::from(self.smudge_flow()) * 0.83
    }
}

/// Divide each *reported* interval independently. A turn or lift never
/// vanishes inside a long, coalesced segment. Preserve the original endpoint.
pub(crate) fn pickups(start: InkPoint, end: InkPoint, size: f32) -> impl Iterator<Item = InkPoint> {
    let length = f64::from(end.x - start.x).hypot(f64::from(end.y - start.y));
    let step = (0.105 * f64::from(size)).max(2.);
    let count = (length / step).ceil().clamp(1., 160.) as u32;
    (1..=count).map(move |i| start.between(end, f64::from(i) / f64::from(count)))
}

/// The final mask of a soft smudge group carries the offset to read from and
/// the number of consecutive masks in this group, including the final mark.
/// An isolated down sample is a probe and never moves pigment. The first
/// moving group includes its own copy of that probe, so it can be presented
/// even when pointer-down was already acknowledged by the document.
///
/// For a classic wet brush, the uncoloured geometry uses this same space
/// for the absolute pre-scatter centre and the zero-based copy index.
/// PreviewLiquid consumes it before display. A painted dab then has no
/// pickup, and dry brushes need no additional storage.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Pickup {
    pub source: [f32; 2],
    pub count: u32,
}

#[derive(Clone, Copy, Default)]
pub(crate) struct Pull {
    down: Option<Dab>,
    pending: [f64; 2],
}

impl Pull {
    pub fn for_tool(brush: &Brush, tool: Tool) -> Option<Self> {
        (tool == Tool::Smudge
            && brush.symmetry == Symmetry::None
            && brush.shape == TipShape::Round
            && brush.size <= 1024.
            && brush.hardness < 0.995
            && brush.ratio == 1.
            && brush.flow == 1.
            && !brush.pressure_opacity
            && !brush.follow_direction
            && !brush.follow_initial
            && brush.rotation == 0.
            && !brush.tilt
            && !brush.projection
            && brush.tip.is_none()
            && brush.sequence.is_none()
            && brush.texture.is_none()
            && brush.dual.is_none()
            && brush.count == 1
            && brush.scatter == 0.
            && brush.size_jitter == 0.
            && brush.flow_jitter == 0.
            && brush.grain == 0.
            && brush.head_depth == 0.
            && brush.bleed_spread == 0.
            && brush.bleed_glaze == 0.
            && brush.dryout == 0.
            && brush.taper_start == 0.
            && brush.taper_end == 0.
            && brush.airbrush_hz == 0.
            && brush.controls.plain()
            && brush.dynamics == Dynamics::default())
        .then(Self::default)
    }

    pub fn schedule(
        &mut self,
        brush: &Brush,
        previous: Option<InkPoint>,
        point: InkPoint,
        distance: f64,
        out: &mut Vec<Dab>,
        first: usize,
    ) {
        let Some(prev) = previous else {
            self.down = out.get(first).copied();
            return;
        };
        let x = f64::from(point.x) - f64::from(prev.x);
        let y = f64::from(point.y) - f64::from(prev.y);
        let travel = x.hypot(y);
        if travel < 0.001 || brush.drag == 0. || brush.smudge_gain() == 0. {
            return;
        }
        if let Some(contact) = self.down.take() {
            out.insert(first, contact);
        }
        let width = f64::from(brush.size);
        let step = (0.105 * width).max(2.);
        let count = (travel / step).ceil().clamp(1., 160.) as u32;
        let per_step = travel / f64::from(count);
        let reach = (width * 0.25).max(2.).max(per_step);
        let mut next = first;
        for i in 1..=count {
            self.pending[0] += x / f64::from(count);
            self.pending[1] += y / f64::from(count);
            let end = distance + per_step * f64::from(i);
            let begin = next;
            while next < out.len() && (i == count || out[next].distance <= end) {
                next += 1;
            }
            if next == begin {
                continue;
            }
            let [dx, dy] = std::mem::take(&mut self.pending);
            let gain = -2. * f64::from(brush.drag) * reach / dx.hypot(dy).max(reach);
            out[next - 1].pickup = Some(Pickup {
                source: [(dx * gain) as f32, (dy * gain) as f32],
                count: (next - begin) as u32,
            });
        }
    }
}
