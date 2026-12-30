//! First small contact, subsequent zoom and simultaneous preview reads.
use super::{Instant, Pyramid, Texture, equal, fresh, pattern, previous};

fn retained(levels: &Pyramid) -> usize {
    levels.iter().map(|l| l.data.len() * 2 + l.rgb.as_ref().map_or(0, |rgb| rgb.len() * 6)).sum()
}

fn same_tail(expected: &Pyramid, got: &Pyramid, w: u32, h: u32) {
    assert_eq!(expected.len(), got.len());
    assert!(expected.get(0).is_some() && got.get(0).is_none());
    assert_eq!(retained(expected) - retained(got), (w * h * 2) as usize);
    for i in 1..expected.len() {
        let a = expected.get(i).unwrap();
        let b = got.get(i).unwrap();
        assert_eq!((a.width, a.height), (b.width, b.height));
        assert!(a.data == b.data && a.rgb == b.rgb, "differing mip {}", i + 1);
    }
}

#[test]
fn deep_color_memory_two_roundings_zoom_and_shared_planes() {
    for (w, h) in [(2052, 4), (140, 2064), (2064, 140)] {
        for (family, profile) in [(0, false), (1, true), (2, false), (2, true)] {
            let base = pattern(w, h, family);
            let eager = fresh(&base, profile);
            let lazy = fresh(&base, profile);
            let gold = previous(true, || eager.levels());
            let first = lazy.view(0.25);
            let live = lazy.pyramid().get().unwrap();
            same_tail(gold, live, w, h);
            assert!(first.data == eager.view(0.25).data);
            let old = lazy.mip(2);
            assert_eq!(old.2.as_ptr(), first.data.as_ptr());
            // An unrequested mip never blocks the renderer or builds a plane.
            assert_eq!(lazy.mip(1).0, w);
            assert!(live.get(0).is_none());
            if profile && w * h > 512 * 512 {
                assert!(lazy.response.as_ref().unwrap().data.get().is_none());
            }
            std::thread::scope(|scope| {
                let worker = scope.spawn(|| lazy.view(0.5).data.as_ptr() as usize);
                lazy.prepare();
                let half = worker.join().unwrap();
                assert_eq!(half, lazy.mip(1).2.as_ptr() as usize);
            });
            equal(lazy.levels(), gold);
            assert_eq!(old.2.as_ptr(), lazy.mip(2).2.as_ptr());
            assert_eq!(old.3.unwrap().as_ptr(), lazy.mip(2).3.unwrap().as_ptr());
            assert!(lazy.mip(0).2 == eager.view(1.).data);
        }
    }
}

#[test]
fn deep_color_memory_keeps_first_level_when_requested_or_needed_by_preview() {
    for (w, h, color, scale) in [
        (2048, 32, true, 0.25), (2050, 32, true, 0.2),
        (2052, 34, true, 0.25), (2052, 32, false, 0.125),
        (2052, 32, true, 0.2501), (2052, 32, true, 0.5),
    ] {
        let mut tex = pattern(w, h, 2);
        if !color { tex.rgb = None; }
        let eager = fresh(&tex, false);
        let gold = previous(true, || eager.levels());
        tex.view(scale);
        assert_eq!(tex.mip(1).0, w.div_ceil(2));
        equal(tex.pyramid().get().unwrap(), gold);
    }
    let single = pattern(1, 1, 1);
    assert_eq!(single.view(0.125).data, single.coverage());
    assert_eq!(single.levels().len(), 0);
}

#[test]
#[ignore = "cold large RGB reductions and retained mip payload, release only"]
fn paired_deep_color_memory() {
    for (w, h, family, profile) in [
        (3072, 1536, 0, false), (3072, 1536, 1, true),
        (4096, 2048, 2, false), (4096, 4096, 2, true),
    ] {
        let base = pattern(w, h, family);
        let gold = fresh(&base, profile);
        let expected = gold.levels();
        let mut timing = [Vec::new(), Vec::new()];
        let mut bytes = [0; 2];
        for cycle in 0..13 {
            for i in [cycle % 2, 1 - cycle % 2] {
                let t = fresh(&base, profile);
                let start = Instant::now();
                if i == 0 { t.levels(); }
                let view = std::hint::black_box(t.view(0.0625));
                let elapsed = start.elapsed().as_nanos();
                let actual = t.pyramid().get().unwrap();
                bytes[i] = retained(actual);
                assert!(view.data == gold.view(0.0625).data);
                if i == 0 {
                    equal(actual, expected);
                } else {
                    same_tail(expected, actual, w, h);
                }
                if cycle >= 2 { timing[i].push(elapsed); }
            }
        }
        for times in &mut timing { times.sort_unstable(); }
        println!("measurement deep_color_memory width={w} height={h} family={family} profile={profile} repetitions=11 prior_p50_ns={} current_p50_ns={} prior_p95_ns={} current_p95_ns={} prior_pixel_bytes={} current_pixel_bytes={} intermediate_bytes={}",
            timing[0][5], timing[1][5], timing[0][10], timing[1][10], bytes[0], bytes[1], w*8);
    }
}
