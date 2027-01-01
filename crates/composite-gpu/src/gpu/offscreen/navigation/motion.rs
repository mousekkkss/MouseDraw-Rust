//! Synthetic pen packets through the real editor, sparse cache, atlas and
//! presentation shaders. Timings exclude both input processing and readback.
//! The queue is drained per sample, so this does not measure surface acquire.
use super::*;
use mousedraw_canvas::{Brush, Editor, InkPoint, StrokeSpec, Tool};
use std::collections::BTreeMap;
use std::hash::{DefaultHasher, Hasher};

mod pressure;

fn specimen() -> StrokeSpec {
    let alpha = |seed: u32| {
        mousedraw_ink::Texture::new(37, 41, (0..37 * 41u32).map(|i| {
            ((i % 37 * 1349 + i / 37 * 4237 + seed * 1379) % 54000 + 1024) as u16
        }).collect())
    };
    let brush = Brush {
        size: 1024., spacing: 0.11, hardness: 0.68, flow: 0.77, stabilization: 0.,
        pressure_size: true, minimum_size: 0.41, tip: alpha(7), texture: alpha(9),
        texture_strength: 0.55, texture_scale: 1.7,
        ..Brush::studio_default(Tool::Brush)
    };
    StrokeSpec { brush, tool: Tool::Brush, color: [4851, 11591, 43121, 65535], seed: 71 }
}

fn points(line: u32) -> [InkPoint; 41] {
    std::array::from_fn(|i| {
        let t = i as f32 / 40.;
        let a = t * std::f32::consts::PI;
        let x = SIZE as f32 * 0.5 + (t - 0.5) * 352.;
        let y = SIZE as f32 * 0.5 + (a * 2.).sin() * 26. + (line as f32 % 7. - 3.) * 10.;
        let pressure = if i == 40 { 0. } else { 0.24 + 0.72 * a.sin() };
        InkPoint {
            tilt_x: 0.32 * a.cos(), tilt_y: -0.28, azimuth: 0.25 + a * 0.5,
            ..InkPoint::new(x, y, pressure, i as u64 * 4167)
        }
    })
}

// Compare logical texels, not physical slot order or uninitialized padding.
// Keeping only the readback bytes avoids prolonging any previous CPU tile.
struct Pixels {
    screen: Vec<u8>,
    atlas: BTreeMap<usize, Vec<u8>>,
}

impl Pixels {
    fn capture(gpu: &Gpu, stats: Stats) -> Self {
        let frame = &gpu.renderer.callback_resources.get::<State>().unwrap().frames[0];
        let data = read_texture(gpu, &frame.merged.data, 8);
        let side = EDGE >> stats.level;
        let mut atlas = BTreeMap::new();
        for (coord, &index) in frame.output_cache.grid.cells.iter().enumerate() {
            if index == 0 { continue; }
            let [x, y, z] = address(index - 1, side);
            let mut tile = Vec::with_capacity((side * side * 8) as usize);
            for row in y..y + side {
                let begin = (((z * PAGE + row) * PAGE + x) * 8) as usize;
                tile.extend_from_slice(&data[begin..begin + (side * 8) as usize]);
            }
            atlas.insert(coord, tile);
        }
        assert_eq!(atlas.len(), stats.visible_tiles as usize);
        Self { screen: read_screen(gpu), atlas }
    }

    fn digest(&self) -> u64 {
        let mut h = DefaultHasher::new();
        h.write(&self.screen);
        for (&coord, tile) in &self.atlas {
            h.write_usize(coord);
            h.write(tile);
        }
        h.finish()
    }

    fn changes(&self, previous: Option<&Self>) -> (usize, usize) {
        let mut tiles = 0;
        let mut texels = 0;
        let removed = previous.into_iter().flat_map(|p| p.atlas.keys())
            .filter(|coord| !self.atlas.contains_key(*coord));
        for coord in self.atlas.keys().chain(removed) {
            let now = self.atlas.get(coord).map_or(&[][..], Vec::as_slice);
            let old = previous.and_then(|p| p.atlas.get(coord)).map_or(&[][..], Vec::as_slice);
            if now == old { continue; }
            let count = (0..now.len().max(old.len())).step_by(8).filter(|&i| {
                now.get(i..i + 8).unwrap_or(&[0; 8]) != old.get(i..i + 8).unwrap_or(&[0; 8])
            }).count();
            tiles += usize::from(count != 0);
            texels += count;
        }
        (tiles, texels)
    }
}

// Untimed source comparison on the reference replay only. Per-page boxes
// and full-width row ranges express the same change in two ways. An empty
// or evicted GPU slot may still require a full upload for correctness.
#[derive(Default)]
struct Damage {
    pixels: usize,
    boxes: usize,
    rows: usize,
}

fn damage(before: &Document, after: &Document) -> Damage {
    let mut result = Damage::default();
    let mut a = vec![[0; 4]; tiles::PIXELS];
    let mut b = a.clone();
    let prior = before.current_plane();
    let next = after.current_plane();
    let removed = prior.iter().filter(|(coord, _)| next.tile(*coord).is_none());
    for (coord, _) in next.iter().chain(removed) {
        if let Some(tile) = prior.tile(coord) { tile.copy_pixels(&mut a); } else { a.fill([0; 4]); }
        if let Some(tile) = next.tile(coord) { tile.copy_pixels(&mut b); } else { b.fill([0; 4]); }
        let (mut left, mut top, mut right, mut bottom) = (tiles::SIDE, tiles::SIDE, 0, 0);
        for (i, (p, q)) in a.iter().zip(&b).enumerate() {
            if p == q { continue; }
            result.pixels += 1;
            let (x, y) = (i % tiles::SIDE, i / tiles::SIDE);
            left = left.min(x);
            top = top.min(y);
            right = right.max(x + 1);
            bottom = bottom.max(y + 1);
        }
        if top < bottom {
            result.boxes += (right - left) * (bottom - top) * 8;
            result.rows += tiles::SIDE * (bottom - top) * 8;
        }
    }
    result
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Mode { Fresh, Held, Released }

fn replay(gpu: &mut Gpu, base: &Document, line: u32, mode: Mode, reference: &mut Vec<(Pixels, Damage)>) {
    let path = points(line);
    let zoom = if line == 15 { 0.10 } else { 0.15 };
    let angle = (line % 5) as f32 * 0.055 - 0.11;
    let name = match mode { Mode::Fresh => "fresh", Mode::Held => "held", Mode::Released => "released" };
    trim(&mut gpu.renderer);
    let mut editor = Editor::new(base.clone());
    let mut sent = 0;
    let mut dabs = Vec::new();
    let mut peak = 0;
    let mut changed_moves = 0;
    // Down, four new samples per display interval, a short packet, then up.
    // The first two frames are a separate cold start and repeated hit.
    let packets = [0usize, 0, 1, 5, 9, 13, 17, 21, 25, 29, 33, 37, 40, 41];
    for (i, through) in packets.into_iter().enumerate() {
        let label = match i {
            0 => "base", 1 => "repeat", 2 => "down", _ if through == 41 => "lift", _ => "move",
        };
        let previous = (mode != Mode::Released).then(|| editor.doc().clone());
        let start = Instant::now();
        dabs.clear();
        if through == 1 {
            // The editor deliberately declines one-point batches on this
            // tip. Match the worker's single-event path for device down.
            assert!(editor.begin(specimen()));
            editor.push_into(path[0], &mut dabs);
        } else if through == 41 {
            assert!(editor.end_at(path[40]));
        } else if through > sent {
            assert!(editor.try_push_batch_into(&path[sent..through], &mut dabs));
        }
        let raster_us = start.elapsed().as_micros();
        assert!(!editor.stroke_refused());
        sent = through;
        if mode == Mode::Fresh { trim(&mut gpu.renderer); }
        let sample = measure(gpu, zoom, angle, |p, corners| {
            let focus = through.checked_sub(1).map(|index| {
                let point = path[index];
                corners[0] + (corners[1] - corners[0]) * (point.x / SIZE as f32)
                    + (corners[3] - corners[0]) * (point.y / SIZE as f32)
            });
            crate::paint_budgeted(p, editor.doc(), corners, 64 << 20, focus)
        });
        let stats = sample.stats;
        assert_eq!(stats.level, if line == 15 { 3 } else { 2 });
        let pixels = Pixels::capture(gpu, stats);
        if mode == Mode::Fresh {
            reference.push((pixels, damage(previous.as_ref().unwrap(), editor.doc())));
            continue;
        }
        drop(previous);
        let (expected, delta) = &reference[i];
        assert!(pixels.atlas == expected.atlas, "RGBA16 mismatch: {line} {name} {i}");
        assert!(pixels.screen == expected.screen, "display mismatch: {line} {name} {i}");
        let (changed, texels) = pixels.changes(i.checked_sub(1).map(|j| &reference[j].0));
        let work = match (changed, stats.composited_tiles) {
            (0, 0) => "hit", (0, _) => "same_pixels", _ if i == 0 => "cold", _ => "changed",
        };
        if label == "repeat" { assert_eq!((changed, stats.composited_tiles, stats.upload_bytes), (0, 0, 0)); }
        if label == "move" && changed != 0 {
            peak = peak.max(changed);
            changed_moves += 1;
        }
        let prefix = format!(
            "gpu_motion mode={name} line={line} sent={sent} work={work} packet_dabs={} \
             source_pixels={} box_bytes={} row_bytes={} \
             changed_tiles={changed} changed_texels={texels} raster_us={raster_us} digest={:016x}",
            dabs.len(), delta.pixels, delta.boxes, delta.rows, pixels.digest(),
        );
        sample.log(&prefix, label);
    }
    if mode != Mode::Fresh {
        assert!(peak >= 16 && changed_moves >= 2, "insufficient moving damage: {peak} {changed_moves}");
    }
}

#[test]
#[ignore = "synchronized 8K layered stroke with Vulkan or DX12 readback"]
fn layered_motion_frames() {
    let mut gpu = pollster::block_on(Gpu::new());
    gpu.output = texture(&gpu.device, "Moving pen", [WIDTH_PX, HEIGHT_PX, 1], FORMAT,
                         TextureUsages::RENDER_ATTACHMENT | TextureUsages::COPY_SRC);
    let mut doc = sparse();
    doc.layers.swap(126, 127);
    doc.active = 2;
    // A partly painted lower track, under the active textured stroke.
    for y in 0..176 {
        let row: Vec<_> = (0..448).map(|x| {
            let v = (x * 3 + y * 2) % 128;
            [124 + v, 232 - v, 78 + v, 255].map(|c| (c * 257) as u16)
        }).collect();
        doc.layers[126].pixels.blit([SIZE / 2 - 224, SIZE / 2 - 88 + y], [448, 1], &row, SIZE);
    }
    // The same large tip revisits two visibility and reduction regimes.
    for line in [15, 23] {
        let mut reference = Vec::new();
        for mode in [Mode::Fresh, Mode::Held, Mode::Released] {
            replay(&mut gpu, &doc, line, mode, &mut reference);
        }
    }
}
