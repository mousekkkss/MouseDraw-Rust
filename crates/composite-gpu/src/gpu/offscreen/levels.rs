use super::*;

const SIZE: u32 = 4 * EDGE;

fn layers() -> Document {
    let mut doc = Document::new(SIZE, SIZE, Depth::Sixteen).unwrap();
    doc.paper = None;
    let mut tint = Layer::empty(2, "Tint");
    tint.opacity = 49071;
    tint.blend = Blend::Multiply;
    tint.mask_default = 65535;
    tint.mask_enabled = true;
    let mut mask = Tiles::default();
    for y in 0..SIZE {
        for x in (0..SIZE).step_by(EDGE as usize) {
            let base = doc.active_mut().pixels.row_mut(x, y, SIZE);
            let top = tint.pixels.row_mut(x, y, SIZE);
            for (i, (a, b)) in base.iter_mut().zip(top.iter_mut()).enumerate() {
                let v = ((x + i as u32) * 97 + y * 317) as u16;
                *a = [v, !v, 3799, 53771];
                *b = [1793, v, v.rotate_left(5), 51031];
            }
        }
        if (EDGE..2 * EDGE).contains(&y) {
            mask.row_mut(EDGE, y, SIZE).fill([0, 0, 0, 47711]);
        }
    }
    tint.mask = Some(mask);
    doc.layers.push(tint);
    doc
}

struct Snapshot {
    doc: Document,
    corners: [Pos2; 4],
    clip: Rect,
    screen: Vec<[u8; 4]>,
}

#[test]
#[ignore = "requires a Vulkan or DX12 adapter"]
fn paired_levels_match_cold_views_after_masks_reorder_and_undo() {
    let mut gpu = pollster::block_on(Gpu::new());
    let mut doc = layers();
    let original = doc.clone();
    let near = [pos2(192., 0.), pos2(192., 128.), pos2(64., 128.), pos2(64., 0.)];
    let far = [pos2(96., 32.), pos2(160., 32.), pos2(160., 96.), pos2(96., 96.)];
    let part = Rect::from_min_max(pos2(84., 11.), pos2(121., 67.));
    let full = Rect::EVERYTHING;
    let mut frames = Vec::new();
    let mut draw = |doc: &Document, corners, clip| {
        let shot = gpu.draw(doc, corners, clip);
        frames.push(Snapshot { doc: doc.clone(), corners, clip, screen: shot.screen });
        shot.stats
    };
    let first = draw(&doc, far, full);
    assert_eq!((first.level, first.composited_tiles), (3, 16));
    let clipped = draw(&doc, near, part);
    assert_eq!(clipped.level, 2);
    assert!((1..16).contains(&clipped.composited_tiles));
    let restored = draw(&doc, far, full);
    assert_eq!(restored.composited_tiles, 0);
    assert_eq!(restored.atlas_bytes, clipped.atlas_bytes);
    assert_eq!(restored.atlas_bytes + PAGE_BYTES, first.atlas_bytes);
    assert_eq!(draw(&doc, near, full).composited_tiles, 16 - clipped.composited_tiles);
    for view in [far, near, far, near] {
        let warm = draw(&doc, view, full);
        assert_eq!((warm.composited_tiles, warm.upload_bytes), (0, 0));
    }
    // A colour edit lands only at level 2. Before visiting level 3
    // again, edit a mask far from it in the same tile. Neither level
    // may apply just the most recent rectangle to stale atlas pixels.
    for y in 144..151 {
        doc.active_mut().pixels.row_mut(EDGE, y, SIZE)[12..22].fill([65001, 33, 75, 65535]);
    }
    assert_eq!(draw(&doc, near, full).composited_tiles, 1);
    let mask = doc.layers[1].mask.as_mut().unwrap();
    for y in 214..230 {
        mask.row_mut(EDGE, y, SIZE)[90..112].fill([0; 4]);
    }
    for view in [far, near] {
        let rebuilt = draw(&doc, view, full);
        assert_eq!(rebuilt.composited_tiles, 1);
        if rebuilt.level == 3 { assert_eq!(rebuilt.atlas_bytes, first.atlas_bytes); }
        assert_eq!(rebuilt.composited_pixels, u64::from(EDGE * EDGE));
    }
    doc.layers.swap(0, 1);
    for view in [near, far] {
        assert_eq!(draw(&doc, view, full).composited_tiles, 16);
    }
    doc.layers[0].visible = false;
    doc.active_mut().pixels.set([1, 1], None);
    for view in [far, near] {
        assert_eq!(draw(&doc, view, full).visible_tiles, 15);
    }
    for view in [near, far] {
        draw(&original, view, full);
    }
    assert!(frames.first().unwrap().screen == frames.last().unwrap().screen);
    // A rejected frame must leave the two last successful projections valid.
    let raw = egui::RawInput {
        screen_rect: Some(Rect::from_min_max(VIEW[0], VIEW[2])),
        ..Default::default()
    };
    let _ = gpu.ctx.run(raw, |ctx| {
        let painter = ctx.layer_painter(egui::LayerId::background());
        assert!(!crate::paint_budgeted(&painter, &doc, near, 0, None));
    });
    for view in [near, far] {
        assert_eq!(gpu.draw(&original, view, full).stats.composited_tiles, 0);
    }
    for (i, frame) in frames.into_iter().enumerate() {
        trim(&mut gpu.renderer);
        let cold = gpu.draw(&frame.doc, frame.corners, frame.clip);
        assert!(frame.screen == cold.screen, "stale projection at frame {i}");
    }
}
