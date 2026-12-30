use super::super::{Pyramid, Texture};
use crate::Curve;
use std::{cell::Cell, sync::Arc, time::Instant};

thread_local! {
    pub(super) static REFERENCE: Cell<bool> = const { Cell::new(false) };
}

mod deep;

fn previous<T>(on: bool, work: impl FnOnce() -> T) -> T {
    struct Reset(bool);
    impl Drop for Reset {
        fn drop(&mut self) { REFERENCE.set(self.0); }
    }
    let _reset = Reset(REFERENCE.replace(on));
    work()
}

fn pattern(w: u32, h: u32, family: u8) -> Texture {
    let mut alpha = Vec::with_capacity((w * h) as usize);
    let mut rgb = Vec::with_capacity(alpha.capacity());
    for i in 0..w * h {
        let word = (i as u16).wrapping_mul(4507).rotate_left(3);
        let (x, y) = (i % w, i / w);
        let a = match family {
            0 => 65535,
            1 => (word & 255) * 257,
            _ if x < 2 && y < 2 => 0,
            _ if x < 4 && y < 2 => 1,
            _ if x < 6 && y < 2 => u16::from(x == 4 && y == 0),
            _ => word,
        };
        alpha.push(a);
        rgb.push([!word, word.rotate_left(7), (x ^ y) as u16]);
    }
    let mut t = Texture::new(w, h, alpha).unwrap();
    t.rgb = Some(rgb.into());
    t
}

fn fresh(base: &Texture, profile: bool) -> Texture {
    let mut t = base.clone();
    t.prepared = Arc::default();
    if profile {
        let curve = Curve(vec![[0., 0.13], [0.37, 0.16], [0.76, 0.74], [1., 0.97]]);
        t = t.with_profile(&curve, false).unwrap();
    }
    t
}

fn equal(actual: &Pyramid, expected: &Pyramid) {
    assert_eq!(actual.len(), expected.len());
    for (i, (a, b)) in actual.iter().zip(expected.iter()).enumerate() {
        assert_eq!((a.width, a.height), (b.width, b.height));
        assert!(a.data == b.data, "coverage level {}", i + 1);
        assert!(a.rgb == b.rgb, "RGB level {}", i + 1);
    }
}

#[test]
fn color_reduction_matches_weighted_odd_even_hidden_and_mapped_inputs() {
    for (w, h) in [(2, 2), (6, 2), (2, 8), (3, 9), (38, 17), (46, 38), (532, 512)] {
        for family in 0..3 {
            let base = pattern(w, h, family);
            for profile in [false, true] {
                let old = fresh(&base, profile);
                let now = fresh(&base, profile);
                let expected = previous(true, || old.levels());
                equal(now.levels(), expected);
                if family == 2 && w >= 6 && w % 2 == 0 && h % 2 == 0 {
                    let (_, _, mask, rgb) = now.mip(1);
                    let rgb = rgb.unwrap();
                    assert_eq!((mask[0], rgb[0]), (0, [0; 3]));
                    // One covered texel can round the reduced A16 to zero
                    // while still retaining its source colour in that level.
                    assert_eq!(rgb[2], base.rgb().unwrap()[4]);
                    if !profile { assert_eq!(mask[2], 0); }
                }
            }
        }
    }
}

#[test]
#[ignore = "paired native RGB mip generation on unprepared sources, release only"]
fn paired_color_reduction() {
    for (w, h) in [(1024, 768), (2048, 1536)] {
        for (family, profile) in [(0, false), (1, true), (2, false), (2, true)] {
            let base = pattern(w, h, family);
            let gold = fresh(&base, profile);
            let expected = previous(true, || gold.levels());
            let mut samples = [Vec::new(), Vec::new()];
            for cycle in 0..13 {
                for i in [cycle % 2, 1 - cycle % 2] {
                    let t = fresh(&base, profile);
                    let (pyramid, ns) = previous(i == 0, || {
                        let start = Instant::now();
                        let levels = t.levels();
                        (levels, start.elapsed().as_nanos())
                    });
                    equal(pyramid, expected);
                    if cycle >= 2 { samples[i].push(ns); }
                }
            }
            for series in &mut samples { series.sort_unstable(); }
            println!("measurement color_reduction width={w} height={h} family={family} profile={profile} repetitions=11 prior_p50_ns={} current_p50_ns={} prior_p95_ns={} current_p95_ns={}",
                samples[0][5], samples[1][5], samples[0][10], samples[1][10]);
        }
    }
}
