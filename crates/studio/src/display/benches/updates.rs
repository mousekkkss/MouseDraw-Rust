//! Apply actual egui upload rectangles to a shadow texture and compare it
//! to a fresh full border, on both sides of each touched tile boundary.
use super::*;
use egui::{ImageData, TextureId};

#[derive(Default)]
struct Check {
    ctx: Context,
    projection: Projection,
    shadow: HashMap<TextureId, ColorImage>,
    costs: Vec<[u64; 3]>,
}

impl Check {
    fn frame(&mut self, doc: &Document, keys: &[Coord], level: u32, verify: bool) {
        let mut handles = Vec::new();
        let mut elapsed = 0;
        let out = self.ctx.run(Default::default(), |ctx| {
            let now = Instant::now();
            let mut frame = self.projection.prepare_cells(doc, level, keys);
            for &key in keys {
                let id = self.projection.ensure_frame(ctx, &mut frame, key, level).id();
                handles.push((key, id));
            }
            elapsed += now.elapsed().as_micros() as u64;
        });
        let mut cost = [elapsed, 0, 0];
        for (id, patch) in out.textures_delta.set {
            if !handles.iter().any(|v| v.1 == id) { continue; }
            let ImageData::Color(data) = patch.image else { panic!() };
            cost[1] += (data.pixels.len() * 4) as u64;
            cost[2] += 1;
            if let Some([x, y]) = patch.pos {
                let old = self.shadow.get_mut(&id).expect("partial update of resident texture");
                let [w, h] = data.size;
                assert!(x + w <= old.size[0] && y + h <= old.size[1]);
                for j in 0..h {
                    let lo = (j + y) * old.size[0] + x;
                    old.pixels[lo..lo+w].copy_from_slice(&data.pixels[j*w..j*w+w]);
                }
            } else {
                self.shadow.insert(id, (*data).clone());
            }
        }
        if verify {
            for (key, id) in handles {
                let matte = self.projection.board.as_ref().map(|b| b.matte);
                let expected = texture(doc, key, level, self.projection.lut.as_ref(), matte);
                let seen = &self.shadow[&id];
                assert_eq!(seen.size, expected.size);
                if let Some(at) = seen.pixels.iter().zip(&expected.pixels).position(|(p, q)| p != q) {
                    panic!("tile={key:?} level={level} i={at} {:?} != {:?}", seen.pixels[at], expected.pixels[at]);
                }
            }
        }
        self.costs.push(cost);
    }
}

fn alter(doc: &mut Document, check: &mut Check, [x,y]: Coord, i: usize) {
    let w = doc.width;
    let h = doc.height;
    let a = x * EDGE;
    let b = y * EDGE;
    // High-contrast edits reach the seam under minification too.
    for y in b..(b+EDGE).min(h) {
        let row = doc.active_mut().pixels.row_mut(a, y, w);
        let v = ((i * 17777 + y as usize * 2311) % 65533) as u16;
        row.fill([v, !v, v.rotate_right(5), 55555]);
    }
    check.projection.invalidate(Change::Tiles([ [x, y] ].into()));
}

#[test]
fn oblique_border_edits_match_a_cold_view_everywhere() {
    let mut check = Check::default();
    let mut d = Document::new(267, 143, Depth::Sixteen).unwrap();
    d.paper = Some([4331, 22222, 811, 55117]);
    let keys = [[0,0],[1,0],[2,0],[2,1],[1,1],[0,1]];
    for level in 0..=6 {
        check.frame(&d, &keys, level, true);
        for (i, key) in keys.into_iter().enumerate() {
            alter(&mut d, &mut check, key, i + 13 * level as usize);
            if i == 2 { alter(&mut d, &mut check, [0,1], i + 10); }
            check.frame(&d, &keys, level, true);
        }
    }
    for level in 0..=5 { check.frame(&d, &keys, level, true); }
}

#[test]
fn proofed_seams_at_inside_corners_keep_every_lod_and_skip_nonlocal_effects() {
    let mut d = Document::new(3 * EDGE + 15, 3 * EDGE + 41, Depth::Sixteen).unwrap();
    d.paper = None;
    let mut check = Check::default();
    check.projection.lut = Some((0..33 * 33 * 33).map(|v: u32| {
        let slot = |i: u32| ((i * 65535 + 16) / 32) as u16;
        [slot(v / 1089), !slot(v % 33), slot(v / 33 % 33), 65535]
    }).collect::<Vec<_>>().into());
    let keys = [[2,1],[2,2],[1,1],[1,2],[3,2],[3,3],[0,2]];
    for level in 0..=6 {
        check.frame(&d, &keys, level, true);
        alter(&mut d, &mut check, [3, 3], level as usize);
        alter(&mut d, &mut check, [1, 1], 99 + level as usize);
        assert!(check.projection.tiles[&([2,2], level)].parts.count_ones() == 2);
        check.frame(&d, &keys, level, true);
        check.projection.style_padding = 1;
        alter(&mut d, &mut check, [2,2], 42 + level as usize);
        assert!(check.projection.tiles[&([2,2], level)].parts == 0);
        check.frame(&d, &keys, level, true);
        check.projection.style_padding = 0;
    }
}

#[test]
#[ignore = "CPU rendering without a native graphics adapter"]
fn warm_grid() {
    for (size, layers, dense) in [(4096, 48, false), (8192, 128, false),
                                  (4096, 24, true), (8192, 128, true)] {
        let mut doc = scene(size, layers, dense);
        let c = size / (2 * EDGE);
        // Place the active layer above the initial stack.
        let id = layers as u64 + 1;
        doc.layers.push(Layer::empty(id, "Ink"));
        doc.active = id;
        let keys: Vec<_> = (c-1..=c+1).flat_map(|y| (c-1..=c+1).map(move |x| [x, y])).collect();
        for level in [0, 1, 3, 6] {
            let mut check = Check::default();
            check.frame(&doc, &keys, level, false);
            check.costs.clear();
            let mut uncached = Check::default();
            uncached.projection.background.set_limit(0);
            uncached.frame(&doc, &keys, level, false);
            uncached.costs.clear();
            let mut whole = Check::default();
            whole.frame(&doc, &keys, level, false);
            whole.costs.clear();
            for i in 0..7 {
                alter(&mut doc, &mut check, [c, c], i);
                uncached.projection.invalidate(Change::Tiles([[c, c]].into()));
                whole.projection.invalidate(Change::Tiles([[c, c]].into()));
                for tile in whole.projection.tiles.values_mut() { tile.parts = 0; }
                if i % 2 == 0 {
                    check.frame(&doc, &keys, level, i == 0 || i == 6);
                    uncached.frame(&doc, &keys, level, false);
                    whole.frame(&doc, &keys, level, false);
                } else {
                    whole.frame(&doc, &keys, level, false);
                    uncached.frame(&doc, &keys, level, false);
                    check.frame(&doc, &keys, level, false);
                }
                for key in &keys {
                    let old = whole.projection.tiles[&(*key, level)].image.id();
                    let new = check.projection.tiles[&(*key, level)].image.id();
                    let prior = uncached.projection.tiles[&(*key, level)].image.id();
                    assert!(whole.shadow[&old].pixels == check.shadow[&new].pixels);
                    assert!(whole.shadow[&old].pixels == uncached.shadow[&prior].pixels);
                }
                assert!(check.costs.last().unwrap()[1] < whole.costs.last().unwrap()[1]);
            }
            let mut content = std::collections::hash_map::DefaultHasher::new();
            use std::hash::{Hash, Hasher};
            for key in &keys {
                let id = check.projection.tiles[&(*key, level)].image.id();
                check.shadow[&id].pixels.hash(&mut content);
            }
            println!("prefix_view {size} {layers} {dense} {level} {} {:?} {:?}", content.finish(), uncached.costs, check.costs);
            println!("warm_grid {size} {layers} {dense} {level} {} {:?} {:?}", content.finish(), whole.costs, check.costs);
        }
    }
}
