//! Project finished impressions, not input packets. Pressure, colors,
//! random streams, distances and the final-length replay stay single-pass.
use crate::{Brush, Dab, TipShape, Tool, dynamics::Mark};
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Symmetry {
    #[default]
    None,
    /// Reflect the document x coordinate about the vertical center line.
    X,
    /// Reflect the document y coordinate about the horizontal center line.
    Y,
    XY,
    /// Number of arms, including the original. Supported range is 2..=24.
    Radial(u8),
}
impl Symmetry {
    pub fn count(self) -> u8 {
        match self {
            Self::None => 1,
            Self::X | Self::Y => 2,
            Self::XY => 4,
            Self::Radial(n) => n.clamp(2, 24),
        }
    }
    pub fn normalized(self) -> Self {
        match self {
            Self::Radial(_) => Self::Radial(self.count()),
            mode => mode,
        }
    }
}

#[derive(Clone, Copy)]
pub(crate) enum Arm {
    Original,
    X,
    Y,
    Turn { sin: f64, cos: f64 },
}
impl Arm {
    const OPPOSITE: Self = Self::Turn { sin: 0., cos: -1. };
    fn rotation(i: u8, n: u8) -> Self {
        // Exact quadrants avoid thin halos on large integer-aligned canvases.
        match i * 4 {
            turn if turn == n => Self::Turn { sin: 1., cos: 0. },
            turn if turn == 2 * n => Self::OPPOSITE,
            turn if turn == 3 * n => Self::Turn { sin: -1., cos: 0. },
            _ => {
                let angle = std::f64::consts::TAU * f64::from(i) / f64::from(n);
                let (sin, cos) = angle.sin_cos();
                Self::Turn { sin, cos }
            }
        }
    }
    pub fn reflected(self) -> bool {
        matches!(self, Self::X | Self::Y)
    }
    pub fn pixel_center(self, [x, y]: [f32; 2], [a, b]: [f32; 2], [w, h]: [u32; 2]) -> [f32; 2] {
        // Resolve ties in the original grid before reflecting, including the
        // document edges. A half-integer tie cannot round right on both arms.
        let snap = |position: f32, r: f32| (position - r).round() + r;
        let (w, h) = (w as f32, h as f32);
        let opposite = matches!(self,Self::Turn{sin,cos} if sin==0. && cos == -1.);
        [
            if opposite || matches!(self, Self::X) {
                w - snap(w - x, a)
            } else {
                snap(x, a)
            },
            if opposite || matches!(self, Self::Y) {
                h - snap(h - y, b)
            } else {
                snap(y, b)
            },
        ]
    }
    /// Rotation of the local tip axes. Reflections are represented by this
    /// rotation and a reversal of the tip's U coordinate.
    pub fn basis(self, angle: f32) -> (f32, f32) {
        let (s, c) = angle.sin_cos();
        match self {
            Self::Original => (s, c),
            Self::X => (-s, c),
            Self::Y => (s, -c),
            Self::Turn { sin, cos } => (
                (f64::from(s) * cos + f64::from(c) * sin) as f32,
                (f64::from(c) * cos - f64::from(s) * sin) as f32,
            ),
        }
    }
    fn position(self, [w, h]: [u32; 2], mut dab: Dab) -> Dab {
        match self {
            Self::Original => {}
            Self::X => dab.x = w as f32 - dab.x,
            Self::Y => dab.y = h as f32 - dab.y,
            Self::Turn { sin, cos } => {
                let (cx, cy) = (f64::from(w) * 0.5, f64::from(h) * 0.5);
                let (x, y) = (f64::from(dab.x) - cx, f64::from(dab.y) - cy);
                dab.x = (cx + x * cos - y * sin) as f32;
                dab.y = (cy + x * sin + y * cos) as f32;
            }
        }
        dab
    }
}

/// Members of one group share a center and (for smudge or a swept contour)
/// the same source position. Asymmetric heads within it form one footprint.
pub(crate) struct Projection<'a> {
    pub mark: Mark,
    pub prior: Option<Dab>,
    pub arm: Arm,
    pub index: usize,
    pub overlaps: u32,
    pub all: &'a [Arm],
}

pub(crate) struct Plan(Box<[Arm]>);
impl Plan {
    pub fn new(mode: Symmetry) -> Self {
        let n = mode.count();
        let mut arms = match mode {
            Symmetry::None => return Self(Box::default()),
            _ => Vec::with_capacity(n.into()),
        };
        arms.push(Arm::Original);
        match mode {
            Symmetry::None => unreachable!(),
            Symmetry::X => arms.push(Arm::X),
            Symmetry::Y => arms.push(Arm::Y),
            Symmetry::XY => arms.extend([Arm::X, Arm::Y, Arm::OPPOSITE]),
            Symmetry::Radial(_) => arms.extend((1..n).map(|i| Arm::rotation(i, n))),
        }
        Self(arms.into_boxed_slice())
    }
    #[inline]
    pub fn visit(
        &self,
        brush: &Brush,
        tool: Tool,
        size: [u32; 2],
        mark: Mark,
        prior: Option<Dab>,
        mut draw: impl FnMut(Projection<'_>),
    ) {
        if self.0.is_empty() {
            draw(Projection {
                mark,
                prior,
                arm: Arm::Original,
                index: 0,
                overlaps: 0,
                all: &[],
            });
            return;
        }
        let center = |d: Dab| [d.x, d.y];
        let [x, y] = center(mark.dab);
        let on_x = x == size[0] as f32 * 0.5;
        let on_y = y == size[1] as f32 * 0.5;
        let on_axis = match brush.symmetry {
            Symmetry::Radial(_) => on_x && on_y,
            Symmetry::X => on_x,
            Symmetry::Y => on_y,
            _ => on_x || on_y,
        };
        let swept = tool == Tool::Smudge || brush.continuous(tool);
        let mut drawn = 0u32;
        for (i, &arm) in self.0.iter().enumerate() {
            if drawn & (1 << i) != 0 {
                continue;
            }
            let dab = arm.position(size, mark.dab);
            let from = prior.map(|p| arm.position(size, p));
            let mut overlaps = 0;
            if on_axis {
                // Away from an axis no pair of orthogonal copies can have
                // the same center. Keep that fast path linear in arm count.
                for (j, &other) in self.0.iter().enumerate().skip(i + 1) {
                    if center(dab) != center(other.position(size, mark.dab)) {
                        continue;
                    }
                    if swept && from.map(center) != prior.map(|p| center(other.position(size, p))) {
                        continue;
                    }
                    overlaps |= 1u32 << j;
                }
                drawn |= overlaps;
                if dab.shape == TipShape::Round
                    && dab.ratio == 1.
                    && brush.tip_at(dab.tip_index).is_none()
                    && brush.dual.is_none()
                {
                    overlaps = 0;
                }
            }
            draw(Projection {
                mark: Mark { dab, ..mark },
                prior: from,
                arm,
                index: i,
                overlaps,
                all: &self.0,
            });
        }
    }
}
