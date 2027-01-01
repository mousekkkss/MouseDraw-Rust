use crate::{Brush, Color, Dab, Surface};
use std::collections::HashMap;

const EDGE: u32 = 32;

/// A row journal for surfaces with no persistent snapshot. The editor exposes
/// its pre-stroke immutable pages directly, so no pixels are copied there.
#[derive(Default)]
pub(crate) struct Originals(HashMap<(u32, u32), Box<[Color]>>);

impl Originals {
    pub fn estimated_bytes(&self) -> usize {
        self.0.len() * (EDGE as usize * std::mem::size_of::<Color>() + 48)
    }

    pub fn save(&mut self, surface: &impl Surface, start: u32, end: u32, y: u32) {
        assert!(self.try_save(surface, start, end, y), "cannot journal standalone surface");
    }

    pub fn try_save(&mut self, surface: &impl Surface, start: u32, end: u32, y: u32) -> bool {
        let width = surface.size()[0];
        let mut x = start - start % EDGE;
        while x < end {
            let stop = x.saturating_add(EDGE).min(width);
            if self.0.len() == self.0.capacity() && self.0.try_reserve(1).is_err() {
                return false;
            }
            if let std::collections::hash_map::Entry::Vacant(slot) = self.0.entry((x, y)) {
                let mut buffer = Vec::new();
                if buffer.try_reserve_exact((stop - x) as usize).is_err() { return false; }
                let mut cursor = x;
                let mut scratch = crate::EMPTY_SCAN;
                while cursor < stop {
                    let row = surface.scan(cursor, y, &mut scratch);
                    let n = row.len().min((stop - cursor) as usize);
                    assert_ne!(n, 0, "empty journal source");
                    buffer.extend_from_slice(&row[..n]);
                    cursor += n as u32;
                }
                slot.insert(buffer.into_boxed_slice());
            }
            x = stop;
        }
        true
    }

    pub fn read(&self, surface: &impl Surface, x: u32, y: u32) -> Color {
        if let Some(color) = surface.baseline_pixel(x, y) {
            color
        } else if let Some(saved) = self.0.get(&(x - x % EDGE, y)) {
            saved[(x % EDGE) as usize]
        } else {
            surface.pixel(x, y)
        }
    }

    pub fn restore(&mut self, surface: &mut impl Surface) {
        for ((x, y), data) in self.0.drain() {
            let mut i = 0;
            while i < data.len() {
                let target = surface.row_mut(x + i as u32, y);
                let n = target.len().min(data.len() - i);
                assert_ne!(n, 0, "empty journal destination");
                target[..n].copy_from_slice(&data[i..i + n]);
                i += n;
            }
        }
    }
}

#[derive(Clone, Copy, Default)]
pub(crate) struct Liquid {
    previous: f64,
    supply: Option<[f64; 3]>,
    pickup: Option<[f64; 4]>,
}

impl Brush {
    /// Whether this pen needs a pigment reservoir for each stroke.
    pub fn uses_liquid(&self) -> bool {
        self.wetness > 0.0 || self.dilution > 0.0 || self.color_pickup > 0.0
    }

    /// The classic pen carries a single colour between spaced centres.
    /// Explicit dilution and reservoir mixing retain the advanced model.
    #[inline]
    pub(crate) fn classic_wash(&self) -> bool {
        self.sampling != crate::Sampling::Native
            && !self.controls.contact_wash
            && self.wetness > 0.
            && self.color_pickup == 0.
            && self.dilution == 0.
            && !self.wet_alpha
    }

    /// The desktop advanced walker without a painter reservoir picked up
    /// the local pixel after scatter and after each individual colour roll.
    pub fn contact_wash(&self) -> bool {
        self.controls.contact_wash && self.wetness > 0.
            && self.color_pickup == 0. && self.dilution == 0. && !self.wet_alpha
    }
}

/// One independent pigment reservoir per live preview. Feed raw geometry
/// dabs once in generated order, including the complete confirmed prefix.
/// Copy this state for a speculative prediction.
/// The callback must read the immutable layer as it was before pointer-down.
#[derive(Clone, Copy, Default)]
pub struct PreviewLiquid(Liquid, Option<Color>);

impl PreviewLiquid {
    /// For solid colours the first contact already carries the foreground.
    /// Use with_foreground when an authored colour ramp can alter that dab.
    pub fn new() -> Self {
        Self::default()
    }

    pub fn with_foreground(color: Color) -> Self {
        Self(Liquid::default(), Some(color))
    }

    pub fn mix(
        &mut self,
        brush: &Brush,
        mut dab: Dab,
        sample: impl FnMut(u32, u32) -> Color,
        size: [u32; 2],
    ) -> Dab {
        if brush.uses_liquid() {
            let foreground = self.1.unwrap_or(dab.color);
            self.0.pick(brush, &mut dab, foreground, sample, size);
            dab.opacity = brush.opacity * dab.flow;
        }
        dab
    }
}

impl Liquid {
    fn wash(
        &mut self,
        brush: &Brush,
        dab: &mut Dab,
        initial: Option<Color>,
        mut read: impl FnMut(u32, u32) -> Color,
        [w, h]: [u32; 2],
    ) {
        // A classic cluster supplies its common centre and group index.
        // Advanced wash samples every scattered contact at its own position.
        let pickup = dab.pickup.take().unwrap_or(crate::Pickup {
            source: [dab.x, dab.y],
            count: 0,
        });
        let [x, y] = pickup.source;
        if (initial.is_none() && brush.hue_jitter != 0.)
            || x < 0. || y < 0. || x >= w as f32 || y >= h as f32 {
            return;
        }
        let [r, g, b, _] = dab.color.map(f64::from);
        let foreground = [r, g, b];
        let first = self.supply.is_none();
        let paint = self.supply.get_or_insert_with(|| match initial {
            None => foreground,
            Some([r,g,b,_]) => [r,g,b].map(f64::from),
        });
        if pickup.count == 0 || first {
            let pixel = read(x as u32, y as u32).map(f64::from);
            let wet = f64::from(brush.wetness) * pixel[3] / 65535.;
            for i in 0..3 {
                let target = foreground[i] + wet * (pixel[i] - foreground[i]);
                paint[i] = 0.62 * paint[i] + 0.38 * target;
            }
        }
        // Round only the visible sample. Keep the reservoir at full
        // precision through low-flow overlaps and reversals.
        for (channel, value) in dab.color[..3].iter_mut().zip(paint.iter()) {
            *channel = value.round() as u16;
        }
    }

    /// Update pigment once per real impression, sampling the immutable
    /// underlying layer rather than accidentally feeding back the preview.
    pub fn pick(
        &mut self,
        brush: &Brush,
        dab: &mut Dab,
        foreground: Color,
        mut read: impl FnMut(u32, u32) -> Color,
        [w, h]: [u32; 2],
    ) {
        // The preview caller may still hold the unresolved source preset.
        // Its sampler has already chosen the target-depth walker and added
        // the marker only when that walker is the classic wet pen.
        let contact = brush.contact_wash();
        if contact || dab.pickup.is_some() || (brush.classic() && brush.classic_wash()) {
            self.wash(brush, dab, contact.then_some(foreground), read, [w, h]);
            return;
        }
        let distance = dab.distance;
        let diameter = dab.radius as f64 * 2.0;
        let travel = ((distance - self.previous) / diameter.max(2.0)).clamp(0.001, 4.0);
        self.previous = distance;
        let radius = brush.pickup_blur as f64 * (diameter * 0.41).clamp(0.2, 138.0);
        let mut sample = [0.0_f64; 4];
        let mut add = |dx: f64, dy: f64, weight: f64| {
            let x = dab.x as f64 + dx;
            let y = dab.y as f64 + dy;
            if x >= 0.0 && y >= 0.0 && x < w as f64 && y < h as f64 {
                let color = read(x as u32, y as u32);
                let alpha = color[3] as f64 * weight / 65535.0;
                for i in 0..3 {
                    sample[i] += color[i] as f64 * alpha;
                }
                sample[3] += alpha;
            }
        };
        if radius <= 0.45 {
            add(0.0, 0.0, 1.0);
        } else {
            add(0.0, 0.0, 0.24);
            let diagonal = radius * 0.707;
            for side in [-1.0, 1.0] {
                add(side * radius, 0.0, 0.095);
                add(0.0, side * radius, 0.095);
                add(side * diagonal, diagonal, 0.095);
                add(side * diagonal, -diagonal, 0.095);
            }
        }
        let alpha = sample[3].min(1.0);
        let water = dab.dilution as f64;
        if alpha == 0.0 && self.supply.is_none() {
            if brush.wet_alpha {
                dab.flow *= (1.0 - water * 0.95) as f32;
            }
            return;
        }
        let [r, g, b, _] = dab.color.map(f64::from);
        let pigment = [r, g, b];
        let supply = self.supply.get_or_insert(pigment);
        for k in 0..3 {
            sample[k] = if alpha > 0.0 {
                sample[k] / alpha
            } else {
                supply[k]
            };
        }
        let rate = if self.pickup.is_none() {
            1.0
        } else {
            let delay = 1.7 * (brush.drag as f64).powi(2);
            1.0 - (-travel / delay.max(0.025)).exp()
        };
        let carry = self.pickup.get_or_insert(sample);
        carry[3] += rate * (alpha - carry[3]);
        let tint = water + brush.wetness as f64 * (1.0 - water);
        let strength = if brush.wet_alpha {
            dab.flow *= (1.0 - water * (1.0 - carry[3]) * 0.95) as f32;
            tint
        } else {
            tint * carry[3]
        };
        for k in 0..3 {
            carry[k] += rate * alpha * (sample[k] - carry[k]);
            supply[k] += brush.color_pickup as f64 * rate * alpha * (carry[k] - supply[k]);
            let base = if brush.color_pickup > 0.0 {
                supply[k]
            } else {
                pigment[k]
            };
            dab.color[k] = (base + strength * (carry[k] - base)).round() as u16;
        }
    }
}
