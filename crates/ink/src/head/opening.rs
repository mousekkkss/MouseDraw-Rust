//! Exact already-projected geometry for one dry native bitmap. The
//! delayed reader must not select a different mip or prepare new caches.
use super::*;
use crate::texture::NativePlane;

pub(crate) struct OpeningHead {
    tip: NativePlane,
    sheet: NativePlane,
    reflected: bool,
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

    fn capture_bitmap(b: &Brush, head: &Head<'_>, material: bool) -> Option<Self> {
        let p = &head.primary;
        let paper = head.texture()?;
        if !head.fine || head.secondary.is_some() || head.contour.is_some()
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
            tip, sheet, reflected: p.reflected, center: [p.x, p.y],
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
            grain: 0., depth: 0., seed: 0, fine: true,
        }
    }
}
