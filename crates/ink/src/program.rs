//! Small deterministic recipes for a monochrome head. Generated coverage
//! follows the moving tip, unlike a paper grain fixed in document space.
//! The worker prepares one immutable mask for each size at stroke start.

use crate::{Brush, Texture, TipShape, dynamics::Sequence, finite};
use serde::{Deserialize, Serialize, Serializer};
use std::collections::VecDeque;
use std::sync::Mutex;
mod painter;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Program {
    Grain,
    Chalk,
    Pastel,
    Flat,
    Bristle,
    Spray,
    Water,
    Pencil,
    FinePencil,
    Charcoal,
    CloudCharcoal,
    SquareCharcoal,
    InkWash,
    Marker,
    StreakMarker,
}

impl Program {
    pub const fn shape(self) -> TipShape {
        TipShape::Procedural { kind: self, flip_x: false, flip_y: false }
    }
}

pub(super) fn serialize_tip<S: Serializer>(
    tip: &Option<Texture>, serializer: S,
) -> Result<S::Ok, S::Error> {
    tip.as_ref().filter(|tex| !tex.generated).serialize(serializer)
}

#[derive(Clone, Copy, PartialEq, Eq)]
struct Spec {
    shape: TipShape,
    edge: u16,
    hardness: u32,
}

impl Spec {
    fn new(shape: TipShape, diameter: f32, hardness: f32) -> Self {
        Self {
            shape,
            edge: (2. * finite(diameter, 1.)).ceil().clamp(64., 512.) as u16,
            hardness: finite(hardness, 1.).clamp(0., 1.).to_bits(),
        }
    }

    fn pixels(self) -> usize { usize::from(self.edge).pow(2) }

    /// Build and reduce outside the cache lock. Racing workers may prepare
    /// the same head, but no preview waits behind a large mask calculation.
    fn ready(self) -> Texture {
        if let Some(found) = self.cached() { return found; }
        let texture = self.render();
        texture.prepare();
        if let Ok(mut cache) = CACHE.try_lock() {
            if let Some(found) = cache.get(self) { return found; }
            cache.insert(self, texture.clone());
        }
        texture
    }

    fn cached(self) -> Option<Texture> { CACHE.try_lock().ok()?.get(self) }

    fn render(self) -> Texture {
        let TipShape::Procedural { kind, flip_x, flip_y } = self.shape else {
            unreachable!("a recipe must identify its procedural head");
        };
        let n = usize::from(self.edge);
        let hardness = f64::from(f32::from_bits(self.hardness));
        let mut words = vec![0u16; n * n];
        let mut noise = Sequence(942);
        match kind {
            Program::Pencil | Program::FinePencil | Program::Charcoal | Program::CloudCharcoal
            | Program::SquareCharcoal | Program::InkWash | Program::Marker | Program::StreakMarker => {
                painter::render(&mut words, n, kind, hardness);
            }
            Program::Bristle => fibers(&mut words, n, &mut noise),
            Program::Spray => droplets(&mut words, n, &mut noise),
            Program::Pastel | Program::Flat => {
                let powers: Vec<_> = (0..n).map(|k| (2. * k as f64 / n as f64 - 1.).powi(8)).collect();
                let contrast = 1. / (0.66 * (1. - hardness)).max(0.004);
                for (row, y) in words.chunks_exact_mut(n).zip(&powers) {
                    for (slot, x) in row.iter_mut().zip(&powers) {
                        let edge = (x + y).sqrt().sqrt().sqrt();
                        let gain = ((1. - edge) * contrast).clamp(0., 1.);
                        let draw = noise.unit64();
                        let fiber = if kind == Program::Flat { 0.77 + 0.23 * draw } else { draw * draw };
                        *slot = alpha(gain * fiber);
                    }
                }
            }
            Program::Chalk | Program::Grain | Program::Water => {
                let r = n as f64 * 0.5;
                for (i, row) in words.chunks_exact_mut(n).enumerate() {
                    let y = i as f64 + 0.5 - r;
                    for (j, slot) in row.iter_mut().enumerate() {
                        // Random advancement includes the transparent
                        // corners. In chalk a rejected speck takes one draw.
                        let value = noise.unit64();
                        let density = match kind {
                            Program::Grain => value * value * value,
                            Program::Chalk if value > 0.37 => noise.unit64(),
                            Program::Chalk => 0.,
                            _ => 0.48 + value * 0.52,
                        };
                        let x = j as f64 + 0.5 - r;
                        let d = (x * x + y * y).sqrt();
                        let base = disc(d, r, hardness);
                        let mut word = alpha(base * density);
                        if kind == Program::Water {
                            let outer = (0.9215 * r + 0.5 - d).clamp(0., 1.);
                            let inner = (0.8785 * r + 0.5 - d).clamp(0., 1.);
                            let ring = (outer - inner) * 0.13;
                            word = overlay(word, ring);
                        }
                        *slot = word;
                    }
                }
            }
        }
        if flip_x {
            for row in words.chunks_exact_mut(n) { row.reverse(); }
        }
        if flip_y {
            let (upper, lower) = words.split_at_mut(n * (n / 2));
            for (a, b) in upper.chunks_exact_mut(n).zip(lower.rchunks_exact_mut(n)) {
                a.swap_with_slice(b);
            }
        }
        let mut texture = Texture::new(n as u32, n as u32, words).unwrap();
        texture.generated = true;
        texture
    }
}

// The source mask is byte coverage, not the destination. After promotion
// the reduction pyramid, interpolation and pigment accumulation keep 16 bits.
fn alpha(t: f64) -> u16 {
    (t.clamp(0., 1.) * 255.).round_ties_even() as u16 * 257
}

fn overlay(old: u16, opacity: f64) -> u16 {
    let old = f64::from(old) / 65535.;
    alpha(old + (1. - old) * opacity)
}

fn disc(distance: f64, radius: f64, hardness: f64) -> f64 {
    let coverage = (0.999 * radius + 0.5 - distance).clamp(0., 1.);
    if hardness >= 0.995 { return coverage; }
    let edge = hardness.min(0.98);
    let t = ((distance / radius - edge) / (1. - edge)).clamp(0., 1.);
    let value = if t < 0.48 { 255. - t * (124. / 0.48) } else { (1. - t) * (131. / 0.52) };
    (value * coverage).round_ties_even() / 255.
}

/// Integrate the fractional overlap of narrow bristles rather than dropping
/// one whose centre happens to land between two texels.
fn fibers(words: &mut [u16], n: usize, random: &mut Sequence) {
    let side = n as f64;
    for _ in 0..58 {
        let ink = 0.12 + 0.88 * random.unit64();
        let width = (0.005 + 0.02 * random.unit64()) * side;
        let left = random.unit64() * side;
        let top = (0.175 + 0.185 * random.unit64()) * side;
        let height = (0.37 + 0.265 * random.unit64()) * side;
        let bottom = top + height;
        let right = left + width;
        for y in top.floor() as usize..(bottom.ceil() as usize).min(n) {
            let h = bottom.min(y as f64 + 1.) - top.max(y as f64);
            for x in left.floor() as usize..(right.ceil() as usize).min(n) {
                let w = right.min(x as f64 + 1.) - left.max(x as f64);
                let p = &mut words[y * n + x];
                *p = overlay(*p, ink * w * h);
            }
        }
    }
}

fn droplets(words: &mut [u16], n: usize, random: &mut Sequence) {
    let half = n as f64 * 0.5;
    for _ in 0..98 {
        let (dy, dx) = (random.unit64() * std::f64::consts::TAU).sin_cos();
        let reach = half * random.unit64();
        let (cx, cy) = (half + reach * dx, half + reach * dy);
        let ink = 0.32 + 0.68 * random.unit64();
        let r = (0.006 + 0.047 * random.unit64().powi(3)) * half;
        for y in (cy - r).floor() as usize..((cy + r).ceil() as usize).min(n) {
            for x in (cx - r).floor() as usize..((cx + r).ceil() as usize).min(n) {
                // Integrate small dots with four vertical chord samples,
                // including subpixel droplets near the mask boundary.
                let low = (cx - r).max(x as f64);
                let high = (cx + r).min(x as f64 + 1.);
                let step = (high - low) * 0.25;
                let mut area = 0.;
                for k in 0..4 {
                    let dx = low - cx + (f64::from(k) + 0.5) * step;
                    let h = (r * r - dx * dx).max(0.).sqrt();
                    area += ((cy + h).min(y as f64 + 1.) - (cy - h).max(y as f64)).max(0.) * step;
                }
                let p = &mut words[y * n + x];
                *p = overlay(*p, ink * area);
            }
        }
    }
}

struct Cache {
    pixels: usize,
    heads: VecDeque<(Spec, Texture)>,
}

const PIXELS: usize = 1024 * 1024;
const ITEMS: usize = 24;
static CACHE: Mutex<Cache> = Mutex::new(Cache { pixels: 0, heads: VecDeque::new() });

impl Cache {
    fn get(&mut self, key: Spec) -> Option<Texture> {
        let index = self.heads.iter().position(|(id, _)| *id == key)?;
        let (_, head) = self.heads.remove(index)?;
        self.heads.push_back((key, head.clone()));
        Some(head)
    }

    fn insert(&mut self, key: Spec, head: Texture) {
        while self.heads.len() >= ITEMS || self.pixels + key.pixels() > PIXELS {
            let (id, _) = self.heads.pop_front().unwrap();
            self.pixels -= id.pixels();
        }
        self.pixels += key.pixels();
        self.heads.push_back((key, head));
    }
}

impl Brush {
    pub fn has_procedural(&self) -> bool {
        matches!(self.shape, TipShape::Procedural { .. })
            || self.dual.as_ref().is_some_and(|s| matches!(s.shape, TipShape::Procedural { .. }))
    }

    /// Conservative upper bound for the worker's mask construction,
    /// including the source, reduction levels, and temporary scanlines.
    pub fn procedural_bytes(&self) -> usize {
        let cost = |shape, size| {
            if matches!(shape, TipShape::Procedural { .. }) {
                6 * Spec::new(shape, size, 1.).pixels() + 32768
            } else { 0 }
        };
        cost(self.shape, self.size)
            + self.dual.as_ref().map_or(0, |d| cost(d.shape, self.size * d.scale))
    }

    /// Use on a temporary stroke copy. Actual user-supplied image planes
    /// always take priority and are never inserted into the program cache.
    pub fn prepare_procedural(&mut self) {
        let _ = self.programs(|spec| Some(spec.ready()));
    }

    /// All-or-nothing, nonblocking preview lookup. A cache miss, including
    /// a contended lock, means the caller should use authoritative pixels.
    pub fn attach_prepared(&mut self) -> bool {
        self.programs(Spec::cached).is_some()
    }

    fn programs(&mut self, fetch: impl Fn(Spec) -> Option<Texture>) -> Option<()> {
        let resolve = |shape, size, hardness, present: &Option<Texture>| -> Option<Option<Texture>> {
            if present.as_ref().is_some_and(|t| !t.generated) { return Some(present.clone()); }
            if !matches!(shape, TipShape::Procedural { .. }) { return Some(None); }
            fetch(Spec::new(shape, size, hardness)).map(Some)
        };
        let first = resolve(self.shape, self.size, self.hardness, &self.tip)?;
        if let Some(tip) = self.dual.as_mut() {
            tip.tip = resolve(tip.shape, self.size * tip.scale, tip.hardness, &tip.tip)?;
        }
        self.tip = first;
        Some(())
    }
}

#[test]
fn bounded_cache_retains_recent_immutable_masks_without_pinning_evicted_entries() {
    let mut cache = Cache { pixels: 0, heads: VecDeque::new() };
    let key = |i| Spec::new(Program::Chalk.shape(), i as f32, 0.5);
    let temp = Texture::new(1, 1, vec![2073]).unwrap();
    for d in 33..33+ITEMS { cache.insert(key(d), temp.clone()); }
    let first = cache.get(key(33)).unwrap();
    cache.insert(key(58), temp.clone());
    assert!(cache.get(key(34)).is_none());
    assert!(cache.get(key(33)).is_some());
    for d in 240..=256 {
        cache.insert(key(d), temp.clone());
        assert!(cache.pixels <= PIXELS && cache.heads.len() <= ITEMS);
    }
    assert!(cache.get(key(33)).is_none());
    assert_eq!(first.coverage(), &[2073]);
}
