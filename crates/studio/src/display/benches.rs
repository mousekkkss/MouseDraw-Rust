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

// A complete frame, not one texture. Include the first visible ring of
// neighbours and their padding, and check every display byte before timing.
#[test]
#[ignore = "measure full adjacent viewport and fractional zoom borders"]
fn cold_navigation_frame() {
    for (edge,layers,dense) in [
        (2048,24,false),(4096,48,false),(8192,128,false),
        (4096,24,true),(8192,128,true)
    ] {
        let d=scene(edge,layers,dense);
        let mid=edge/(2*EDGE);
        let radius=if dense{1}else{3};
        let mut keys:Vec<_>=(mid-radius..=mid+radius)
            .flat_map(|y| (mid-radius..=mid+radius).map(move |x|[x,y])).collect();
        keys.sort_by_key(|&[x,y]|x.abs_diff(mid).pow(2)+y.abs_diff(mid).pow(2));
        for level in [2,3,4,5,6] {
            let mut times=[Vec::new(),Vec::new()];
            let mut digest=None;
            for round in 0..6 {
                let mut images=None;
                for pass in 0..2 {
                    let mode=(round+pass)%2;
                    let t=Instant::now();
                    let frames:Vec<ColorImage>=if mode==0 {
                        keys.iter().map(|&key|texture(&d,key,level,None,None)).collect()
                    } else {
                        let mut frame=grid::Frame::new(&d,level,keys.iter().copied());
                        keys.iter().map(|&key|frame.image(key,level,None,None)).collect()
                    };
                    let elapsed=t.elapsed().as_micros();
                    if round>0 {times[mode].push(elapsed);}
                    if let Some(ref other)=images {
                        assert_eq!(&frames,other);
                    } else {images=Some(frames);}
                }
                let mut hash=Sha256::new();
                for f in images.unwrap() {
                    for p in f.pixels {hash.update(p.to_array());}
                }
                let hex=format!("{:x}",hash.finalize());
                assert_eq!(digest.get_or_insert(hex.clone()),&hex);
            }
            for v in &mut times{v.sort_unstable();}
            println!("nav_grid {edge} {layers} {dense} {level} {} {} {}",
                     times[0][2],times[1][2],digest.unwrap());
        }
    }
}

mod updates;
