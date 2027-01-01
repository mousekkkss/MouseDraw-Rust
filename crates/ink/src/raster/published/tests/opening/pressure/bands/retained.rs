//! A mixed 128x384 crop of a 4096 px bitmap, including an active row
//! and two deferred bands. Keep every display until the final projection.
use super::*;

#[test]
#[ignore = "same-runner time and live page size"]
fn retained_motion_crop() {
    use std::hash::{DefaultHasher, Hash, Hasher};
    use std::time::Instant;
    let b = Brush { size: 4096., ..material() };
    let one = Dab { x: 96.25, y: 201.125, radius: 2048., angle: 0.37, ..stamp() };
    let marks = [
        one,
        Dab { x: 487.25, angle: -0.17, flow: 0.58, ceiling: 0.29, ..one },
        Dab { x: 1436.4, angle: 0.067, flow: 0.000001, ceiling: 0.98, ..one },
        Dab { x: 992.5, flow: 0.31, ceiling: 0.63, mirror: [true, false], ..one },
        Dab { y: 31.75, flow: 0.49, mirror: [false, true], ..one },
        Dab { x: 43.75, angle: 0.7, flow: 0.73, ceiling: 0.42, ..one },
        Dab { x: 66.25, angle: -0.84, flow: 0.53, ..one },
    ];
    for real in 0..=3 {
        let mut a = Raster { memory: StrokeMemory::tracked(), ..Default::default() };
        let mut gold = Bands::new();
        let mut expected = Vec::new();
        let mut start = 0;
        let schedule = [1, 2, 4, 6, 7];
        for end in schedule {
            a.coated_packet(&mut gold, &b, INK, 157, &marks[start..end], end == 7);
            expected.push(gold.0.each_ref().map(|s| s.pixels.clone()));
            start = end;
        }
        let mut digest = DefaultHasher::new();
        expected.hash(&mut digest);
        let mut live = [0usize; 5];
        let mut implicit_count = [0usize; 5];
        let mut cpu = [0u128; 5];
        for rep in 0..9 {
            let mut t = raster();
            let mut seen = Bands::new();
            let mut held = Vec::with_capacity(4);
            let mut start = 0;
            for (i, end) in schedule.into_iter().enumerate() {
                let at = Instant::now();
                mixed(real * EDGE, || t.coated_packet(&mut seen, &b, INK, 157, &marks[start..end], end == 7));
                if rep > 0 { cpu[i] += at.elapsed().as_micros(); }
                assert!(!t.memory.refused());
                live[i] = t.pages.values().map(|p| p.bytes()).sum();
                implicit_count[i] = t.pages.values().filter(|p| implicit(p)).count();
                for (sheet, reference) in seen.0.iter().zip(&expected[i]) {
                    assert!(sheet.pixels == *reference);
                }
                if end < 7 { held.push(seen.frame()); }
                start = end;
            }
            drop(t);
            for (i, frames) in held.into_iter().enumerate() {
                for ((frame, sheet), words) in frames.iter().zip(&seen.0).zip(&expected[i]) {
                    assert!(render(&sheet.original, frame) == *words);
                }
            }
        }
        println!("retained_motion {real} {} {live:?} {implicit_count:?} {cpu:?}", digest.finish());
    }
}
