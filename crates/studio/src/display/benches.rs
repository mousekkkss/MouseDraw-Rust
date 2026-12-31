//! Cold CPU display misses, including the border for fractional scale/rotation.
//! No OS compositor, window creation or GPU time is included.
use super::*;
use mousedraw_canvas::{Blend, Depth, Layer, PIXELS, Tile, Tiles};
use sha2::{Digest, Sha256};
use std::{sync::Arc, time::Instant};

fn scene(size: u32, count: usize, dense: bool) -> Document {
    let mid = size / (2 * EDGE);
    let mut d = Document::new(size, size, Depth::Sixteen).unwrap();
    d.paper = Some([325, 831, 65492, 65535]);
    for k in 0..count {
        if k != 0 {
            d.layers.push(Layer::empty(k as u64 + 1, "Generated"));
        }
        let l = d.layers.last_mut().unwrap();
        let key = [mid + k as u32 % 7 - 3, mid + (k as u32 / 7) % 7 - 3];
        let data = (0..PIXELS).map(|p| {
            let v = (p * 3193 + k * 3709) as u16;
            [v, v.rotate_left(7), !v, v.rotate_left(2)]
        }).collect();
        let tile = Arc::new(Tile::from_pixels(data).unwrap());
        l.opacity = 60637;
        l.clip = k % 5 == 2;
        if k % 3 == 1 { l.blend = Blend::Multiply; }
        if k % 4 == 1 { l.mask = Some(Tiles::default()); l.mask_enabled = true; }
        let mut put = |c| {
            l.pixels.set(c, Some(tile.clone()));
            if let Some(m) = &mut l.mask { m.set(c, Some(tile.clone())); }
        };
        if dense {
            for y in mid - 1..=mid + 1 {
                for x in mid - 1..=mid + 1 { put([x, y]); }
            }
        } else {
            put(key);
        }
    }
    d.validate().unwrap();
    d
}

#[test]
#[ignore = "timed CPU LOD projection with every border pixel checked"]
fn cpu_layered_navigation() {
    for (edge, layers, dense) in [
        (2048, 24, false), (4096, 48, false), (8192, 128, false),
        (16384, 128, false), (4096, 24, true), (8192, 128, true),
    ] {
        let d = scene(edge, layers, dense);
        let c = edge / (2 * EDGE);
        for level in [0, 3, 6] {
            let key = [c, c];
            let mut center = Vec::new();
            let mut total = Vec::new();
            let mut original = Vec::new();
            let mut digest = None;
            for iteration in 0..9 {
                let start = Instant::now();
                std::hint::black_box(flatten_tile(&d, key, true));
                let base = start.elapsed().as_nanos();
                let render = |prepared| {
                    let start = Instant::now();
                    let image = if prepared {
                        texture(&d, key, level, None, None)
                    } else {
                        texture_using(&d, key, level, None, None, |x, y, line| {
                            mousedraw_canvas::sample_span(&d, x, y, true, line);
                        })
                    };
                    (image, start.elapsed().as_nanos())
                };
                let first = iteration % 2 == 0;
                let (image, a) = render(first);
                let (other, b) = render(!first);
                assert_eq!(image.pixels, other.pixels);
                let (entire, prior) = if first { (a, b) } else { (b, a) };
                let mut hash = Sha256::new();
                for p in image.pixels { hash.update(p.to_array()); }
                let hex = format!("{:x}", hash.finalize());
                if let Some(prior) = digest.replace(hex.clone()) { assert_eq!(hex, prior); }
                if iteration > 1 {
                    center.push(base);
                    total.push(entire);
                    original.push(prior);
                }
            }
            center.sort_unstable();
            total.sort_unstable();
            original.sort_unstable();
            println!("view_cpu {edge} {layers} {dense} {level} {} {} {} {}",
                center[3], original[3], total[3], digest.unwrap());
        }
    }
}
