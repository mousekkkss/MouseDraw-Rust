//! Exercise two callbacks on one renderer. Source capacity alternates
//! between one and four pages without room for an atlas migration.
use super::*;

const W: u32 = 8 * EDGE;
const H: u32 = 9 * EDGE;

fn fill(doc: &mut Document, slots: std::ops::Range<u32>, seed: u16) {
    for i in slots {
        let v = seed.wrapping_add((i as u16).wrapping_mul(1997));
        let color = [v, !v, v.rotate_left(7), 47123];
        let page = Arc::new(Tile::from_pixels(vec![color; tiles::PIXELS]).unwrap());
        doc.active_mut().pixels.set([i % 8, i / 8], Some(page));
    }
}

fn table(invert: bool) -> crate::Lut {
    (0..crate::proof::CELLS).map(|i| {
        let [r, g, b] = [i % 33, i / 33 % 33, i / (33 * 33)].map(|j| ((j * 65535 + 16) / 32) as u16);
        if invert { [!b, g, r, 65535] } else { [b, !r, g, 65535] }
    }).collect::<Vec<_>>().into()
}

fn pair(gpu: &mut Gpu, docs: [&Document; 2], pages: [u64; 2], proofs: [Option<&crate::Lut>; 2])
    -> ([Stats; 2], Vec<u8>)
{
    let budgets: [u64; 2] = std::array::from_fn(|i| {
        BOOKKEEPING + pages[i] * PAGE_BYTES + if proofs[i].is_some() { LUT_BYTES } else { 0 }
    });
    measure(gpu, FAR, 0., |p, _| {
        for i in 0..2 {
            let left = 32. + 640. * i as f32;
            let right = left + W as f32 * 0.5;
            let bottom = 32. + H as f32 * 0.5;
            let view = [pos2(left, 32.), pos2(right, 32.), pos2(right, bottom), pos2(left, bottom)];
            // A declined callback must not displace a live frame index.
            assert!(!crate::paint_budgeted(p, docs[i], view, BOOKKEEPING + PAGE_BYTES, None));
            assert!(crate::paint_proof(p, docs[i], view, budgets[i], None, proofs[i].cloned()));
        }
        true
    });
    let state = gpu.renderer.callback_resources.get::<State>().unwrap();
    assert_eq!(state.frames.len(), 2);
    let stats = std::array::from_fn(|i| {
        let s = state.frames[i].stats;
        assert_eq!(s.level, 1);
        assert_eq!(s.resident_bytes, budgets[i]);
        s
    });
    (stats, read_screen(gpu))
}

#[test]
#[ignore = "requires a Vulkan or DX12 adapter"]
fn resized_outputs_keep_proofs_and_canvases_independent() {
    let mut gpu = pollster::block_on(Gpu::new());
    gpu.output = texture(&gpu.device, "Two canvases", [WIDTH_PX, HEIGHT_PX, 1], FORMAT,
        TextureUsages::RENDER_ATTACHMENT | TextureUsages::COPY_SRC);
    let mut left = Document::new(W, H, Depth::Sixteen).unwrap();
    let mut right = left.clone();
    fill(&mut left, 0..33, 3051);
    fill(&mut right, 0..33, 24913);
    let mut changed = left.clone();
    changed.active_mut().pixels.row_mut(0, 12, W)[5..56].fill([43, 61699, 1111, 65535]);
    let mut larger = left.clone();
    fill(&mut larger, 33..70, 5111);
    let (a, b) = (table(false), table(true));
    let scenes = [
        // Documents, atlas pages, proofs, recomposed tiles, LUT uploads.
        ([&left, &right], [5, 2], [Some(&a), None], [33, 33], [1, 0]),
        ([&left, &right], [2, 5], [Some(&a), None], [0, 0], [0, 0]),
        ([&left, &right], [5, 2], [Some(&b), Some(&a)], [0, 0], [1, 1]),
        ([&changed, &right], [2, 5], [None, Some(&a)], [1, 0], [0, 0]),
        ([&left, &right], [5, 2], [Some(&a), None], [1, 0], [1, 0]),
        // A second output page cannot go through the single-page shortcut.
        ([&larger, &right], [3, 5], [None, None], [70, 0], [0, 0]),
        ([&left, &right], [5, 2], [None, None], [33, 0], [0, 0]),
        // The same slot coordinates now name unrelated source pages.
        ([&right, &left], [2, 5], [None, None], [33, 33], [0, 0]),
    ];
    let mut screens = Vec::new();
    for (docs, pages, proofs, dirty, uploads) in scenes {
        let (stats, screen) = pair(&mut gpu, docs, pages, proofs);
        assert_eq!(stats.map(|s| s.composited_tiles), dirty);
        assert_eq!(stats.map(|s| s.uploaded_lut_bytes), uploads.map(|n| n * LUT_BYTES as u32));
        for s in stats {
            assert_eq!(s.upload_bytes, u64::from(s.composited_tiles) * tiles::BYTES as u64);
        }
        screens.push(screen);
    }
    assert!(screens[0] == screens[1] && screens[0] == screens[4]);
    assert!(screens[1] != screens[2] && screens[6] != screens[7]);
    for ((docs, pages, proofs, ..), expected) in scenes.into_iter().zip(screens) {
        crate::trim(&mut gpu.renderer);
        let (cold, screen) = pair(&mut gpu, docs, pages, proofs);
        assert!(cold.iter().all(|s| s.composited_tiles == s.visible_tiles));
        assert!(screen == expected);
    }
}
