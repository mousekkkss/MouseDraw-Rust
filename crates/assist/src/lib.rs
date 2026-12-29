//! One-shot work on a layer from an already shared document. Produces a
//! separate transparent image. No path, arbitrary shader or callback input.
#![forbid(unsafe_code)]
use mousedraw_canvas::{Color, Depth, Document, EDGE, Tiles, rgba8, rgba16, tiles};
use mousedraw_workset::Context;
use serde::{Deserialize, Serialize};
use std::collections::VecDeque;

#[derive(Clone, Copy, PartialEq, Eq, Debug, Serialize, Deserialize)]
pub enum Task {
    Double,
    Blur,
    Sharpen,
}
type Sample = [f32; 4];
const MAX: f32 = 65535.;
type Result<T> = std::result::Result<T, String>;
const TOO_BIG: &str = "辅助计算超出工作内存预算，请缩小图层或调整内存上限";
const BAD: &str = "请选择存在且非空的像素图层";

impl Task {
    pub const ALL: [Self; 3] = [Self::Double, Self::Blur, Self::Sharpen];
    pub fn name(self) -> &'static str {
        match self {
            Self::Double => "高清放大 2×",
            Self::Blur => "高斯模糊 6 px",
            Self::Sharpen => "反差保留锐化",
        }
    }
    fn scale(self) -> u32 {
        if self == Self::Double { 2 } else { 1 }
    }
    fn radius(self) -> usize {
        match self {
            Self::Double => 3,
            Self::Blur => 18,
            Self::Sharpen => 5,
        }
    }
    /// Dense output, working scanlines and per-row scratch. Input is shared.
    pub fn working_bytes(self, size: [u32; 2]) -> Result<usize> {
        let [w, h] = size.map(|v| v.saturating_mul(self.scale()));
        if w == 0 || h == 0 || w.max(h) > mousedraw_canvas::MAX_SIDE {
            return Err(TOO_BIG.into());
        }
        let bytes = u64::from(w.div_ceil(EDGE)) * u64::from(h.div_ceil(EDGE)) * tiles::BYTES as u64;
        let scratch = w as u64 * ((self.radius() * 2 + 7) * size_of::<Sample>()) as u64;
        usize::try_from(bytes + scratch + (1 << 20)).map_err(|_| TOO_BIG.into())
    }
}
fn assoc(c: Color) -> Sample {
    let a = c[3] as f32 / MAX;
    [
        c[0] as f32 * a,
        c[1] as f32 * a,
        c[2] as f32 * a,
        c[3] as f32,
    ]
}
fn straight(p: Sample, depth: Depth) -> Color {
    let alpha = p[3].clamp(0., MAX);
    if alpha < 0.5 {
        return [0; 4];
    }
    let channel = |v: f32| (v * MAX / alpha).clamp(0., MAX).round() as u16;
    let c = [
        channel(p[0]),
        channel(p[1]),
        channel(p[2]),
        alpha.round() as u16,
    ];
    if depth == Depth::Eight {
        let c = rgba16(rgba8(c));
        if c[3] == 0 {
            return [0; 4];
        }
        return c;
    }
    c
}
fn source_row(src: &Tiles, y: u32, width: u32, out: &mut [Sample]) {
    let mut x = 0;
    while x < width {
        let row = src.row(x, y, width);
        for (s, &c) in out[x as usize..].iter_mut().zip(row) {
            *s = assoc(c);
        }
        x += row.len() as u32;
    }
}
fn sinc(t: f32) -> f32 {
    let x = t * std::f32::consts::PI;
    if x.abs() < 1e-7 { 1. } else { x.sin() / x }
}
struct Kernels {
    phase: [Vec<f32>; 2],
    scale: isize,
    radius: isize,
}
impl Kernels {
    fn new(task: Task) -> Self {
        let radius = task.radius() as isize;
        let phase = std::array::from_fn(|i| {
            let mut k = Vec::new();
            for d in -radius..=radius {
                let f = d as f32;
                k.push(match task {
                    Task::Double => {
                        // Pixel centres are at -1/4 and +1/4 relative to the
                        // nearest input centre on even and odd output pixels.
                        let x = f + if i == 0 { 0.25 } else { -0.25 };
                        if x.abs() >= 3. {
                            0.
                        } else {
                            sinc(x) * sinc(x / 3.)
                        }
                    }
                    _ => {
                        let sigma = if task == Task::Blur { 6. } else { 1.5 };
                        (-0.5 * f * f / (sigma * sigma)).exp()
                    }
                });
            }
            let sum = k.iter().sum::<f32>();
            k.iter_mut().for_each(|w| *w /= sum);
            k
        });
        Self {
            phase,
            scale: task.scale() as isize,
            radius,
        }
    }
    fn span(&self, v: usize) -> (isize, &[f32]) {
        let i = v as isize;
        (
            i / self.scale - self.radius,
            &self.phase[(i % self.scale) as usize],
        )
    }
    fn horizontal(&self, source: &[Sample], out: &mut [Sample]) {
        let end = source.len() as isize - 1;
        for (x, v) in out.iter_mut().enumerate() {
            let (start, k) = self.span(x);
            let mut c = [0.; 4];
            for (i, &weight) in k.iter().enumerate() {
                let value = source[(start + i as isize).clamp(0, end) as usize];
                for t in 0..4 {
                    c[t] += weight * value[t];
                }
            }
            *v = c;
        }
    }
}
fn write_row(out: &mut Document, y: u32, values: &[Sample]) {
    let width = out.width;
    let depth = out.depth;
    let dst = &mut out.active_mut().pixels;
    for (chunk, row) in values.chunks(tiles::SIDE).enumerate() {
        if row.iter().all(|p| p[3] < 0.5) {
            continue;
        }
        let mut result = [[0; 4]; tiles::SIDE];
        for (o, &p) in result.iter_mut().zip(row) {
            *o = straight(p, depth);
        }
        if result[..row.len()].iter().any(|p| p[3] > 0) {
            dst.row_mut(chunk as u32 * EDGE, y, width)
                .copy_from_slice(&result[..row.len()]);
        }
    }
}
/// A rolling strip bounds the intermediate memory independently of height.
pub fn compute(
    doc: &Document,
    layer: u64,
    task: Task,
    budget: usize,
    ctx: &Context,
) -> Result<Document> {
    ctx.checkpoint()?;
    if task.working_bytes(doc.dimensions())? > budget {
        return Err(TOO_BIG.into());
    }
    let l = doc
        .layer(layer)
        .filter(|l| !l.group && !l.pixels.is_empty())
        .ok_or(BAD)?;
    let k = Kernels::new(task);
    let mut out = Document::new(
        doc.width * task.scale(),
        doc.height * task.scale(),
        doc.depth,
    )?;
    out.paper = None;
    out.dpi = doc.dpi;
    out.active_mut().name = task.name().into();
    let w = out.width as usize;
    let mut result = vec![[0.; 4]; w];
    let mut source = vec![[0.; 4]; doc.width as usize];
    let mut rows = VecDeque::<(isize, Vec<Sample>)>::new();
    let mut free = Vec::new();
    for y in 0..out.height {
        ctx.checkpoint()?;
        let (start, weights) = k.span(y as usize);
        let first = start.max(0);
        let last = (start + weights.len() as isize - 1).min(doc.height as isize - 1);
        while rows.front().is_some_and(|(v, _)| *v < first) {
            free.push(rows.pop_front().unwrap().1);
        }
        let next = rows.back().map_or(first, |(v, _)| v + 1);
        for iy in next..=last {
            ctx.checkpoint()?;
            let mut row = free.pop().unwrap_or_else(|| vec![[0.; 4]; w]);
            source_row(&l.pixels, iy as u32, doc.width, &mut source);
            k.horizontal(&source, &mut row);
            rows.push_back((iy, row));
        }
        result.fill([0.; 4]);
        for (i, &weight) in weights.iter().enumerate() {
            let iy = (start + i as isize).clamp(first, last);
            let row = &rows[(iy - first) as usize].1;
            for (o, s) in result.iter_mut().zip(row) {
                for c in 0..4 {
                    o[c] += s[c] * weight;
                }
            }
        }
        if task == Task::Sharpen {
            source_row(&l.pixels, y, doc.width, &mut source);
            for (o, s) in result.iter_mut().zip(&source) {
                let ratio = if o[3] >= 0.5 { s[3] / o[3] } else { 0. };
                for c in 0..3 {
                    o[c] = s[c] + (s[c] - o[c] * ratio) * 0.85;
                }
                o[3] = s[3];
            }
        }
        write_row(&mut out, y, &result);
    }
    ctx.checkpoint()?;
    out.validate()?;
    Ok(out)
}
#[cfg(test)]
mod tests;
