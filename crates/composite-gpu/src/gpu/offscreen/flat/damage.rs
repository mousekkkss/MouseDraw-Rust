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
                let mut sample = [(0, 0, 0); 2];
                let mut first = None;
                for (index, full) in [i % 2 == 0, i % 2 == 1].into_iter().enumerate() {
                    if index == 1 {
                        let _ = gpu.draw(&prev, corners, Rect::EVERYTHING);
                    }
                    crate::gpu::FORCE_FULL.set(full);
                    let at = Instant::now();
                    let edited = gpu.draw(&doc, corners, Rect::EVERYTHING);
                    sample[usize::from(!full)] = (at.elapsed().as_micros() as u64,
                        edited.stats.upload_bytes, edited.stats.composited_pixels);
                    crate::gpu::FORCE_FULL.set(false);
                    if let Some(previous) = &first { same(previous, &edited); }
                    first = Some(edited);
                }
                assert_eq!(sample[0].1, sample[1].1);
                assert!(sample[1].2 <= sample[0].2);
                if i == 8 { assert_eq!(sample[0].2, sample[1].2); }
                marks.push(sample);
                trim(&mut gpu.renderer);
                let cold = gpu.draw(&doc, corners, Rect::EVERYTHING);
                same(first.as_ref().unwrap(), &cold);
            }
            eprintln!("gpu_regions {n} {zoom} {marks:?}");
            assert!(marks.iter().any(|sample| sample[0].2 > sample[1].2));
        }
    }
}
