//! Hold the layer data fixed. Only the proof for masked occlusion differs
//! between the two runs. Cloned sparse roots keep the source fixture small.
use super::*;
use mousedraw_canvas::{Depth, PIXELS, Selection, flatten_tile, vector_mask};

fn page(alpha: u16) -> Arc<Tile> {
    Arc::new(Tile::from_pixels(vec![[471, 18293, 51307, alpha]; PIXELS]).unwrap())
}

fn sheets(count: usize, side: u32) -> Document {
    let mut doc = Document::new(side * EDGE, side * EDGE, Depth::Sixteen).unwrap();
    let full = |p: Arc<Tile>| {
        let mut tiles = Tiles::default();
        for y in 0..side {
            for x in 0..side { tiles.set([x, y], Some(p.clone())); }
        }
        tiles
    };
    let below = full(page(30415));
    doc.active_mut().pixels = below.clone();
    for id in 2..count {
        let mut layer = Layer::empty(id as u64, "paint");
        layer.clip = id % 5 == 0;
        layer.pixels = below.clone();
        doc.layers.push(layer);
    }
    let mut top = Layer::empty(count as u64, "masked cover");
    top.pixels = full(page(65535));
    top.mask = Some(Tiles::default());
    top.mask_enabled = true;
    top.mask_default = 65535;
    top.mask_density = 65535;
    doc.active = top.id;
    doc.layers.push(top);
    doc
}

fn overview(doc: &Document) -> Result<Scene, ()> {
    let corners = [Pos2::ZERO, pos2(1024., 0.), pos2(1024., 1024.), pos2(0., 1024.)];
    Scene::plan(doc, corners, Rect::EVERYTHING, 1., false)?.ok_or(())
}

#[test]
fn one_word_holes_in_either_mask_keep_the_clipping_chain_and_adjustment() {
    let mut doc = sheets(6, 8);
    let mut adjust = Layer::empty(7, "invert");
    adjust.metadata.insert(mousedraw_canvas::effect::OLD_ROW.into(),
        r#"{"adjustment":{"id":"invert","values":[]}}"#.into());
    doc.layers.insert(5, adjust);
    let complete = overview(&doc).unwrap();
    assert!(complete.tiles.iter().all(|s| s.leaves.len() == 1));
    let width = doc.width;
    let mask = doc.active_mut().mask.as_mut().unwrap();
    mask.set([2, 2], Some(page(65535)));
    mask.row_mut(3 * EDGE - 1, 3 * EDGE - 1, width)[0][3] -= 1;
    let mut coverage = Selection::new(doc.dimensions(), 65535);
    coverage.row_mut(5 * EDGE, EDGE)[0] = 65534;
    vector_mask::set(&mut doc, 6, Some(&coverage)).unwrap();
    let scene = overview(&doc).unwrap();
    let baseline = keep_masked_backdrop(|| overview(&doc)).unwrap();
    assert_eq!(scene.tiles.len(), 64);
    assert_eq!(baseline.tiles.len(), scene.tiles.len());
    for (stack, old) in scene.tiles.iter().zip(&baseline.tiles) {
        assert_eq!(stack.coord, old.coord);
        assert_eq!(old.leaves.len(), 7);
        if [[2, 2], [5, 1]].contains(&stack.coord) {
            assert_eq!(stack.leaves.len(), 7);
            assert!(stack.leaves[4].style.clipped);
            assert_eq!(stack.leaves[5].style.adjustment, 1);
        } else {
            assert_eq!(stack.leaves.len(), 1);
        }
        for (leaf, previous) in stack.leaves.iter().rev().zip(old.leaves.iter().rev()) {
            assert!(previous.identity(stack.coord).matches(leaf));
        }
        // Every layer in this fixture participates at every coordinate.
        // Independently render the selected suffix against all seven layers.
        if [[0, 0], [2, 2], [5, 1], [7, 7]].contains(&stack.coord) {
            let mut visible = doc.clone();
            for l in &mut visible.layers[..old.leaves.len() - stack.leaves.len()] { l.visible = false; }
            let expected = flatten_tile(&doc, stack.coord, false);
            let actual = flatten_tile(&visible, stack.coord, false);
            assert!(actual.iter().eq(expected.iter()), "mismatched tile {:?}", stack.coord);
        }
    }
    // Neighbours can affect the coverage even on a wholly white raw page.
    doc.active_mut().set_mask_feather(2.25).unwrap();
    assert!(overview(&doc).unwrap().tiles.iter().all(|s| s.leaves.len() == 7));
}

#[test]
fn an_explicit_white_mask_page_does_not_hide_a_black_default_neighbour() {
    let mut doc = sheets(4, 2);
    let cover = doc.active_mut();
    cover.mask_default = 0;
    cover.mask.as_mut().unwrap().set([1, 0], Some(page(65535)));
    let scene = overview(&doc).unwrap();
    assert_eq!(scene.tiles.len(), 4);
    for stack in scene.tiles {
        assert_eq!(stack.leaves.len(), if stack.coord == [1, 0] { 1 } else { 4 });
    }
}

#[test]
fn masked_overviews_fit_the_existing_scene_and_atlas_limits() {
    for (count, side) in [(128, 64), (256, 128)] {
        let mut doc = sheets(count, side);
        doc.active_mut().mask.as_mut().unwrap().set([0, 0], Some(page(0)));
        let mut scene = overview(&doc).unwrap();
        let cells = (side * side) as usize;
        let leaves: usize = scene.tiles.iter().map(|s| s.leaves.len()).sum();
        assert!(count * cells > MAX_SCENE_ENTRIES);
        assert_eq!(scene.tiles.len(), cells);
        assert_eq!(leaves, cells + count - 1);
        assert_eq!(scene.tiles[0].leaves.len(), count);
        scene.budget = 48 << 20;
        assert!(crate::gpu::pages(&scene).is_some());
    }
}

#[test]
#[ignore = "paired CPU viewport planning, no graphics device required"]
fn masked_overview_cost() {
    for (count, side) in [(48, 64), (12, 128), (128, 64), (256, 128)] {
        let mut doc = sheets(count, side);
        doc.active_mut().mask.as_mut().unwrap().set([0, 0], Some(page(0)));
        for old in [true, false, false, true, true, false] {
            let at = std::time::Instant::now();
            let result = if old { keep_masked_backdrop(|| overview(&doc)) } else { overview(&doc) };
            let micros = at.elapsed().as_micros();
            let cells = (side * side) as usize;
            let expected = if old { count * cells } else { cells + count - 1 };
            assert_eq!(result.is_err(), expected > MAX_SCENE_ENTRIES);
            let bytes = result.ok().map_or(0, |scene| {
                let leaves: usize = scene.tiles.iter().map(|s| s.leaves.len()).sum();
                assert_eq!(leaves, expected);
                scene.tiles.capacity() * size_of::<Stack>() + scene.tiles.iter()
                    .map(|s| s.leaves.capacity() * size_of::<Leaf>()).sum::<usize>()
            });
            eprintln!("masked_projection side={side} layers={count} old={old} needed={expected} retained_bytes={bytes} plan_us={micros}");
        }
    }
}
