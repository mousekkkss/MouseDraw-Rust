//! Shared fixture for comparing the row planner across revisions.
//! The timed loops use only the existing inspect and materialize paths.
use super::*;
use std::{hint::black_box, time::Instant};

const PAGES: usize = 16;
const PASSES: usize = 8;

fn source(kind: &str, distinct: usize, seed: usize) -> Vec<Color> {
    let mut pixels = vec![CLEAR; PIXELS];
    for (y, row) in pixels.chunks_exact_mut(SIDE).enumerate() {
        let id = (y * 29 + seed) % distinct;
        match kind {
            "solid" => row.fill([seed as u16, 383, 41023, 65535]),
            "gradient" => {
                for (x, p) in row.iter_mut().enumerate() {
                    let n = (x * 19 + y / 4 + seed) as u16;
                    *p = [17, 4097, n, n.wrapping_mul(31)];
                }
            }
            "mask_runs" => {
                let alpha = (y / 8 * 3777 + seed + 1) as u16;
                row[11..23].fill([0, 0, 0, alpha]);
            }
            "hidden" => row[SIDE - 2] = [57, 40960 + id as u16, seed as u16, 0],
            "edge" | "overflow" => {
                for (x, p) in row[7..41].iter_mut().enumerate() {
                    *p = [1781, 30121, 5553, (id * 701 + x * 13 + 1) as u16];
                }
            }
            "noise" => {
                for (x, p) in row.iter_mut().enumerate() {
                    let n = (id * SIDE + x + seed) as u16;
                    *p = [n.wrapping_mul(4373), n.rotate_left(5), !n, 65535];
                }
            }
            _ => unreachable!(),
        }
    }
    pixels
}

fn median_per_page(mut batch: impl FnMut()) -> u128 {
    batch();
    let mut times = [0; 9];
    for ns in &mut times {
        let start = Instant::now();
        for _ in 0..PASSES { batch(); }
        *ns = start.elapsed().as_nanos() / (PAGES * PASSES) as u128;
    }
    times.sort_unstable();
    times[times.len() / 2]
}

#[test]
#[ignore = "synthetic release comparison of row collisions and complete row packing"]
fn collision_row_cost() {
    for (kind, distinct) in [
        ("solid", 1), ("gradient", 32), ("mask_runs", 16), ("hidden", LIMIT),
        ("edge", LIMIT), ("overflow", LIMIT + 1), ("noise", SIDE),
    ] {
        let pages: Vec<_> = (0..PAGES).map(|seed| source(kind, distinct, seed)).collect();
        for pixels in &pages {
            let plan = Plan::inspect(pixels);
            assert_eq!(plan.is_some(), distinct <= LIMIT, "{kind}");
            if let Some(plan) = plan {
                assert_eq!(plan.unique().len(), distinct, "{kind}");
                let rows = plan.materialize().unwrap();
                for (y, row) in pixels.chunks_exact(SIDE).enumerate() {
                    assert_eq!(rows.row(y), row, "{kind} row {y}");
                }
            }
        }
        let inspect_ns = median_per_page(|| {
            for pixels in &pages {
                let _ = black_box(Plan::inspect(black_box(pixels.as_slice())));
            }
        });
        let pack_ns = median_per_page(|| {
            for pixels in &pages {
                let _ = black_box(Plan::inspect(black_box(pixels.as_slice()))
                    .and_then(|plan| plan.materialize()));
            }
        });
        eprintln!("row_cost case={kind} pages={PAGES} distinct={distinct} inspect_ns={inspect_ns} pack_ns={pack_ns}");
    }
}
