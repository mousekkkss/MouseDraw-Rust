//! Exact already-projected geometry for one dry native bitmap. The
//! delayed reader must not select a different mip or prepare new caches.
use super::*;
use crate::texture::NativePlane;

/// Immutable native coverage only. A retained display must never prepare
/// a mip, resolve a brush, or sample a later stroke's texture.
#[derive(Clone)]
pub(crate) struct FixedSheet {
    plane: NativePlane,
    address: Address,
    u: [f32; 2],
    v: [f32; 2],
    strength: f32,
    transfer: Transfer,
}

impl FixedSheet {
    pub(crate) fn capture(b: &Brush, p: &Paper<'_>) -> Option<Self> {
        if !p.stationary() || !p.material() || p.gradient.is_some() || p.view.colored() {
            return None;
        }
        let plane = NativePlane::capture(b.texture.as_ref()?, p.view)?;
        if plane.bytes() > 32 << 10 { return None; }
        Some(Self { plane, address: p.address, u: p.u, v: p.v,
            strength: p.strength, transfer: p.transfer })
    }

    #[inline]
    pub(crate) fn matches(&self, p: &Paper<'_>) -> bool {
        p.stationary() && p.gradient.is_none() && self.address == p.address
            && self.u == p.u && self.v == p.v && self.strength == p.strength
            && self.transfer == p.transfer && self.plane.same_coverage(p.view)
    }

    #[inline]
    pub(crate) fn bind(&self) -> Paper<'_> {
        Paper {
            view: self.plane.view(), address: self.address, u: self.u, v: self.v,
            anchor: None, strength: self.strength, transfer: self.transfer, gradient: None,
        }
    }

    pub(crate) fn same_data(&self, other: &Self) -> bool {
        self.plane.same_coverage(other.plane.view())
    }

    pub(crate) fn bytes(&self) -> usize { self.plane.bytes() }
}

pub(crate) struct OpeningHead {
    tip: NativePlane,
    sheet: NativePlane,
    reflected: bool,
    fine: bool,
    center: [f32; 2],
    axes: [f32; 4],
    area: f32,
    address: Address,
    paper_u: [f32; 2],
    paper_v: [f32; 2],
    strength: f32,
    transfer: Transfer,
}

impl OpeningHead {
    pub(crate) fn capture(b: &Brush, head: &Head<'_>) -> Option<Self> {
        Self::capture_bitmap(b, head, true)
    }

    pub(crate) fn mask(b: &Brush, head: &Head<'_>) -> Option<Self> {
        Self::capture_bitmap(b, head, false)
    }

    /// Only an identical, stationary coverage sheet can share samples
    /// with the incoming run. Different tips can use the same sheet.
    #[inline]
    pub(crate) fn same_sheet(&self, next: &Paper<'_>) -> bool {
        next.stationary() && next.gradient.is_none()
            && next.u == self.paper_u && next.v == self.paper_v
            && next.strength == self.strength && next.transfer == self.transfer
            && next.address == self.address && self.sheet.same_coverage(next.view)
    }

    #[inline]
    pub(crate) fn is_mask(&self) -> bool { !self.tip.view().colored() }

    #[inline]
    pub(crate) fn fine(&self) -> bool { self.fine }

    fn capture_bitmap(b: &Brush, head: &Head<'_>, material: bool) -> Option<Self> {
        let p = &head.primary;
        let paper = head.texture()?;
        let standard = material && b.size == 4096. && b.contact == crate::Contact::Standard;
        if !(head.fine || standard) || head.secondary.is_some() || head.contour.is_some()
            || head.depth != 0. || head.grain != 0. || p.shape != DabShape::Rectangle
            || p.tip?.colored() != material || paper.material() != material || !paper.stationary()
            || paper.gradient.is_some() || paper.view.colored()
        {
            return None;
        }
        let tip = NativePlane::capture(b.tip.as_ref()?, p.tip?)?;
        let sheet = NativePlane::capture(b.texture.as_ref()?, paper.view)?;
        if tip.bytes() + sheet.bytes() > 1 << 20 { return None; }
        Some(Self {
            tip, sheet, reflected: p.reflected, fine: head.fine, center: [p.x, p.y],
            axes: [p.sin, p.cos, p.inv_x, p.inv_y], area: p.area,
            address: paper.address, paper_u: paper.u, paper_v: paper.v,
            strength: paper.strength, transfer: paper.transfer,
        })
    }

    pub(crate) fn bytes(&self) -> usize { self.tip.bytes() + self.sheet.bytes() }

    // The rectangle kernel uses the captured basis, area and bitmap.
    // No curve, shape preparation, trigonometry or new texture lookup.
    #[inline]
    pub(crate) fn bind(&self) -> Head<'_> {
        let [x, y] = self.center;
        let [sin, cos, inv_x, inv_y] = self.axes;
        Head {
            contour: None,
            primary: Footprint {
                analytic: false, reflected: self.reflected, shape: DabShape::Rectangle,
                tip: Some(self.tip.view()), x, y, sin, cos, inv_x, inv_y, area: self.area,
                hardness: 1., inner_sq: 1., outer_sq: 1.,
            },
            secondary: None,
            paper: Some(Paper {
                view: self.sheet.view(), address: self.address,
                u: self.paper_u, v: self.paper_v, anchor: None,
                strength: self.strength, transfer: self.transfer, gradient: None,
            }),
            grain: 0., depth: 0., seed: 0, fine: self.fine,
        }
    }
}

impl Paper<'_> {
    /// The opening captured one fixed, gradient-free paper. Sample the
    /// entire absolute-coordinate span with a single address mode. Keep
    /// the interpolation and tone transfer in their original f32 order.
    /// No mutable stroke cache or new allocation belongs to a late reader.
    pub(crate) fn opening_row(&self, x: u32, y: u32, row: &mut [f32]) {
        debug_assert!(self.stationary() && self.gradient.is_none());
        if row.len() < 4 {
            for (i, dst) in row.iter_mut().enumerate() {
                *dst = self.factor((x + i as u32) as f32 + 0.5, y as f32 + 0.5);
            }
            return;
        }
        let py = y as f32 + 0.5;
        let mut fill = |address| {
            for (i, dst) in row.iter_mut().enumerate() {
                let px = (x + i as u32) as f32 + 0.5;
                *dst = self.view.sample(
                    px * self.u[0] + py * self.u[1],
                    px * self.v[0] + py * self.v[1], address,
                );
            }
        };
        match self.address {
            Address::Repeat => fill(Address::Repeat),
            Address::RepeatPowerOfTwo => fill(Address::RepeatPowerOfTwo),
            other => fill(other),
        }
        for dst in row { *dst = self.modulate(*dst); }
    }
}

#[test]
fn opening_spans_match_direct_paper_at_negative_seams_and_clipped_edges() {
    for (w, h) in [(1, 1), (1, 79), (64, 32), (67, 59), (97, 89)] {
        let data = (0..w*h).map(|i: u32| (i.wrapping_mul(432113) >> 2) as u16).collect();
        let texture = crate::Texture::new(w, h, data).unwrap();
        let view = texture.view(1.);
        for address in [Address::Clamp, Address::Repeat, view.repeat_mode(false)] {
            for transfer in [
                Transfer::PerTip, Transfer::Filtered,
                Transfer::Material { depth: 0.83, invert: true },
                Transfer::Material { depth: 0.02, invert: false },
            ] {
                for (u, v) in [
                    ([0.125, 0.], [0., -0.0625]),
                    ([-0.01127, 0.04751], [0.01721, -0.0373]),
                ] {
                    let sheet = Paper {
                        view, address, transfer, u, v, anchor: None, strength: 0.81, gradient: None,
                    };
                    for (x, y, n) in [(0, 0, 1), (5, 0, 3), (7, 33, 4),
                                      (128, 999, 13), (127, 61, 64), (65408, 65535, 128)] {
                        let mut span = [f32::NAN; 128];
                        sheet.opening_row(x, y, &mut span[..n]);
                        for (i, value) in span[..n].iter().enumerate() {
                            let want = sheet.factor((x + i as u32) as f32 + 0.5, y as f32 + 0.5);
                            assert_eq!(value.to_bits(), want.to_bits());
                        }
                        assert!(span[n..].iter().all(|v| v.is_nan()));
                    }
                }
            }
        }
    }
}
