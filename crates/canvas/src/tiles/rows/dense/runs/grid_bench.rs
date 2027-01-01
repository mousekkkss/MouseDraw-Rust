//! Copy this module and its declaration to the comparison revision. Use
//! the same public entry points as the thumbnail and preview compositors.
use super::*;
use std::{hint::black_box, time::Instant};

fn pixels(kind: &str, step: usize) -> Vec<Color> {
    (0..PIXELS).map(|i| {
        let (x, y) = (i % SIDE, i / SIDE / step);
        let v = (65_479 + 3*x + y) as u16;
        match kind {
            "single" => [78, 97, v, v.wrapping_mul(7)],
            "duet" => [78, 97, v, if x < 5 { 0 } else { v.wrapping_mul(7) }],
            "uneven" => [(y*y) as u16, 97, v, if x < y + 5 { 0 } else { v.wrapping_mul(7) }],
            "byte" => [x*107+y*23, x*9, x*14, x*121+y].map(|v| (v & 255) as u16 * 257),
            "quad" => [(x/32*1000 + y) as u16, (51*x) as u16, v, (17*x+y) as u16],
            _ => unreachable!(),
        }
    }).collect()
}

fn median(iterations: usize, mut work: impl FnMut()) -> u128 {
    work();
    let mut times = [0; 7];
    for ns in &mut times {
        let start = Instant::now();
        for _ in 0..iterations { work(); }
        *ns = start.elapsed().as_nanos() / iterations as u128;
    }
    times.sort_unstable();
    times[3]
}

#[test]
#[ignore = "synthetic end-to-end grid and row reads, including lock and output"]
fn sparse_ramp_grid_and_rows() {
    for kind in ["single", "duet", "uneven", "byte", "quad"] {
        let pages: Vec<_> = (4..=16).map(|step| {
            let raw = pixels(kind, step);
            let tile = Tile::compact_samples(&raw, true).unwrap();
            (tile, raw)
        }).collect();
        let bytes: usize = pages.iter().map(|(t, _)| t.buffer_bytes()).sum();
        for n in [1, 2, 4, 8, 16, 32, 64] {
            let coords: Vec<_> = (0..n).map(|i| ((2*i+1)*SIDE/(2*n)) as u8).collect();
            let mut grid = [[0; 4]; 512];
            let mut row = [CLEAR; SIDE];
            let mut out = [CLEAR; SIDE];
            for (page, raw) in &pages {
                for ys in coords.chunks(512/n) {
                    page.copy_grid(&coords, ys, n, &mut grid);
                    for (j, &y) in ys.iter().enumerate() {
                        let sample = page.sample_row(y as usize, &coords, &mut row);
                        for (i, &x) in coords.iter().enumerate() {
                            let expected = raw[y as usize * SIDE + x as usize];
                            assert_eq!(grid[j*n+i], expected);
                            assert_eq!(sample(i), expected);
                        }
                    }
                }
                assert!(page.contiguous_pixels().is_none());
            }
            let iterations = (65_536 / (pages.len() * n * n)).max(2);
            let grid_ns = median(iterations, || {
                for (page, _) in &pages {
                    for ys in coords.chunks(512/n) {
                        page.copy_grid(&coords, ys, n, &mut grid);
                        black_box(&grid[..n*ys.len()]);
                    }
                }
            });
            let row_ns = median(iterations, || {
                for (page, _) in &pages {
                    for &y in &coords {
                        let sample = page.sample_row(y as usize, &coords, &mut row);
                        for (i, dst) in out[..n].iter_mut().enumerate() {
                            *dst = sample(i);
                        }
                        black_box(&out[..n]);
                    }
                }
            });
            eprintln!("ramp_grid kind={kind} n={n} pages={} bytes={bytes} grid_ns={grid_ns} row_ns={row_ns}", pages.len());
        }
    }
}
