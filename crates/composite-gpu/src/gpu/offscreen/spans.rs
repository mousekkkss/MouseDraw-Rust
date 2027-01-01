use super::*;
use crate::gpu::coverage;

fn layered() -> Document {
    let mut doc = Document::new(8192, 4096, Depth::Sixteen).unwrap();
    doc.paper = None;
    let mut top = Layer::empty(2, "Clipped tint");
    top.clip = true;
    top.blend = Blend::Multiply;
    top.opacity = 41493;
    let mut mask = Tiles::default();
    // Include four document edges, adjacent pages spanning multiple
    // screen bins and isolated pages surrounded by empty neighbours.
    for [tx, ty] in [
        [0, 0], [63, 31], [0, 15], [63, 16], [31, 0], [32, 31],
        [8, 4], [55, 4], [8, 27], [55, 27], [16, 19], [47, 12],
        [31, 15], [31, 16], [32, 15], [32, 16], [33, 16],
    ] {
        let x = tx * EDGE;
        for y in ty * EDGE..(ty + 1) * EDGE {
            let color = doc.active_mut().pixels.row_mut(x, y, 8192);
            let tint = top.pixels.row_mut(x, y, 8192);
            let alpha = mask.row_mut(x, y, 8192);
            for i in 0..EDGE as usize {
                let v = (x * 191 + y * 771 + i as u32 * 113) as u16;
                let a = if tx == 16 || i % 5 == 0 { 0 } else { 7001 + v / 2 };
                color[i] = [v, !v, 3197, a];
                tint[i] = [6721, v, v.rotate_left(3), 41173];
                alpha[i] = [0, 0, 0, v.rotate_left(7)];
            }
        }
    }
    top.mask = Some(mask);
    top.mask_enabled = true;
    doc.layers.push(top);
    doc
}

fn corners(scale: f32, angle: f32, mirror: bool) -> [Pos2; 4] {
    let (sin, cos) = angle.sin_cos();
    let x = egui::vec2(cos, sin) * (8192. * scale * if mirror { -1. } else { 1. });
    let y = egui::vec2(-sin, cos) * (4096. * scale);
    let p = pos2(128.37, 63.81) - (x + y) * 0.5;
    [p, p + x, p + x + y, p + y]
}

fn sparse(gpu: &Gpu) -> bool {
    let prepared = gpu.renderer.callback_resources.get::<State>().unwrap().frames[0].coverage.is_some();
    assert_eq!(prepared, coverage::DRAWN.get(), "unexpected viewport fallback");
    prepared
}

#[test]
#[ignore = "requires a Vulkan or DX12 adapter"]
fn sparse_spans_match_full_quad_at_edges_holes_and_overlapping_layers() {
    let mut gpu = pollster::block_on(Gpu::new());
    let mut doc = layered();
    let clipped = Rect::from_min_max(pos2(9.65, 3.4), pos2(243.74, 124.3));
    for (scale, angle, mirror, clip) in [
        (1. / 32., 0., false, Rect::EVERYTHING),
        (0.029, 0.13, true, clipped),
        (0.033, -0.28, false, clipped),
        (0.035, 0.17, true, Rect::EVERYTHING),
    ] {
        let view = corners(scale, angle, mirror);
        trim(&mut gpu.renderer);
        coverage::FULL.set(true);
        let baseline = gpu.draw(&doc, view, clip);
        assert!(!sparse(&gpu));
        coverage::FULL.set(false);
        trim(&mut gpu.renderer);
        let tiled = gpu.draw(&doc, view, clip);
        assert!(sparse(&gpu), "missing sparse path at {scale} {angle}");
        assert!(tiled.screen.iter().any(|p| (1..255).contains(&p[3])));
        assert!(tiled.screen.iter().any(|p| *p == [0; 4]));
        assert!(baseline.screen == tiled.screen, "different cold pixels at {scale} {angle}");
        assert_eq!(baseline.stats.resident_bytes, tiled.stats.resident_bytes);

        // Change a previously occupied page, then re-present the exact
        // same atlas with the full quad to isolate display coverage.
        doc.layers[1].mask.as_mut().unwrap().row_mut(4096, 2048, 8192)
            .fill([0, 0, 0, (scale * 1_000_000.) as u16]);
        let edited = gpu.draw(&doc, view, clip);
        assert!(sparse(&gpu));
        assert_eq!(edited.stats.composited_tiles, 1);
        coverage::FULL.set(true);
        let full = gpu.draw(&doc, view, clip);
        coverage::FULL.set(false);
        assert_eq!(full.stats.composited_tiles, 0);
        assert!(full.screen == edited.screen, "different warm pixels at {scale} {angle}");
    }
    let view = corners(1. / 32., 0., false);
    gpu.matte = Some(crate::LayerMatte { fade: 79, touch: false });
    let matte = gpu.draw(&doc, view, Rect::EVERYTHING);
    assert!(!sparse(&gpu));
    assert!(matte.at(88, 44)[3] > 0);
    gpu.matte = None;
    let _ = gpu.draw(&doc, view, Rect::from_min_max(pos2(110., 49.), pos2(143., 72.)));
    assert!(!sparse(&gpu));
}
