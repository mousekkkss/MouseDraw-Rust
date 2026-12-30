//! Project finished impressions, not input packets. Pressure, colors,
//! random streams, distances and the final-length replay stay single-pass.
use crate::{Brush, Dab, DabShape, Tool, dynamics::Mark};
use serde::{Deserialize, Serialize};
mod sector;
use sector::Crop;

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
    /// Extensions are appended so the original compact enum tags stay fixed.
    ClippedX,
    ClippedY,
    ClippedXY,
    /// Arc coverage in hundredths of a percent. A kaleidoscope cell
    /// contains the original sector and its mirror, at most 24 arms total.
    Fan{parts:u8,coverage:u16,mirror:bool,clip:bool},
}
impl Symmetry {
    pub fn count(self) -> u8 {
        match self {
            Self::None => 1,
            Self::X | Self::Y | Self::ClippedX | Self::ClippedY => 2,
            Self::XY | Self::ClippedXY => 4,
            Self::Radial(n) => n.clamp(2, 24),
            Self::Fan{parts,mirror:true,..}=>parts.clamp(2,12)*2,
            Self::Fan{parts,..}=>parts.clamp(2,24),
        }
    }
    pub fn normalized(self) -> Self {
        match self {
            Self::Radial(_) => Self::Radial(self.count()),
            Self::Fan{parts,coverage,mirror,clip}=>Self::fan(parts,f32::from(coverage)/10000.,mirror,clip),
            mode => mode,
        }
    }

    pub fn fan(count:u8,span:f32,kaleidoscope:bool,clip:bool)->Self{
        let parts=count.clamp(2,if kaleidoscope{12}else{24});
        let coverage=if span.is_finite(){(span.clamp(0.01,1.)*10000.).round()as u16}else{10000};
        if !kaleidoscope&&!clip&&coverage==10000{return Self::Radial(parts);}
        Self::Fan{parts,coverage,mirror:kaleidoscope,clip}
    }
    pub fn clipped(self,enabled:bool)->Self{
        match self{
            Self::X|Self::ClippedX=>if enabled{Self::ClippedX}else{Self::X},
            Self::Y|Self::ClippedY=>if enabled{Self::ClippedY}else{Self::Y},
            Self::XY|Self::ClippedXY=>if enabled{Self::ClippedXY}else{Self::XY},
            Self::Radial(_)|Self::Fan{..}=>{
                let (parts,span,mirror,_)=self.detail();
                Self::fan(parts,span,mirror,enabled)
            }
            Self::None=>Self::None,
        }
    }
    pub fn base(self)->Self{
        match self{
            Self::ClippedX=>Self::X,Self::ClippedY=>Self::Y,Self::ClippedXY=>Self::XY,
            Self::Fan{parts,..}=>Self::Radial(parts),
            mode=>mode,
        }
    }
    /// Cell count, fraction of a turn, alternating mirrors, clip to sector.
    pub fn detail(self)->(u8,f32,bool,bool){
        match self.normalized(){
            Self::Fan{parts,coverage,mirror,clip}=>(parts,f32::from(coverage)/10000.,mirror,clip),
            mode=>(mode.count(),1.,false,mode.base()!=mode),
        }
    }
}

#[derive(Clone, Copy)]
pub(crate) enum Arm {
    Original,
    X,
    Y,
    Turn { sin: f64, cos: f64 },
    Mirror { sin:f64,cos:f64 },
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
        matches!(self, Self::X | Self::Y |Self::Mirror{..})
    }
    pub(crate) fn vector(self, [dx, dy]: [f32; 2]) -> [f32; 2] {
        let (s, c) = self.basis(0.);
        let dx = if self.reflected() { -dx } else { dx };
        [c * dx - s * dy, s * dx + c * dy]
    }
    /// Reflection about a tilted vertical line is the horizontal flip
    /// followed by twice the tilt. Resolve quadrants before the first mark.
    fn mirrors(angle:f32)->[Self;2]{
        if angle==0.{return [Self::X,Self::Y];}
        let (s,c)=(2.*f64::from(angle)).sin_cos();
        let exact=|n:f64|if n.abs()<0.0000005{0.}else if n.abs()>1.-1e-13{n.signum()}else{n};
        let (sin,cos)=(exact(s),exact(c));
        if sin==0.{
            return if cos>0.{[Self::X,Self::Y]}else{[Self::Y,Self::X]};
        }
        [Self::Mirror{sin,cos},Self::Mirror{sin:-sin,cos:-cos}]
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
            Self::Mirror{sin,cos}=>(
                (sin*f64::from(c)-cos*f64::from(s)) as f32,
                (cos*f64::from(c)+sin*f64::from(s)) as f32,
            ),
            Self::Turn { sin, cos } => (
                (f64::from(s) * cos + f64::from(c) * sin) as f32,
                (f64::from(c) * cos - f64::from(s) * sin) as f32,
            ),
        }
    }
    fn position(self, [cx,cy]: [f32; 2], mut dab: Dab) -> Dab {
        match self {
            Self::Original => {}
            Self::X => dab.x = 2.*cx - dab.x,
            Self::Y => dab.y = 2.*cy - dab.y,
            Self::Turn { sin, cos }|Self::Mirror{sin,cos} => {
                let (cx, cy) = (f64::from(cx),f64::from(cy));
                let (mut x, y) = (f64::from(dab.x) - cx, f64::from(dab.y) - cy);
                if self.reflected(){x= -x;}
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
    pub crop:Option<(&'a Crop,[f32;2])>,
}

pub(crate) struct Plan(Box<[Arm]>,Box<[Crop]>);
impl Plan {
    /// Path masks union the arms themselves, including coincident ones.
    pub(crate) fn outlines(&self, mut visit: impl FnMut(usize, Arm, Option<&Crop>)) {
        if self.0.is_empty() {
            visit(0, Arm::Original, None);
        } else {
            for (index, &arm) in self.0.iter().enumerate() {
                visit(index, arm, self.1.get(index));
            }
        }
    }

    pub fn new(mode: Symmetry,angle:f32) -> Self {
        let n = mode.count();
        let mut arms = match mode {
            Symmetry::None => return Self(Box::default(),Box::default()),
            _ => Vec::with_capacity(n.into()),
        };
        arms.push(Arm::Original);
        let [x,y]=Arm::mirrors(angle);
        match mode {
            Symmetry::None => unreachable!(),
            Symmetry::X|Symmetry::ClippedX => arms.push(x),
            Symmetry::Y|Symmetry::ClippedY => arms.push(y),
            Symmetry::XY|Symmetry::ClippedXY => arms.extend([x,y, Arm::OPPOSITE]),
            Symmetry::Radial(_) => arms.extend((1..n).map(|i| Arm::rotation(i, n))),
            Symmetry::Fan{..}=>sector::arms(mode,angle,&mut arms),
        }
        Self(arms.into_boxed_slice(),sector::crops(mode,angle))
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
                crop:None,
            });
            return;
        }
        let center = |d: Dab| [d.x, d.y];
        let [x, y] = center(mark.dab);
        let [w,h]=size.map(|n| n as f32);
        let pivot=brush.symmetry_center.map_or([w*0.5,h*0.5],|[x,y]|[x.min(w),y.min(h)]);
        let on_x = x == pivot[0];
        let on_y = y == pivot[1];
        let tilted=brush.symmetry_angle!=0.&&!matches!(brush.symmetry.base(),Symmetry::Radial(_))
            ||matches!(brush.symmetry,Symmetry::Fan{mirror:true,..});
        let coincides=|a:[f32;2],b:[f32;2]| a==b||tilted&&
            (a[0]-b[0]).abs().max((a[1]-b[1]).abs())<=w.max(h)*f32::EPSILON*2.;
        let on_axis = self.1.is_empty() && match brush.symmetry {
            Symmetry::Radial(_)|Symmetry::Fan{mirror:false,..} => on_x && on_y,
            _ if tilted=>true,
            Symmetry::X => on_x,
            Symmetry::Y => on_y,
            _ => on_x || on_y,
        };
        let swept = tool == Tool::Smudge || brush.continuous(tool);
        // A round untextured profile is rotation invariant. Use the same
        // basis on both sides of a clipped seam to avoid one-bit fringes.
        // Even a perfectly circular smudge still rotates its transport vector.
        let circular=tool!=Tool::Smudge&&!self.1.is_empty()&&mark.dab.shape==DabShape::Round&&mark.dab.ratio==1.
            &&brush.tip_at(mark.dab.tip_index).is_none()&&brush.dual.is_none()
            &&!brush.tilted_paper()&&!brush.tip_grain();
        let mut drawn = 0u32;
        for (i, &arm) in self.0.iter().enumerate() {
            if drawn & (1 << i) != 0 {
                continue;
            }
            let dab = arm.position(pivot, mark.dab);
            let from = prior.map(|p| arm.position(pivot, p));
            let mut overlaps = 0;
            if on_axis {
                // Away from an axis no pair of orthogonal copies can have
                // the same center. Keep that fast path linear in arm count.
                for (j, &other) in self.0.iter().enumerate().skip(i + 1) {
                    if !coincides(center(dab),center(other.position(pivot,mark.dab))){
                        continue;
                    }
                    if swept && from.zip(prior).is_some_and(|(f,p)|!coincides(center(f),center(other.position(pivot,p)))){
                        continue;
                    }
                    overlaps |= 1u32 << j;
                }
                drawn |= overlaps;
                if dab.shape == DabShape::Round
                    && dab.ratio == 1.
                    && brush.tip_at(dab.tip_index).is_none()
                    && brush.dual.is_none()
                    && !brush.tilted_paper()
                    && !brush.tip_grain()
                {
                    overlaps = 0;
                }
            }
            draw(Projection {
                mark: Mark { dab, ..mark },
                prior: from,
                arm:if circular{Arm::Original}else{arm},
                index: i,
                overlaps,
                all: &self.0,
                crop:self.1.get(i).map(|crop|(crop,pivot)),
            });
        }
    }
}
