//! Measure only the plane directory. Both shared pages are allocated and
//! faulted in before recording the baseline. Each case gets a new process.
use super::*;
use std::{hint::black_box, time::Instant};

fn rss() -> usize {
    let status = std::fs::read_to_string("/proc/self/status").unwrap();
    status.lines().find_map(|s| s.strip_prefix("VmRSS:")).unwrap()
        .split_whitespace().next().unwrap().parse().unwrap()
}

#[test]
#[ignore = "directory metadata and lookup cost on Linux"]
fn plane_index_and_snapshot() {
    let width: u32 = std::env::var("MD_DIRECTORY_WIDTH").unwrap().parse().unwrap();
    assert!([1, 2, 8, 32, 128].contains(&width));
    let height = 128;
    let layers = 512 / width;
    let pages = [1, 2].map(|v| Arc::new(Tile::from_pixels(vec![[v; 4]; PIXELS]).unwrap()));
    let mut planes = Vec::with_capacity(layers as usize);
    let before = rss();
    let start = Instant::now();
    for z in 0..layers {
        let mut plane = Tiles::default();
        for y in 0..height {
            for i in 0..width {
                let x = (i + 17 * y + z) % 128;
                plane.set([x, y], Some(pages[(i % 2) as usize].clone()));
            }
        }
        planes.push(plane);
    }
    let build = start.elapsed().as_nanos();
    let resident = rss().saturating_sub(before);
    assert_eq!(planes.iter().map(Tiles::len).sum::<usize>(), 65536);
    let mut digest = 0u64;
    let start = Instant::now();
    for _ in 0..8 {
        for (z, plane) in planes.iter().enumerate() {
            for y in 0..height {
                for i in 0..width {
                    let x = (i + 17 * y + z as u32) % 128;
                    let hit = black_box(plane).tile([x, y]).unwrap();
                    digest += u64::from(Arc::ptr_eq(hit, &pages[0])) + 1;
                    digest += u64::from(plane.tile([x + 128, y]).is_some());
                }
            }
        }
    }
    let lookup = start.elapsed().as_nanos();
    assert_eq!(digest, if width == 1 { 1048576 } else { 786432 });
    let start = Instant::now();
    let mut window = 0usize;
    for _ in 0..24 {
        for plane in &planes {
            for ([x, y], _) in black_box(plane).window([15, 3], [95, 117]) {
                window += (x + y) as usize;
            }
        }
    }
    let scan = start.elapsed().as_nanos();
    let expected = planes.iter().flat_map(Tiles::iter)
        .filter(|([x, y], _)| (15..=95).contains(x) && (3..=117).contains(y))
        .map(|([x,y], _)| (x+y) as usize).sum::<usize>();
    assert_eq!(window, expected * 24);
    let start = Instant::now();
    for i in 0..4096u32 {
        let z = i % layers;
        let source = &planes[z as usize];
        let mut copy = source.clone();
        let y = i.wrapping_mul(73) % height;
        let key = [(17 * y + z) % 128, y];
        copy.set(key, Some(pages[1].clone()));
        assert!(Arc::ptr_eq(black_box(&copy).tile(key).unwrap(), &pages[1]));
        assert!(Arc::ptr_eq(source.tile(key).unwrap(), &pages[0]));
    }
    let edit = start.elapsed().as_nanos();
    eprintln!("directory_case width={width} kib={resident} build={build} lookup={lookup} scan={scan} edit={edit} check={digest}-{window}");
}
