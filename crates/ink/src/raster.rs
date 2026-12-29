use crate::color::{erase, mul, over, unit};
use crate::dynamics::Mark;
use crate::head::Head;
use crate::liquid::Originals;
use crate::{Brush, Color, Dab, Surface, Tool};
use std::collections::HashMap;

/// A partially opaque stroke must composite its accumulated paint on top of
/// the untouched pixel. A fully opaque, unmasked stroke needs no extra pages.
const SIDE: usize = 32;

#[derive(Clone, Copy, Default)]
struct Deposit {
    original: Color,
    paint: Color,
}

impl Deposit {
    fn add(&mut self, pixel: Color, ink: Color, amount: u16) -> (Color, Color) {
        if self.paint[3] == 0 {
            self.original = pixel;
        }
        self.paint = over(self.paint, ink, amount, false);
        (self.original, self.paint)
    }
}

#[derive(Default)]
pub(crate) struct Raster {
    pub originals: Originals,
    pub capture: bool,
    pages: HashMap<(u32, u32), Box<[Deposit]>>,
    changes: Vec<Color>,
    drag: DragRows,
}

impl Raster {
    pub fn rewind(&mut self, surface: &mut impl Surface) {
        if surface.has_baseline() {
            surface.reset_to_baseline();
        } else {
            self.originals.restore(surface);
        }
        self.pages.clear();
    }

    pub(crate) fn draw(
        &mut self,
        surface: &mut impl Surface,
        tool: Tool,
        brush: &Brush,
        mark: Mark,
        prior: Option<Dab>,
    ) {
        let dab = mark.dab;
        let flow = mark.flow;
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
        let head = Head::new(brush, mark);
        let [left, top, right, bottom] = head.bounds(w, h);
        if left >= right || top >= bottom {
            return;
        }
        let mut delta = [0.0, 0.0];
        if tool == Tool::Smudge {
            let Some(old) = prior else { return };
            let (dx, dy) = (old.x - dab.x, old.y - dab.y);
            let reach = 2.0_f32.max(brush.size * 0.25);
            let gain = 2.0 * brush.drag * reach / dx.hypot(dy).max(reach);
            delta = [dx * gain, dy * gain];
            if delta == [0.0, 0.0] {
                return;
            }
        }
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
                    let (base, paint) = if let Some(tile) = page.as_mut() {
                        let index = (y as usize % SIDE) * SIDE + (x as usize % SIDE) + i;
                        tile[index].add(src, dab.color, amount)
                    } else {
                        let mut paint = dab.color;
                        paint[3] = amount;
                        (src, paint)
                    };
                    let weight = mul(paint[3], limit);
                    let color = match tool {
                        Tool::Brush if weight == u16::MAX && !locked => [paint[0], paint[1], paint[2], weight],
                        Tool::Brush => over(base, paint, weight, locked),
                        Tool::Eraser => erase(base, weight),
                        Tool::Smudge => {
                            let sample = self.drag.samples[(x - left) as usize + i];
                            sample.blend(src, weight, locked)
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
                if self.capture && first < last {
                    self.originals.save(surface, x + first as u32, x + last as u32, y);
                }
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

/// Bilinear weights and the final destination are kept premultiplied until
/// the last rounding. Rounding an intermediate horizontal mix loses low bits.
#[derive(Clone, Copy)]
struct Pick {
    rgb: [f64; 3],
    alpha: f64,
}

impl Pick {
    fn blend(&self, dst: Color, weight: u16, locked: bool) -> Color {
        if weight == 0 || (locked && (dst[3] == 0 || self.alpha == 0.0)) {
            return dst;
        }
        let mut out = dst;
        let amount = weight as f64 / 65535.0;
        let keep = if locked {
            65535.0 - self.alpha * amount
        } else {
            dst[3] as f64 * (1.0 - amount)
        };
        let alpha = self.alpha * amount + keep;
        if !locked {
            out[3] = alpha.round() as u16;
        }
        if out[3] != 0 {
            for i in 0..3 {
                out[i] = ((self.rgb[i] * amount + dst[i] as f64 * keep) / alpha).round() as u16;
            }
        }
        out
    }
}

/// Two fetched rows and one result row, independent of the canvas area.
#[derive(Default)]
struct DragRows {
    top: Vec<Color>,
    bottom: Vec<Color>,
    samples: Vec<Pick>,
}

impl DragRows {
    fn read(&mut self, surface: &impl Surface, left: u32, right: u32, y: u32, delta: [f32; 2]) {
        let [w, h] = surface.size();
        let sx = delta[0].clamp(-(w as f32), w as f32);
        let sy = delta[1].clamp(-(h as f32), h as f32);
        let tx = (sx - sx.floor()) as f64;
        let ty = (sy - sy.floor()) as f64;
        let x0 = left as i64 + sx.floor() as i64;
        let y0 = y as i64 + sy.floor() as i64;
        let len = (right - left) as usize;
        read_span(surface, x0, y0, len + 1, &mut self.top);
        if ty != 0.0 {
            read_span(surface, x0, y0 + 1, len + 1, &mut self.bottom);
        }
        self.samples.clear();
        for k in 0..len {
            let (a, b) = (self.top[k], self.top[k + 1]);
            let (c, d) = if ty != 0.0 { (self.bottom[k], self.bottom[k + 1]) } else { (a, b) };
            let wa = (1.0 - tx) * (1.0 - ty) * a[3] as f64;
            let wb = tx * (1.0 - ty) * b[3] as f64;
            let wc = (1.0 - tx) * ty * c[3] as f64;
            let wd = tx * ty * d[3] as f64;
            self.samples.push(Pick {
                rgb: std::array::from_fn(|i| wa*a[i] as f64 + wb*b[i] as f64 + wc*c[i] as f64 + wd*d[i] as f64),
                alpha: wa + wb + wc + wd,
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
