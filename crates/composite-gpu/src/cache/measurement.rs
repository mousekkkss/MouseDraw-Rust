//! Compare the old eager input preparation with deferred preparation in
//! the same process. No queue, device, swap chain or GPU time is included.
use super::*;
use egui::{Pos2, Rect, pos2};
use mousedraw_canvas::{Depth, Document, Tiles, feather};
use std::{hint::black_box, time::Instant};

const N: u32 = 15 * 10;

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
