use super::*;
use std::time::Instant;

#[test]
#[ignore = "real GPU readback of local edits, undo and viewport changes"]
fn small_edits_over_dense_masks_match_a_fresh_projection() {
    let mut gpu = pollster::block_on(Gpu::new());
    for n in [24, 48, 128] {
        let mut doc = sheets(n, Depth::Sixteen, true);
        // Keep the changing colour and mask as regular source pages.
        doc.active_mut().pixels.row_mut(13, 15, WIDTH)[0][0] = 3567;
        doc.active_mut().mask.as_mut().unwrap().row_mut(13, 15, WIDTH)[0][3] = 51798;
        for zoom in [1, 2, 4, 16] {
            let corners = VIEW.map(|p| pos2(p.x / zoom as f32, p.y / zoom as f32));
            trim(&mut gpu.renderer);
            let _ = gpu.draw(&doc, corners, Rect::EVERYTHING);
            let mut marks = Vec::new();
            for i in 0..12u32 {
                let prev = doc.clone();
                let x = [0, 127, 73, 46][i as usize % 4];
                let y = [0, 1, 93, 127][i as usize % 4];
                let layer = doc.active_mut();
                let word = (7 + i * 2865) as u16;
                layer.pixels.row_mut(x, y, WIDTH)[0] = [word, 65182, 10289, !word];
                if i % 2 == 0 {
                    layer.mask.as_mut().unwrap().row_mut(115 - i, 117, WIDTH)[0][3] = word;
                }
                if i % 4 == 2 {
                    for k in 0..13 {
                        layer.pixels.row_mut(x, y+k, WIDTH)[0] = [word, 77, 88, 65535];
                    }
                }
                if i == 8 { layer.opacity /= 2; }
                let at = Instant::now();
                let edited = gpu.draw(&doc, corners, Rect::EVERYTHING);
                marks.push((at.elapsed().as_micros() as u64, edited.stats.upload_bytes,
                    edited.stats.composited_tiles));
                if i % 3 == 2 {
                    let _ = gpu.draw(&prev, corners, Rect::EVERYTHING);
                    let redo = gpu.draw(&doc, corners, Rect::EVERYTHING);
                    same(&edited, &redo);
                }
                if i % 4 == 3 {
                    trim(&mut gpu.renderer);
                    let cold = gpu.draw(&doc, corners, Rect::EVERYTHING);
                    same(&edited, &cold);
                }
            }
            eprintln!("gpu_damage {n} {zoom} {marks:?}");
        }
    }
}
