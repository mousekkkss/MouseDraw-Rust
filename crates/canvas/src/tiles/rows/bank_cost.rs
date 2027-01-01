//! Baseline for small, verified material and type size costs.
use super::*;
use std::time::Instant;
use std::hint::black_box;

#[cfg(target_os = "linux")]
fn counters() -> (usize, usize) {
    let s = std::fs::read_to_string("/proc/self/status").unwrap();
    let read = |key| s.lines().find_map(|s| s.strip_prefix(key)).unwrap()
        .split_ascii_whitespace().next().unwrap().parse::<usize>().unwrap();
    (read("VmSize:"), read("VmRSS:"))
}

#[cfg(target_os = "linux")]
#[test]
#[ignore = "cold generated solids and ramps across many small layers"]
fn small_plane_records() {
    println!("record_sizes tile={} storage={} ramp={} raw={} solid={} dense={}",
        size_of::<Tile>(), size_of::<Storage>(), size_of::<Ramp>(), size_of::<RawPage>(),
        size_of::<Solid>(), size_of::<Dense>());
    let grouping = std::env::var_os("MD_RECORD_GROUP").is_some();
    let mut bank = ColdBatch::default();
    let mut page = vec![CLEAR; PIXELS];
    let mut layers = Vec::with_capacity(160);
    let (vm, rss) = counters();
    let mut retained = 0;
    let t = Instant::now();
    for z in 0..160u32 {
        let mut plane = Tiles::for_load(20).unwrap();
        for col in 0..20 {
            let id = (z * 41 + col + 1) * 31;
            if z % 5 == 0 {
                page.fill([0, 0, 0, (id * 19) as u16]);
            } else {
                for (index, v) in page.iter_mut().enumerate() {
                    let x = (index % SIDE) as u32;
                    let y = (index / SIDE) as u32;
                    let n = id + x * 3 + y / (4 + id % 13);
                    *v = [(id / 256) as u16, id as u16, n as u16,
                        if x < 5 { 0 } else { (n * 7) as u16 }];
                }
            }
            let (tile, charge) = if grouping {
                bank.compact(&page, true).unwrap()
            } else {
                let t = Tile::compact_samples(&page, true).unwrap();
                let c = t.buffer_bytes();
                (t, c)
            };
            retained += charge;
            plane.set([col, z % 16], Some(Arc::new(tile)));
        }
        layers.push(plane);
    }
    drop(bank);
    let build = t.elapsed().as_micros();
    let (a, b) = counters();
    let t = Instant::now();
    let mut digest = 0u64;
    let mut line = [CLEAR; SIDE];
    for step in 0..96 {
        for p in &layers {
            for (key, tile) in p.iter() {
                let y = (step * 311 + key[0] as usize * 13) % SIDE;
                let x = (step * 47 + key[1] as usize * 3) % SIDE;
                let v = black_box(tile).pixel(y * SIDE + x);
                let v2 = black_box(tile).scan(y * SIDE, &mut line)[x];
                assert_eq!(v, v2);
                digest = digest.rotate_left(13) ^ u64::from_le_bytes(bytemuck::cast(v));
            }
        }
    }
    let read = t.elapsed().as_micros();
    assert_eq!(layers.iter().map(Tiles::len).sum::<usize>(), 3200);
    assert_ne!(digest, 0);
    println!("record_cost grouped={grouping} kib={} rss={} retained={retained} build_us={build} read_us={read} check={digest}",
        a.saturating_sub(vm), b.saturating_sub(rss));
}
