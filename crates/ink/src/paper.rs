//! Optional paper coordinates. A material uses 256 reference units per
//! repeat, independent of the source resolution and the current view zoom.

use crate::dynamics::{Mark, Sequence};
use crate::symmetry::Arm;
use crate::{Brush, Texture, fraction};
use serde::{Deserialize, Serialize};
use std::{
    cell::RefCell,
    collections::VecDeque,
    sync::{Arc, Mutex, Weak},
};

#[cfg(test)]
#[path = "tests/sheets.rs"]
mod tests;
mod recipe;
#[cfg(test)]
pub(crate) use recipe::clear_measurement_recipes;
pub use recipe::{PaperBlend, PaperKind, PaperRecipe};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum PaperMapping {
    #[default]
    Fixed,
    Rotate,
    Warp,
}

/// Relative scale follows the diameter of the actual impression. Phase is
/// fixed for one stroke. Offset, angle and scale vary on each impression.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct PaperMotion {
    pub mapping: PaperMapping,
    pub relative: bool,
    pub phase: f32,
    pub offset: f32,
    pub angle: f32,
    pub scale: f32,
}

/// Optional material treatment, separate from the position of the sheet.
/// Inversion is relative to the stored A16 plane. An importer which already
/// inverted the pixels must leave this switch off.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct PaperSurface {
    pub softness: f32,
    pub structure: f32,
    pub invert: bool,
}

impl Brush {
    pub fn tilted_paper(&self) -> bool {
        self.tilt && self.controls.paper_gradation.is_some_and(|g| g > 0.)
            && self.paper_enabled() && !self.controls.closed_fill && !self.has_ribbon()
    }

    /// The GPU fixed sheet projection cannot predict these coordinates.
    /// Retain the recipe when detaching a source from an editable preset.
    pub fn moving_paper(&self) -> bool {
        self.controls.paper_motion.is_some_and(|m| m != PaperMotion::default())
            && self.paper_enabled() && !self.controls.closed_fill && !self.has_ribbon()
    }

    pub fn prepared_paper_required(&self) -> bool {
        if self.controls.paper_recipe.is_some() && self.has_paper_source()
            && self.texture_strength > 0. && !self.has_ribbon()
        { return true; }
        self.controls.paper_surface.is_some_and(|s| s != PaperSurface::default())
            && self.paper_enabled() && !self.controls.closed_fill && !self.has_ribbon()
    }

    /// Called only on the rasterizer's private stroke copy. Replay reuses
    /// this plane. Editing, serialization and action IDs use the untouched source.
    pub(crate) fn prepare_surface(&mut self) {
        if self.tip_grain() { return; }
        let Some(surface) = self.controls.paper_surface else { return; };
        if !surface.filters() || !self.prepared_paper_required() { return; }
        let (Some(paper), Some(source)) = (self.paper, &self.texture) else { return; };
        let key = Treatment::new(surface, paper.depth);
        let owner = source.preview_owner();
        let result = LAST.with(|cache| {
            if let Some(item) = cache.borrow().as_ref()
                && item.key == key
                && item.owner.ptr_eq(&owner)
            {
                return item.map.clone();
            }
            let map = SHEETS.prepare(source, key);
            *cache.borrow_mut() = Some(Cached { owner, key, map: map.clone() });
            map
        });
        self.texture = Some(result);
    }
}

// Keep one 128 KiB sheet plus its optional mips per raster thread. The
// owner is a weak witness to a small allocation, never to the pixel slice.
struct Cached {
    owner: Weak<dyn Send + Sync>,
    key: Treatment,
    map: Texture,
}

thread_local! {
    static LAST: RefCell<Option<Cached>> = const { RefCell::new(None) };
}

const SIDE: usize = 256;

/// Only values used when preparing a physical sheet participate in this
/// key. Pose, zoom and strength are applied later, per impression. The
/// continuous softness slider selects one of five actual filter radii.
#[derive(Clone, Copy, PartialEq)]
struct Treatment {
    radius: usize,
    structure: f32,
    invert: bool,
    depth: f32,
}

impl Treatment {
    fn new(surface: PaperSurface, depth: f32) -> Self {
        let radius = if surface.softness > 0. {
            (5. * surface.softness).round().clamp(1., 5.) as usize
        } else { 0 };
        Self { radius, structure: surface.structure, invert: surface.invert, depth }
    }

    fn render(self, base: &[f32]) -> Texture {
        let mut words = Vec::with_capacity(base.len());
        for (i, &sample) in base.iter().enumerate() {
            let previous = i / SIDE * SIDE + (i + SIDE - 1) % SIDE;
            let below = (i + SIDE) % base.len();
            let enhanced = sample + self.structure * (base[previous] - base[below]);
            let adjusted = contrast(enhanced, self.depth, self.invert);
            words.push((adjusted * 65535.).round_ties_even() as u16);
        }
        let mut result = Texture::new(SIDE as u32, SIDE as u32, words).expect("bounded material");
        result.generated = true;
        result
    }
}

/// Two recently edited materials can be shared between the example,
/// scratch sheet and painting threads. Limit each entry to the original
/// 256-square float samples, one blur radius and the current A16 result.
/// No source pixels or stroke state are retained.
#[derive(Clone)]
struct Sheet {
    owner: Weak<dyn Send + Sync>,
    base: Arc<Vec<f32>>,
    blur: Option<(usize, Arc<Vec<f32>>)>,
    key: Treatment,
    map: Texture,
}

#[derive(Default)]
struct Sheets(Mutex<VecDeque<Sheet>>);
static SHEETS: Sheets = Sheets(Mutex::new(VecDeque::new()));

impl Sheets {
    fn prepare(&self, source: &Texture, key: Treatment) -> Texture {
        let owner = source.preview_owner();
        let prior = {
            let mut entries = self.0.lock().unwrap_or_else(|p| p.into_inner());
            let found = entries.iter().position(|e| e.owner.ptr_eq(&owner));
            found.map(|i| {
                let last = entries.remove(i).unwrap();
                entries.push_back(last.clone());
                last
            })
        };
        // Never wait for another thread's resampling or convolution. Two
        // simultaneous misses can compute independently. Only immutable
        // results are shared, and each caller returns its own requested key.
        let (base, mut blur) = match prior {
            Some(old) if old.key == key => return old.map,
            Some(old) => (old.base, old.blur),
            None => (Arc::new(resample(source)), None),
        };
        let samples = if key.radius == 0 {
            &base
        } else {
            if blur.as_ref().is_none_or(|(r, _)| *r != key.radius) {
                let mut next = base.to_vec();
                smooth(&mut next, key.radius);
                blur = Some((key.radius, Arc::new(next)));
            }
            &blur.as_ref().unwrap().1
        };
        let map = key.render(samples);
        let mut entries = self.0.lock().unwrap_or_else(|p| p.into_inner());
        entries.retain(|e| e.owner.strong_count() != 0 && !e.owner.ptr_eq(&owner));
        if entries.len() >= 2 { entries.pop_front(); }
        entries.push_back(Sheet { owner, base, blur, key, map: map.clone() });
        map
    }
}

impl PaperSurface {
    pub(crate) fn normalized(mut self) -> Option<Self> {
        self.softness = fraction(self.softness);
        self.structure = fraction(self.structure);
        (self != Self::default()).then_some(self)
    }

    pub(crate) fn filters(self) -> bool {
        self.softness > 0. || self.structure > 0.
    }

    #[cfg(test)]
    fn build(self, source: &Texture, depth: f32) -> Texture {
        let mut base = resample(source);
        if self.softness > 0. {
            smooth(&mut base, (5. * self.softness).round().clamp(1., 5.) as usize);
        }
        Treatment::new(self, depth).render(&base)
    }
}

#[inline]
pub(crate) fn contrast(sample: f32, depth: f32, invert: bool) -> f32 {
    let v = if invert { 1. - sample } else { sample };
    ((v - depth * 0.23) / (1. - depth * 0.57).max(0.15)).clamp(0., 1.)
}

/// Each output texel receives area weights on a shrinking axis and a
/// bilinear pair on an expanding axis. The two axes are independent so a
/// wide, short source retains all detail on the short side.
struct Weights {
    starts: Vec<usize>,
    entries: Vec<(usize, f64)>,
}

impl Weights {
    fn new(n: usize) -> Self {
        let mut starts = Vec::with_capacity(SIDE+1);
        let mut entries = Vec::with_capacity(n + 2 * SIDE);
        for out in 0..SIDE {
            starts.push(entries.len());
            if n >= SIDE {
                let (a,b) = (out * n, (out+1) * n);
                for i in a / SIDE..b.div_ceil(SIDE) {
                    let width = b.min((i + 1) * SIDE) - a.max(i * SIDE);
                    entries.push((i, width as f64 / n as f64));
                }
            } else {
                let sample = ((out as f64 + 0.5) * n as f64 / SIDE as f64 - 0.5)
                    .clamp(0., (n-1) as f64);
                let first = sample as usize;
                let t = sample.fract();
                entries.push((first, 1.-t));
                if t > 0. { entries.push((first+1, t)); }
            }
        }
        starts.push(entries.len());
        Self { starts, entries }
    }
    fn at(&self, index: usize) -> &[(usize, f64)] {
        &self.entries[self.starts[index]..self.starts[index+1]]
    }
}

fn resample(source: &Texture) -> Vec<f32> {
    let width = source.width() as usize;
    let height = source.height() as usize;
    let alpha = source.coverage();
    if (width,height) == (SIDE,SIDE) {
        return alpha.iter().map(|&v| f32::from(v) / 65535.).collect();
    }
    let columns = Weights::new(width);
    let rows = Weights::new(height);
    let mut output = Vec::with_capacity(SIDE*SIDE);
    // Stream source rows into one bounded accumulator. No full-resolution
    // float image or source-sized reduction pyramid is needed here.
    for y in 0..SIDE {
        let mut sums = [0.; SIDE];
        for &(index, wy) in rows.at(y) {
            let row = &alpha[index*width..(index+1)*width];
            for (x, sum) in sums.iter_mut().enumerate() {
                let mut value = 0.;
                for &(i, wx) in columns.at(x) {
                    value += f64::from(row[i]) * wx;
                }
                *sum += value * wy;
            }
        }
        output.extend(sums.map(|sum| (sum / 65535.) as f32));
    }
    output
}

fn smooth(values: &mut [f32], radius: usize) {
    let mut weights = [0.; 11];
    let active = &mut weights[..2*radius+1];
    for (i, w) in active.iter_mut().enumerate() {
        let t = i as f64 / radius as f64 - 1.;
        *w = (-2. * t * t).exp();
    }
    let total: f64 = active.iter().sum();
    let mut scratch = vec![0.; SIDE * SIDE];
    let pass = |src: &[f32], dst: &mut [f32]| {
        // Transpose each pass to keep the next pass contiguous as well.
        for (y, row) in src.chunks_exact(SIDE).enumerate() {
            for x in 0..SIDE {
                let mut sum = 0.;
                for (i, w) in active.iter().enumerate() {
                    sum += f64::from(row[(x + SIDE + i - radius) % SIDE]) * w;
                }
                dst[x*SIDE+y] = (sum / total) as f32;
            }
        }
    };
    pass(values, &mut scratch);
    pass(&scratch, values);
}

pub(crate) struct Plane {
    pub basis: [f32; 4],
    pub anchor: [f32; 4],
    pub level: f32,
}

impl PaperMotion {
    pub(crate) fn normalized(mut self) -> Option<Self> {
        self.phase = fraction(self.phase);
        self.offset = fraction(self.offset);
        self.angle = fraction(self.angle);
        self.scale = fraction(self.scale);
        (self != Self::default()).then_some(self)
    }

    /// Save the stream position with a primary mark. Mirrored copies
    /// evaluate identical variation without consuming a second sequence.
    pub(crate) fn advance(self, generator: &mut Sequence) {
        let draws = u8::from(self.scale > 0.) + 2 * u8::from(self.offset > 0.)
            + u8::from(self.angle > 0.);
        for _ in 0..draws { generator.unit64(); }
    }

    pub(crate) fn project(self, brush: &Brush, tex: &Texture, mark: Mark,
        arm: Arm, size: [u32; 2]) -> Plane
    {
        let dab = mark.dab;
        let seed = mark.seed as u32;
        let phase = |factor| f64::from(seed.wrapping_mul(factor)) * f64::from(self.phase)
            / 4294967296.;
        let mut u = phase(0x853a_e93b);
        let mut v = phase(0x9e37_79b9);
        let mut scale = (2. * f64::from(brush.texture_scale)).clamp(0.2, 8.);
        if self.relative {
            scale *= (f64::from(dab.radius) / 32.).clamp(0.125, 12.);
        }
        let mut stream = Sequence(mark.paper_cursor.expect("primary paper").get());
        if self.scale > 0. {
            scale *= ((2. * stream.unit64() - 1.) * f64::from(self.scale)).exp2();
        }
        if self.offset > 0. {
            u += stream.unit64() * f64::from(self.offset);
            v += stream.unit64() * f64::from(self.offset);
        }
        let direction = f64::from(mark.direction);
        let mut theta = f64::from(brush.texture_angle);
        if self.mapping != PaperMapping::Fixed { theta += direction; }
        if self.angle > 0. {
            theta += (2. * stream.unit64() - 1.) * f64::from(self.angle) * std::f64::consts::PI;
        }
        let height = 256. * scale;
        let width = height * f64::from(brush.paper.expect("paper material").stretch);
        let (s, c) = theta.sin_cos();
        let du = [c / width, s / width];
        let dv = [-s / height, c / height];

        // Establish the original trajectory's paper coordinates before
        // rotating or reflecting the local stamp into each symmetry arm.
        let [x, y] = [dab.x, dab.y];
        let (px, py) = if self.mapping == PaperMapping::Warp {
            let (a,b) = direction.sin_cos();
            (dab.distance * b, dab.distance * a)
        } else if matches!(arm, Arm::Original) {
            (f64::from(x), f64::from(y))
        } else {
            let [w, h] = size.map(|v| v as f32);
            let [cx, cy] = brush.symmetry_center.map_or([w * 0.5, h * 0.5],
                |[x, y]| [x.min(w), y.min(h)]);
            let inverse = |axis| {
                let [a, b] = arm.vector(axis);
                (f64::from(x) - f64::from(cx)) * f64::from(a)
                    + (f64::from(y) - f64::from(cy)) * f64::from(b)
            };
            (f64::from(cx) + inverse([1., 0.]), f64::from(cy) + inverse([0., 1.]))
        };
        // Keep only the fractional phase in the f32 scanline hot loop.
        // This avoids throwing away the subpixel part of a very long arc.
        let origin = |offset: f64, axis: [f64; 2]| {
            (offset + px * axis[0] + py * axis[1]).rem_euclid(1.) as f32
        };
        let anchor = [x, y, origin(u, du), origin(v, dv)];
        let [ux, uy] = arm.vector(du.map(|v| v as f32));
        let [vx, vy] = arm.vector(dv.map(|v| v as f32));
        let level = (width / f64::from(tex.width())).min(height / f64::from(tex.height()));
        Plane { basis: [ux, uy, vx, vy], anchor, level: level as f32 }
    }
}
