//! Standalone comparison against the previous four-run layout. This uses
//! only the public tile calls and existing private ramp operations.
use super::*;
use std::{hint::black_box, time::Instant};

fn pattern(kind: &str, step: usize) -> Vec<Color> {
    (0..PIXELS).map(|i| {
        let x = (i % SIDE) as u16;
        let y = (i / SIDE / step) as u16;
        let v = (65_479u16).wrapping_add(3 * x).wrapping_add(y);
        match kind {
            "single" => [78, 97, v, v.wrapping_mul(7)],
            "duet" => [78, 97, v, if x < 5 { 0 } else { v.wrapping_mul(7) }],
            "uneven" => [y*y, 97, v, if x < y + 5 { 0 } else { v.wrapping_mul(7) }],
            "byte" => [x*107+y*23, x*9, x*14, x*121+y].map(|v| (v & 255)*257),
            "quad" => match x {
                0..=6 => [x * 7, 43, y, 0],
                7..=90 => [100u16.wrapping_sub(93 * x), y, x * 19, y + x],
                91..=126 => [1, 2, 65535, 19],
                _ => [0, 12341, y * 7, 0],
            },
            _ => unreachable!(),
        }
    }).collect()
}

fn median(mut work: impl FnMut()) -> u128 {
    work();
    let mut times = [0; 7];
    for elapsed in &mut times {
        let start = Instant::now();
        for _ in 0..12 { work(); }
        *elapsed = start.elapsed().as_nanos() / 12;
    }
    times.sort_unstable();
    times[3]
}

#[test]
#[ignore = "synthetic release comparison of exact ramp storage and access"]
fn cold_ramp_bytes_and_reads() {
    for kind in ["single", "duet", "uneven", "byte", "quad"] {
        let mut tile_bytes = 0;
        let mut ramp_bytes = 0;
        let mut rgba = vec![CLEAR; PIXELS];
        let mut alpha = [0u16; SIDE];
        let mut pages = Vec::new();
        for step in 4..=16 {
            let raw = pattern(kind, step);
            let page = Tile::compact_samples(&raw, true).unwrap();
            let rows = Rows::pack(&raw).unwrap();
            let ramps = Ramps::pack(&rows).unwrap();
            tile_bytes += page.buffer_bytes();
            ramp_bytes += ramps.bytes();
            ramps.fill(0, &mut rgba);
            assert_eq!(raw, rgba);
            for y in 0..SIDE {
                ramps.alpha(y * SIDE, &mut alpha);
                for (x, &a) in alpha.iter().enumerate() {
                    assert_eq!(ramps.pixel(y, x), raw[y * SIDE + x]);
                    assert_eq!(a, raw[y * SIDE + x][3]);
                }
            }
            pages.push((rows, ramps));
        }
        let pack = median(|| {
            for (rows, _) in &pages { black_box(Ramps::pack(black_box(rows)).unwrap()); }
        });
        let full = median(|| {
            for (_, ramps) in &pages {
                ramps.fill(0, &mut rgba);
                black_box(&rgba[..]);
            }
        });
        let row = median(|| {
            for (_, ramps) in &pages {
                for y in 0..SIDE {
                    ramps.fill(y * SIDE, &mut rgba[..SIDE]);
                    black_box(&rgba[..SIDE]);
                }
            }
        });
        let mask = median(|| {
            for (_, ramps) in &pages {
                for y in 0..SIDE {
                    ramps.alpha(y * SIDE, &mut alpha);
                    black_box(&alpha);
                }
            }
        });
        let point = median(|| {
            for (_, ramps) in &pages {
                for i in 0..2048 {
                    let at = (i * 1597) % PIXELS;
                    black_box(ramps.pixel(at / SIDE, at % SIDE));
                }
            }
        });
        eprintln!("ramp_reads kind={kind} pages={} tile_bytes={tile_bytes} ramp_bytes={ramp_bytes} pack_ns={pack} full_ns={full} rows_ns={row} alpha_ns={mask} points_ns={point}", pages.len());
    }
}
