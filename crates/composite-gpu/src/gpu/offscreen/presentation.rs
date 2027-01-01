use super::*;

const SIZE: u32 = 4 * EDGE;

// Place the same four quadrants either on a four-page seam or entirely
// inside a single page. Empty quadrants are actual missing pages only in
// the first layout. A camera translation cancels the document offset.
fn quadrants(center: u32, occupied: u32) -> Document {
    let mut doc = Document::new(SIZE, SIZE, Depth::Sixteen).unwrap();
    doc.paper = None;
    let half = EDGE / 2;
    for q in 0..4u32 {
        if occupied & (1 << q) == 0 { continue; }
        let x = center - half + (q % 2) * half;
        let y = center - half + (q / 2) * half;
        let start = (x % EDGE) as usize;
        for j in 0..half {
            let row = doc.active_mut().pixels.row_mut(x / EDGE * EDGE, y + j, SIZE);
            for (i, p) in row[start..start + half as usize].iter_mut().enumerate() {
                let v = (i as u32 * 379 + j * 257 + q * 3007) as u16;
                *p = if occupied == 8 { [65535, 0, 0, 65535] }
                     else { [v, !v, v.rotate_left(9), 973 + v / 2] };
            }
        }
    }
    doc
}

fn view(center: u32, scale: f32, mirror: bool) -> [Pos2; 4] {
    let low = -(center as f32) * scale;
    let high = (SIZE - center) as f32 * scale;
    [[low, low], [high, low], [high, high], [low, high]].map(|[x, y]| {
        if mirror { pos2(128.25 - x, 64.75 + y) } else { pos2(128.5 + x, 64.5 + y) }
    })
}

#[test]
#[ignore = "requires a Vulkan or DX12 adapter"]
fn projection_taps_match_across_missing_pages_and_clamped_edges() {
    let mut gpu = pollster::block_on(Gpu::new());
    let seam = 2 * EDGE;
    let inside = seam + EDGE / 2;
    for occupied in [8, 2, 4, 1, 15] {
        let sparse = quadrants(seam, occupied);
        let compact = quadrants(inside, occupied);
        for (scale, mirror) in [(1., false), (0.5, true), (0.125, false), (1. / 64., false)] {
            let a = gpu.draw(&sparse, view(seam, scale, mirror), Rect::EVERYTHING);
            let b = gpu.draw(&compact, view(inside, scale, mirror), Rect::EVERYTHING);
            assert_eq!(a.stats.visible_tiles, occupied.count_ones());
            assert_eq!(b.stats.visible_tiles, 1);
            assert!(a.screen == b.screen, "quadrants={occupied} scale={scale} mirror={mirror}");
            if occupied == 8 && !mirror {
                // The upper-left grid lookup is empty. Only the diagonal
                // neighbour contributes, at one quarter of its opacity.
                assert_eq!(a.at(128, 64), [64, 0, 0, 64]);
            }
        }
    }

    // At 2x zoom the first and last screen samples straddle document
    // bounds. Clamp both taps independently even within a single tile.
    let mut doc = Document::new(9, 11, Depth::Sixteen).unwrap();
    doc.paper = None;
    let corners: [(u32, u32, [u8; 4]); 4] = [
        (0, 0, [255, 0, 0, 255]), (8, 0, [0, 255, 0, 255]),
        (0, 10, [0, 0, 255, 255]), (8, 10, [255, 255, 255, 255]),
    ];
    for (x, y, c) in corners {
        doc.active_mut().pixels.row_mut(x, y, 9)[0] = c.map(|v| u16::from(v) * 257);
    }
    let quad = [pos2(2., 2.), pos2(20., 2.), pos2(20., 24.), pos2(2., 24.)];
    let frame = gpu.draw(&doc, quad, Rect::EVERYTHING);
    for (x, y, c) in corners {
        let sx = if x == 0 { 2 } else { 19 };
        let sy = if y == 0 { 2 } else { 23 };
        assert_eq!(frame.at(sx, sy), c);
    }
}
