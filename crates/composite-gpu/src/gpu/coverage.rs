//! Limit presentation to a conservative union of projected nonempty pages.
//! Instance zero always draws the full callback. Sparse runs occupy the
//! otherwise unused tail of the existing dirty-quad buffer, in one draw.
use super::*;
use std::ops::Range;

const CELLS: usize = 32;
const RUNS: usize = 128;
const WORDS: u32 = RAW_CAPACITY * size_of::<Quad>() as u32 / 4;
const MAX_TILES: usize = 512;
const _: () = assert!(MAX_TILES * size_of::<Quad>() + RUNS * 4 <= WORDS as usize * 4);

#[cfg(test)]
thread_local! {
    pub(super) static FULL: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    pub(super) static DRAWN: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

pub(super) struct Coverage {
    viewport: [f32; 4],
    start: u32,
}

fn viewport(info: PaintCallbackInfo) -> [f32; 4] {
    let v = info.viewport_in_pixels();
    [v.left_px as f32, v.top_px as f32, v.width_px as f32, v.height_px as f32]
}

pub(super) fn range(coverage: Option<&Coverage>, info: PaintCallbackInfo) -> Range<u32> {
    let draw = if let Some(c) = coverage && c.viewport == viewport(info) { c.start..WORDS } else { 0..1 };
    #[cfg(test)]
    DRAWN.set(draw.start != 0);
    draw
}

pub(super) fn prepare(
    scene: &Scene, screen: &ScreenDescriptor, projection: &Projection,
    queue: &Queue, instances: &Buffer,
) -> Option<Coverage> {
    #[cfg(test)]
    if FULL.get() { return None; }
    // The matte changes even empty pixels. Every batch writes at most
    // one Quad per visible tile, so the tail cannot overlap a queued draw.
    if scene.matte.is_some() || scene.tiles.len() > MAX_TILES { return None; }
    let viewport = viewport(PaintCallbackInfo {
        viewport: scene.area, clip_rect: scene.area,
        pixels_per_point: screen.pixels_per_point, screen_size_px: screen.size_in_pixels,
    });
    let mut packed = [0; RUNS];
    let count = spans(scene, projection, viewport, &mut packed)?;
    let start = WORDS - count as u32;
    queue.write_buffer(instances, u64::from(start) * 4, bytemuck::cast_slice(&packed[..count]));
    Some(Coverage { viewport, start })
}

fn spans(scene: &Scene, p: &Projection, viewport: [f32; 4], out: &mut [u32; RUNS]) -> Option<usize> {
    let [left, top, w, h] = viewport;
    if w < 64. || h < 64. || w * h < 16384. { return None; }
    let [ox, oy, a, b] = p.origin_x;
    let [c, d, scale, _] = p.y_scale;
    // Bound cancellation and inversion error. Use the full callback for
    // extreme zoom, strong shear, large offsets or degenerate transforms.
    let norm2 = (a * a + b * b).max(c * c + d * d);
    let extent = ox.abs().max(oy.abs()) + norm2.sqrt() * (p.shape[0] + p.shape[1]) as f32;
    if !extent.is_finite() || extent > 131072. || scale <= 0.
        || (a * d - b * c).abs() < 0.5 * norm2
    {
        return None;
    }
    // A lookup reaches half a reduced texel across each tile boundary.
    // At the page edge taps clamp, and the clip fades over a screen pixel.
    // Keep an additional two physical pixels for projection and rounding.
    let radius = (EDGE as f32 + p.shape[3] as f32 + scale.recip()) * 0.5;
    let rx = (a.abs() + c.abs()) * radius + 2.;
    let ry = (b.abs() + d.abs()) * radius + 2.;
    let bins = |center: f32, r: f32, length: f32| {
        let factor = CELLS as f32 / length;
        let first = ((center - r) * factor).floor().clamp(0., CELLS as f32);
        let end = ((center + r) * factor).ceil().clamp(0., CELLS as f32);
        first as usize..end as usize
    };
    let mut rows = [0u32; CELLS];
    for stack in &scene.tiles {
        let [x, y] = stack.coord.map(|n| (n * EDGE + EDGE / 2) as f32);
        let cols = bins(ox - left + a * x + c * y, rx, w);
        if cols.is_empty() { continue; }
        let mask = (u32::MAX << cols.start) & (u32::MAX >> (CELLS - cols.end));
        let lines = bins(oy - top + b * x + d * y, ry, h);
        for row in &mut rows[lines] { *row |= mask; }
    }
    if rows.iter().map(|v| v.count_ones()).sum::<u32>() > 512 { return None; }
    let mut n = 0;
    for (y, mut bits) in rows.into_iter().enumerate() {
        while bits != 0 {
            let x = bits.trailing_zeros();
            let right = x + (bits >> x).trailing_ones();
            *out.get_mut(n)? = x | (right << 8) | ((y as u32) << 16);
            n += 1;
            if right == 32 { break; }
            bits &= u32::MAX << right;
        }
    }
    (n != 0).then_some(n)
}

#[cfg(test)]
mod tests {
    use super::*;
    use egui::{Pos2, Rect, pos2};
    use mousedraw_canvas::{Depth, Document};

    #[test]
    fn sparse_spans_cover_every_possible_filtered_tap_at_all_levels() {
        let mut doc = Document::new(8191, 8191, Depth::Sixteen).unwrap();
        let mut occupied = [[false; 64]; 64];
        for [x, y] in [[0, 0], [0, 63], [63, 0], [63, 63], [32, 32], [17, 53]] {
            doc.active_mut().pixels.row_mut(x * EDGE, y * EDGE, 8191)[0] = [65535; 4];
            occupied[y as usize][x as usize] = true;
        }
        let corners = [Pos2::ZERO, pos2(8191., 0.), pos2(8191., 8191.), pos2(0., 8191.)];
        let scene = Scene::plan(&doc, corners, Rect::EVERYTHING, 1., false).unwrap().unwrap();
        let mut out = [0; RUNS];
        let vp = [11., 19., 293., 215.];
        for level in 0..=7 {
            let block = 1u32 << level;
            let scale = 0.83 / block as f32;
            let (sin, cos) = (level as f32 * 0.41 - 0.19).sin_cos();
            let mirror = if level % 2 == 0 { -1. } else { 1. };
            let (a, b, c, d) = (cos * scale * mirror, sin * scale * mirror, -sin * scale, cos * scale);
            let ox = 157.17 - 4095.5 * (a + c);
            let oy = 126.81 - 4095.5 * (b + d);
            let mut p = Projection {
                origin_x: [ox, oy, a, b], y_scale: [c, d, scale, 0.],
                shape: [8191, 8191, EDGE >> level, block], paper: [0.; 4],
            };
            let n = spans(&scene, &p, vp, &mut out).expect("sparse scene");
            let mut cells = [[false; CELLS]; CELLS];
            for &r in &out[..n] {
                let y = (r >> 16) as usize;
                for x in (r & 255)..((r >> 8) & 255) {
                    assert!(!std::mem::replace(&mut cells[y][x as usize], true), "overlap");
                }
            }
            for j in 0..215 {
                for i in 0..293 {
                    let u = i as f32 + 0.5;
                    let v = j as f32 + 0.5;
                    if cells[(v * 32. / vp[3]) as usize][(u * 32. / vp[2]) as usize] { continue; }
                    // Invert as in show_fragment and inspect all four
                    // independently clamped neighbours of a skipped pixel.
                    let (dx, dy) = (vp[0] + u - ox, vp[1] + v - oy);
                    let x = (dx * d - dy * c) / (a * d - c * b);
                    let y = (dy * a - dx * b) / (a * d - c * b);
                    if x.min(y).min(8191. - x.max(y)) * scale + 0.5 <= 0. { continue; }
                    let taps = |value: f32| {
                        let low = (value / block as f32 - 0.5).floor() as i32;
                        [low, low + 1].map(|n| {
                            (n.clamp(0, 8190 / block as i32) as u32 / (EDGE >> level)) as usize
                        })
                    };
                    for tx in taps(x) {
                        for ty in taps(y) {
                            assert!(!occupied[ty][tx], "missing tap at {level} {i} {j}");
                        }
                    }
                }
            }
            p.y_scale = [a, b, scale, 0.];
            assert!(spans(&scene, &p, vp, &mut out).is_none());
        }
    }
}
