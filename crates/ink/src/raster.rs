use crate::color::{erase, mix, mul, over, unit};
use crate::{Brush, Color, Dab, Surface, Tool};
use std::collections::HashMap;

/// A partially opaque stroke must composite its accumulated paint on top of
/// the untouched pixel. A fully opaque, unmasked stroke needs no extra pages.
const SIDE: usize = 32;

#[derive(Clone, Copy, Default)]
struct Deposit {
    original: Color,
    coverage: u16,
}

impl Deposit {
    fn add(&mut self, pixel: Color, amount: u16) -> (Color, u16) {
        if self.coverage == 0 {
            self.original = pixel;
        }
        self.coverage += mul(u16::MAX - self.coverage, amount);
        (self.original, self.coverage)
    }
}

#[derive(Default)]
pub(crate) struct Raster {
    pages: HashMap<(u32, u32), Box<[Deposit]>>,
    changes: Vec<Color>,
    drag: DragRows,
}

impl Raster {
    pub(crate) fn draw(
        &mut self,
        surface: &mut impl Surface,
        tool: Tool,
        brush: &Brush,
        dab: Dab,
        prior: Option<Dab>,
        flow: f32,
    ) {
        let locked = surface.alpha_lock();
        if tool == Tool::Eraser && locked {
            return;
        }
        let cap = match tool {
            Tool::Brush => mul(unit(brush.opacity), dab.color[3]),
            Tool::Eraser => unit(brush.opacity),
            Tool::Smudge => unit(brush.opacity * brush.smudge_strength),
        };
        if cap == 0 {
            return;
        }
        let [w, h] = surface.size();
        let pad = dab.radius + 1.0;
        let left = (dab.x - pad).floor() as u32;
        let right = ((dab.x + pad).ceil() as u32).min(w);
        let top = (dab.y - pad).floor() as u32;
        let bottom = ((dab.y + pad).ceil() as u32).min(h);
        if left >= right || top >= bottom {
            return;
        }
        let mut delta = [0.0, 0.0];
        if tool == Tool::Smudge {
            let Some(old) = prior else { return };
            delta = [old.x - dab.x, old.y - dab.y];
            if delta == [0.0, 0.0] {
                return;
            }
        }
        let head = Head::new(dab);
        for row in 0..bottom - top {
            // Read in the direction opposite the drag so each source row is
            // consumed before it is overwritten, including subpixel offsets.
            let y = if delta[1] < 0.0 {
                bottom - row - 1
            } else {
                top + row
            };
            if tool == Tool::Smudge {
                self.drag.read(surface, left, right, y, delta);
            }
            let mut x = left;
            while x < right {
                let pixels = surface.row(x, y);
                let mask = surface.mask(x, y);
                let mut n = pixels.len().min((right - x) as usize);
                if let Some(values) = mask {
                    n = n.min(values.len());
                }
                let capped = tool != Tool::Smudge && (mask.is_some() || cap != u16::MAX);
                if capped {
                    n = n.min(SIDE - x as usize % SIDE);
                }
                assert!(n > 0, "empty surface span inside the canvas");
                let mut page = if capped {
                    if mask.is_some_and(|values| values[..n].iter().all(|v| *v == 0)) {
                        x += n as u32;
                        continue;
                    }
                    Some(
                        self.pages
                            .entry((x / SIDE as u32, y / SIDE as u32))
                            .or_insert_with(|| {
                                vec![Deposit::default(); SIDE * SIDE].into_boxed_slice()
                            }),
                    )
                } else {
                    None
                };
                let mut first = n;
                let mut last = 0;
                self.changes.clear();
                self.changes.extend_from_slice(&pixels[..n]);
                for i in 0..n {
                    let src = pixels[i];
                    if (locked || tool == Tool::Eraser) && src[3] == 0 {
                        continue;
                    }
                    let coverage = head.coverage(x as f32 + i as f32 + 0.5, y as f32 + 0.5);
                    let amount = unit(coverage * flow);
                    if amount == 0 {
                        continue;
                    }
                    let limit = mask.map_or(cap, |values| mul(cap, values[i]));
                    if limit == 0 {
                        continue;
                    }
                    let (base, total) = if let Some(tile) = page.as_mut() {
                        let index = (y as usize % SIDE) * SIDE + (x as usize % SIDE) + i;
                        tile[index].add(src, amount)
                    } else {
                        (src, amount)
                    };
                    let weight = mul(total, limit);
                    let color = match tool {
                        Tool::Brush => over(base, dab.color, weight, locked),
                        Tool::Eraser => erase(base, weight),
                        Tool::Smudge => {
                            let sample = self.drag.samples[(x - left) as usize + i];
                            if locked {
                                over(src, sample, mul(weight, sample[3]), true)
                            } else {
                                mix(src, sample, weight)
                            }
                        }
                    };
                    if color != src {
                        self.changes[i] = color;
                        first = first.min(i);
                        last = i + 1;
                    }
                }
                // A transparent eraser, a selection hole or paint identical
                // to its background must not allocate or dirty a tile.
                while first < last {
                    let dst = surface.row_mut(x + first as u32, y);
                    let len = dst.len().min(last - first);
                    assert!(len > 0, "empty writable surface span");
                    dst[..len].copy_from_slice(&self.changes[first..first + len]);
                    first += len;
                }
                x += n as u32;
            }
        }
    }
}

struct Head {
    dab: Dab,
    sin: f32,
    cos: f32,
    inv_x: f32,
    inv_y: f32,
    inner_sq: f32,
    outer_sq: f32,
    area: f32,
}

impl Head {
    fn new(dab: Dab) -> Self {
        let (sin, cos) = dab.angle.sin_cos();
        let rx = dab.radius.max(0.5);
        let ry = (dab.radius * dab.ratio).max(0.5);
        let fringe = 0.5 / ry;
        Self {
            dab,
            sin,
            cos,
            inv_x: 1.0 / rx,
            inv_y: 1.0 / ry,
            inner_sq: (dab.hardness - fringe).max(0.0).powi(2),
            outer_sq: (1.0 + fringe).powi(2),
            area: (dab.radius / rx) * (dab.radius * dab.ratio / ry),
        }
    }

    #[inline]
    fn coverage(&self, x: f32, y: f32) -> f32 {
        let dx = x - self.dab.x;
        let dy = y - self.dab.y;
        let u = (dx * self.cos + dy * self.sin) * self.inv_x;
        let v = (dy * self.cos - dx * self.sin) * self.inv_y;
        let d2 = u * u + v * v;
        if d2 <= self.inner_sq {
            return self.area;
        }
        if d2 >= self.outer_sq {
            return 0.0;
        }
        let d = d2.sqrt();
        let half = if self.inv_x == self.inv_y {
            0.5 * self.inv_x
        } else {
            // The projected width of one screen-independent document pixel
            // varies across an ellipse. Use the local distance gradient.
            0.5 * ((u * self.inv_x).powi(2) + (v * self.inv_y).powi(2)).sqrt() / d
        };
        let start = (self.dab.hardness - half).max(0.0);
        let end = 1.0 + half;
        self.area * ((end - d) / (end - start)).clamp(0.0, 1.0)
    }
}

/// Two fetched rows and one result row, independent of the canvas area.
#[derive(Default)]
struct DragRows {
    top: Vec<Color>,
    bottom: Vec<Color>,
    samples: Vec<Color>,
}

impl DragRows {
    fn read(&mut self, surface: &impl Surface, left: u32, right: u32, y: u32, delta: [f32; 2]) {
        let [w, h] = surface.size();
        let sx = delta[0].clamp(-(w as f32), w as f32);
        let sy = delta[1].clamp(-(h as f32), h as f32);
        let tx = unit(sx - sx.floor());
        let ty = unit(sy - sy.floor());
        let x0 = left as i64 + sx.floor() as i64;
        let y0 = y as i64 + sy.floor() as i64;
        let len = (right - left) as usize;
        read_span(surface, x0, y0, len + 1, &mut self.top);
        if ty != 0 {
            read_span(surface, x0, y0 + 1, len + 1, &mut self.bottom);
        }
        self.samples.clear();
        for k in 0..len {
            let a = mix(self.top[k], self.top[k + 1], tx);
            self.samples.push(if ty == 0 {
                a
            } else {
                let b = mix(self.bottom[k], self.bottom[k + 1], tx);
                mix(a, b, ty)
            });
        }
    }
}

fn read_span(surface: &impl Surface, left: i64, y: i64, len: usize, out: &mut Vec<Color>) {
    let [w, h] = surface.size();
    let y = y.clamp(0, h as i64 - 1) as u32;
    out.clear();
    if left < 0 {
        out.resize(len.min((-left) as usize), surface.row(0, y)[0]);
    }
    while out.len() < len {
        let x = left + out.len() as i64;
        if x >= w as i64 {
            out.resize(len, surface.row(w - 1, y)[0]);
            break;
        }
        let row = surface.row(x as u32, y);
        assert!(!row.is_empty(), "empty smudge source span");
        out.extend_from_slice(&row[..row.len().min(len - out.len())]);
    }
}
