//! Compare the old eager input preparation with deferred preparation in
//! the same process. No queue, device, swap chain or GPU time is included.
use super::*;
use egui::{Pos2, Rect, pos2};
use mousedraw_canvas::{Depth, Document, Tiles, feather};
use std::{hint::black_box, time::Instant};

const N: u32 = 15 * 10;

#[test]
#[ignore = "release viewport planning, obscured compositing and packed storage"]
fn synthetic_dense_window() {
    use mousedraw_canvas::{PIXELS, Tile, flatten_tile};
    let mut doc = Document::new(32768, 32768, Depth::Sixteen).unwrap();
    let tile = Arc::new(Tile::from_pixels(vec![[173, 12011, 63017, 18000]; PIXELS]).unwrap());
    // Share an immutable plane to measure directory cost without requiring
    // a workstation with hundreds of GiB of physical pixel storage.
    for y in 0..256 {
        for x in 0..256 {
            doc.active_mut().pixels.set([x,y], Some(tile.clone()));
        }
    }
    for id in 2..=64 {
        let mut layer = doc.active_layer().clone();
        layer.id = id;
        doc.layers.push(layer);
    }
    let bounds = [Pos2::ZERO, pos2(4096.,0.), pos2(4096.,4096.), pos2(0.,4096.)];
    let clip = Rect::from_min_max(pos2(1024.,1024.), pos2(1536.,1536.));
    let mut times = [Vec::new(),Vec::new(),Vec::new()];
    for cycle in 0..23 {
        let now = Instant::now();
        let scene = Scene::plan(black_box(&doc), bounds, clip, 1., false).unwrap().unwrap();
        let plan = now.elapsed().as_nanos();
        assert_eq!(scene.tiles.len(), 34 * 34);
        assert!(scene.tiles.iter().all(|s| s.leaves.len() == 64));
        let now = Instant::now();
        let visible = black_box(&doc).content_in([64,64], [95,95]);
        let window = now.elapsed().as_nanos();
        assert_eq!(visible.len(), 32 * 32);
        if cycle > 1 {
            times[0].push(plan);
            times[1].push(window);
        }
    }
    let cover = [183, 41, 1861, 65535];
    let top = Tile::from_pixels(vec![cover; PIXELS]).unwrap();
    doc.layers.last_mut().unwrap().pixels.set([64,64], Some(Arc::new(top)));
    for cycle in 0..23 {
        let now = Instant::now();
        let result = flatten_tile(black_box(&doc), [64,64], false);
        let elapsed = now.elapsed().as_nanos();
        assert!(result.iter().all(|p| *p == cover));
        if cycle > 1 { times[2].push(elapsed); }
    }
    for (name, mut samples) in ["plan", "window", "covered"].into_iter().zip(times) {
        samples.sort_unstable();
        println!("measurement dense_window case={name} layers=64 p50_ns={} p95_ns={}", samples[10], samples[19]);
    }
    let mut doc = Document::new(128, 128, Depth::Sixteen).unwrap();
    for id in 2..18 {
        let mut l = doc.active_layer().clone();
        l.id = id;
        l.pixels.set([0,0], Some(Arc::new(tile.compact_rows().unwrap())));
        doc.layers.push(l);
    }
    let resident = || doc.layers.iter().skip(1)
        .map(|l| l.pixels.tile([0,0]).unwrap().buffer_bytes()).sum::<usize>();
    let before = resident();
    let output = flatten_tile(&doc,[0,0],false);
    assert_eq!(output[0],mousedraw_canvas::sample(&doc,0,0,false));
    println!("measurement packed_projection layers=16 before_bytes={before} after_bytes={}", resident());
}

#[test]
#[ignore = "release scene planning and address reuse, no GPU or swap chain"]
fn synthetic_large_layer_planning() {
    for (side, layers, wide, high) in [(65536, 1, 2, 2), (8192, 128, 12, 8), (65536, 256, 8, 8)] {
        let mut doc = Document::new(side, side, Depth::Sixteen).unwrap();
        let lo = side / 2;
        let mut plane = Tiles::default();
        plane.row_mut(lo, lo, side)[0] = [5678, 12345, 65432, 32767];
        let tile = plane.tile([lo/EDGE; 2]).unwrap().clone();
        for y in 0..high {
            for x in 0..wide {
                plane.set([lo/EDGE + x, lo/EDGE + y], Some(tile.clone()));
            }
        }
        doc.active_mut().pixels = plane;
        for id in 2..=layers {
            let mut l = doc.active_layer().clone();
            l.id = id;
            l.clip = id % 4 == 0;
            doc.layers.push(l);
        }
        let l = lo as f32;
        let bounds = [pos2(-l,-l), pos2(l,-l), pos2(l,l), pos2(-l,l)];
        let clip = Rect::from_min_max(Pos2::ZERO, pos2((wide*EDGE) as f32, (high*EDGE) as f32));
        let mut cache = OutputCache::default();
        let mut samples = Vec::new();
        for iteration in 0..110 {
            let now = Instant::now();
            let scene = Scene::plan(black_box(&doc), bounds, clip, 1., false).unwrap().unwrap();
            let update = black_box(cache.update(&scene, wide * high));
            let elapsed = now.elapsed().as_nanos();
            assert_eq!(scene.tiles.len(), (wide*high) as usize);
            assert!(scene.tiles.iter().all(|s| s.leaves.len() == layers as usize));
            assert_eq!(update.dirty.is_empty(), iteration > 0);
            if iteration >= 10 { samples.push(elapsed); }
        }
        samples.sort_unstable();
        println!("measurement large_layer_planning side={side} layers={layers} tiles={} p50_ns={} p95_ns={}",
            wide*high, samples[49], samples[94]);
    }
}

fn sheet(radius: f64) -> Document {
    let mut d = Document::new(15 * EDGE, 10 * EDGE, Depth::Sixteen).unwrap();
    let mut color = Tiles::default();
    color.row_mut(0, 0, d.width)[0] = [141, 36183, 25187, 63575];
    let tile = color.tile([0, 0]).unwrap().clone();
    let mut mask = Tiles::default();
    for y in 0..d.height {
        for cx in 0..15 {
            let x = cx * EDGE;
            if y % EDGE == 0 {
                color.set([cx, y / EDGE], Some(tile.clone()));
            }
            for (i, v) in mask.row_mut(x, y, d.width).iter_mut().enumerate() {
                v[3] = ((x + i as u32) * 319 + y * 71) as u16;
            }
        }
    }
    d.active_mut().pixels = color;
    d.active_mut().mask = Some(mask);
    d.active_mut().set_mask_feather(radius).unwrap();
    d
}

fn frame(d: &Document, eager: bool, cache: &mut OutputCache) -> (u128, usize) {
    let clock = Instant::now();
    let bounds = [Pos2::ZERO, pos2(960., 0.), pos2(960., 640.), pos2(0., 640.)];
    let mut scene = Scene::plan(d, bounds, Rect::EVERYTHING, 1., false)
        .unwrap()
        .unwrap();
    assert_eq!(scene.tiles.len(), N as usize);
    if eager {
        for stack in &mut scene.tiles {
            for entry in &mut stack.leaves {
                if let Some(m) = entry.soft.take() {
                    entry.mask = m.resolve(stack.coord);
                }
            }
        }
    }
    let update = cache.update(&scene, N);
    let mut count = 0;
    for job in &update.dirty {
        for leaf in &job.stack.leaves {
            let mask = if let Some(raw) = &leaf.soft {
                raw.resolve(job.stack.coord)
            } else {
                leaf.mask.clone()
            };
            count += usize::from(black_box(mask).is_some());
        }
    }
    let ns = clock.elapsed().as_nanos();
    assert_eq!(count, update.dirty.len());
    (ns, count)
}

#[test]
#[ignore = "paired resident mask measurements on a release runner"]
fn synthetic_resident_mask_planning() {
    for radius in [2.25, 9.5] {
        let mut d = sheet(radius);
        let mut stats = [[(); 2]; 2].map(|row| row.map(|_| Vec::<u128>::new()));
        let mut counts = [[0usize; 2]; 2];
        for cycle in 0..13 {
            for mode in [cycle % 2, 1 - cycle % 2] {
                feather::trim();
                let mut cache = OutputCache::default();
                let (_, cold) = frame(&d, mode == 0, &mut cache);
                assert_eq!(cold, N as usize);
                let (still, c) = frame(&d, mode == 0, &mut cache);
                let mut edit = d.clone();
                edit.active_mut()
                    .mask
                    .as_mut()
                    .unwrap()
                    .row_mut(7 * EDGE, 5 * EDGE, 15 * EDGE)[0][3] ^= 65535;
                let (moved, n) = frame(&edit, mode == 0, &mut cache);
                if mode == 1 {
                    assert_eq!(c, 0);
                    assert_eq!(n, 9);
                }
                counts[mode] = [c, n];
                if cycle >= 2 {
                    stats[mode][0].push(still);
                    stats[mode][1].push(moved);
                }
            }
            let page =
                d.active_mut()
                    .mask
                    .as_mut()
                    .unwrap()
                    .row_mut(7 * EDGE + 10, 5 * EDGE, 15 * EDGE);
            page[0][3] = page[0][3].wrapping_add(317);
        }
        for (mode, row) in stats.iter_mut().enumerate() {
            for (scene, seq) in row.iter_mut().enumerate() {
                seq.sort_unstable();
                println!(
                    "measurement mask_plan radius={radius} pages={N} repetitions={} path={} input={} projected_pages={} p50_ns={} p95_ns={}",
                    seq.len(),
                    ["eager", "deferred"][mode],
                    ["still", "local_edit"][scene],
                    counts[mode][scene],
                    seq[5],
                    seq[10]
                );
            }
        }
    }
}
