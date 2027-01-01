//! CPU-side viewport planning and cache updates. No GPU device or readback.
use super::*;
use crate::cache::OutputCache;
use mousedraw_canvas::{Depth, Tiles};
use std::{hash::{DefaultHasher, Hash, Hasher}, time::Instant};

fn full(v: [u16; 4]) -> Arc<Tile> {
    let t = Tile::from_pixels(vec![v; (EDGE * EDGE) as usize]).unwrap();
    Arc::new(t.compact_rows().unwrap())
}

fn artwork(edge: u32, layers: usize, filled: usize, cover: bool) -> Document {
    let mut doc = Document::new(edge, edge, Depth::Sixteen).unwrap();
    let grid = edge / EDGE;
    for i in 0..layers {
        if i > 0 { doc.layers.push(Layer::empty(i as u64 + 1, "Pattern")); }
        let l = &mut doc.layers[i];
        let j = i as u16;
        let top = cover && i == filled - 1;
        let solid = full([!j, j * 227, j.rotate_left(8), if top { 65535 } else { 49151 - j }]);
        let mask = full([0, 0, 0, 32144 + j]);
        if !top && i % 7 == 1 {
            l.mask = Some(Tiles::default());
            l.mask_enabled = true;
            l.mask_density = 50001;
        }
        if !top && i % 5 == 4 { l.blend = Blend::Multiply; }
        l.clip = !top && i % 9 == 3;
        l.opacity = if top { 65535 } else { 41341 + j };
        let count = if i < filled { grid * grid } else { 19 };
        for k in 0..count {
            let cell = (k * 713 + i as u32 * 983) % (grid * grid);
            let coord = [cell % grid, cell / grid];
            l.pixels.set(coord, Some(solid.clone()));
            if let Some(m) = &mut l.mask { m.set(coord, Some(mask.clone())); }
        }
    }
    doc.active = doc.layers.last().unwrap().id;
    doc
}

fn summarize(scene: &Scene, h: &mut DefaultHasher) -> [usize; 3] {
    let mut count = 0;
    let mut bytes = scene.tiles.capacity() * size_of::<Stack>();
    for stack in &scene.tiles {
        stack.coord.hash(h);
        stack.grouped.hash(h);
        count += stack.leaves.len();
        bytes += stack.leaves.capacity() * size_of::<Leaf>();
        for leaf in &stack.leaves {
            leaf.style.mode.hash(h);
            leaf.style.opacity.hash(h);
            leaf.style.clipped.hash(h);
            leaf.inline.hash(h);
            leaf.color.as_ref().map(|t| t.pixel(0)).hash(h);
            leaf.mask.as_ref().map(|t| t.pixel(0)).hash(h);
        }
    }
    [scene.tiles.len(), count, bytes]
}

#[test]
#[ignore = "manual viewport CPU measurements only"]
fn projection_budget() {
    let Ok(input) = std::env::var("MD_SCENE_CASE") else { return; };
    let args: Vec<usize> = input.split_whitespace().map(|v| v.parse().unwrap()).collect();
    let [edge, layers, filled, cover] = args[..] else { panic!() };
    let mut doc = artwork(edge as u32, layers, filled, cover != 0);
    let mut output = OutputCache::default();
    let mut samples = Vec::new();
    let mut digest = DefaultHasher::new();
    let mut summary = [0; 3];
    let mut dirty = 0;
    for i in 0..21usize {
        if i % 7 == 0 {
            let count = doc.layers.len();
            doc.active = doc.layers[count - 1 - (i / 7 % 3)].id;
        }
        let held = if i % 5 == 1 {
            let width = doc.width;
            let old = doc.active_layer().pixels.clone();
            doc.active_mut().pixels.row_mut(width/2 + i as u32, width/2, width)[0] = [777; 4];
            Some(old)
        } else { None };
        let theta = match i % 7 { 0..=2 => 0., _ => (i as f32 - 5.) * 0.03 };
        let side = if i % 7 == 6 { 1517. } else { 968. };
        let dx = vec2(theta.cos(), theta.sin()) * side;
        let dy = vec2(-dx.y, dx.x);
        let center = pos2(520. + 3. * i as f32, 512.);
        let o = center - (dx + dy) * 0.5;
        let clip = Rect::from_min_max(Pos2::ZERO, pos2(1280., 1024.));
        let start = Instant::now();
        let scene = Scene::plan(&doc, [o, o+dx, o+dx+dy, o+dy], clip, 1., false)
            .expect("supported projection").unwrap();
        assert!(crate::gpu::pages(&scene).is_some());
        let prepared = start.elapsed().as_micros();
        let t = Instant::now();
        let update = output.update(&scene, 1 << 20);
        dirty += update.dirty.len();
        let cache = t.elapsed().as_micros();
        if i == 0 || i % 7 == 6 || i == 20 {
            let info = summarize(&scene, &mut digest);
            if i == 0 { summary = info; }
        }
        update.dirty.len().hash(&mut digest);
        let end = Instant::now();
        drop(update);
        drop(scene);
        let release = end.elapsed().as_micros();
        drop(held);
        samples.push((prepared, cache, release));
    }
    let [tiles, leaves, bytes] = summary;
    println!("scene_pressure {} {tiles} {leaves} {bytes} {dirty} {samples:?}", digest.finish());
}
