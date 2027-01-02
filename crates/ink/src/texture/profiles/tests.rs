use super::*;
use crate::Curve;
use std::time::Instant;

// Control the budget deterministically without consuming the allowance
// of other unit tests. A zero budget selects the pre-cache behavior.
fn isolated<T>(limit: usize, run: impl FnOnce() -> T) -> T {
    struct Restore(Option<Registry>);
    impl Drop for Restore {
        fn drop(&mut self) {
            TEST_POOL.replace(self.0.take());
        }
    }
    let _guard = Restore(TEST_POOL.replace(Some(Registry::new(limit))));
    run()
}

fn reserved() -> usize {
    TEST_POOL.with(|slot| {
        let pool = slot.borrow();
        let entries = pool.as_ref().unwrap().entries.lock().unwrap();
        entries.iter().map(|r| r.bytes).sum()
    })
}

fn source(w: u32, h: u32, color: bool) -> Texture {
    let plane = (0..w*h).map(|i| (i.wrapping_mul(91127) ^ i.rotate_left(13)) as u16);
    if color {
        Texture::colored(w, h, plane.map(|p| [!p, p.rotate_left(7), p ^ 0x7359, p]).collect()).unwrap()
    } else {
        Texture::new(w, h, plane.collect()).unwrap()
    }
}

fn transfer(amount: f32) -> Curve {
    Curve(vec![[0., 0.09], [0.45, amount], [1., 0.99]])
}

#[test]
fn only_sampled_profiles_are_retained_and_incomplete_planes_cannot_be_previewed() {
    let check = |raw: Texture, joined| isolated(LIMIT, || {
        assert!(raw.rgb().is_some());
        assert_eq!(raw.rgb.is_none(), joined);
        let n = (513 * 515) as usize;
        assert_eq!(raw.coverage.capacity(), if joined { 4 * n } else { n });
        let curve = transfer(0.19);
        let first = raw.with_profile(&curve, false).unwrap();
        assert_eq!(reserved(), 0);
        let weak = first.preview_owner();
        let charge = charge(&raw, first.response.as_ref().unwrap());
        let reduced = first.view(0.23);
        assert_eq!(reserved(), charge);
        assert!(first.response.as_ref().unwrap().data.get().is_none());
        assert!(raw.with_profile(&curve, true).is_none());
        let next = raw.with_profile(&curve, false).unwrap();
        assert_eq!(first.preview_key(), next.preview_key());
        assert!(std::ptr::eq(reduced.data, next.view(0.23).data));
        next.view(1.);
        assert_eq!(reserved(), charge);
        let preview = std::thread::scope(|s| {
            s.spawn(|| raw.with_profile(&curve, true).unwrap()).join().unwrap()
        });
        assert_eq!(preview.preview_key(), next.preview_key());
        let expected = first.mip(1).2.to_vec();
        let other = raw.with_profile(&transfer(0.77), false).unwrap();
        assert!(other.view(0.5).data != &expected[..]);
        assert!(first.mip(1).2 == &expected[..]);
        assert!(raw.with_profile(&curve, true).is_none());
        assert_eq!(reserved(), charge);
        drop((preview, next, first));
        assert!(weak.upgrade().is_none());

        let token = raw.preview_owner();
        let mapped = other.preview_owner();
        let pixels = Arc::downgrade(&raw.coverage);
        let colors: std::sync::Weak<dyn Send + Sync> = match raw.rgb.as_ref() {
            Some(rgb) => Arc::downgrade::<Vec<[u16; 3]>>(rgb),
            None => Arc::downgrade::<Vec<u16>>(&raw.coverage),
        };
        drop((raw, other));
        assert!(token.upgrade().is_none());
        assert!(mapped.upgrade().is_none());
        assert_eq!(pixels.strong_count(), 0);
        assert_eq!(colors.strong_count(), 0);
    });
    check(source(513, 515, true), true);
    let words = (0..513 * 515u32).map(|i| {
        let v = (i.wrapping_mul(91127) ^ i.rotate_left(13)) as u16;
        [!v, v.rotate_left(7), v ^ 0x7359, v]
    });
    check(Texture::colored_from_iter(513, 515, words).unwrap(), false);
}

#[test]
fn evicting_one_tip_respects_active_strokes_and_a_busy_slot_never_blocks() {
    let a = source(513, 515, false);
    let b = source(515, 513, false);
    let curve = transfer(0.74);
    let active = a.with_profile(&curve, false).unwrap();
    let exact = charge(&a, active.response.as_ref().unwrap());
    isolated(exact, || {
        active.prepare();
        assert_eq!(reserved(), exact);
        let saved = active.view(0.25).data.to_vec();
        let slot = a.prepared.last.lock().unwrap();
        assert!(a.with_profile(&curve, true).is_none());
        let busy = b.with_profile(&curve, false).unwrap();
        busy.prepare();
        assert!(b.with_profile(&curve, true).is_none());
        drop(slot);
        assert!(a.with_profile(&curve, true).is_some());
        let available = b.with_profile(&curve, false).unwrap();
        available.prepare();
        assert_eq!(reserved(), exact);
        assert!(a.with_profile(&curve, true).is_none());
        assert!(b.with_profile(&curve, true).is_some());
        assert!(active.view(0.25).data == &saved[..]);
        assert_eq!(active.preview_key(), active.with_profile(&curve, true).unwrap().preview_key());
    });
}

#[test]
fn reservation_accounts_for_odd_rgb_reductions_and_full_resolution_before_retention() {
    let raw = source(543, 489, true);
    let curve = transfer(0.81);
    let first = raw.with_profile(&curve, false).unwrap();
    let exact = charge(&raw, first.response.as_ref().unwrap());
    isolated(exact - 1, || {
        first.view(0.25);
        assert_eq!(reserved(), 0);
        first.view(1.);
        assert_eq!(reserved(), 0);
        let profile = first.response.as_ref().unwrap();
        let levels = profile.levels.get().unwrap();
        let live: usize = levels.iter().map(|l| {
            2 * l.data.len() + 6 * l.rgb.as_ref().unwrap().len()
        }).sum();
        assert!(exact >= live + raw.coverage().len() * 2);
        assert!(raw.with_profile(&curve, true).is_none());
    });
}

#[test]
#[ignore = "paired repeated large brush-tip sampling on synthetic A16/RGBA16, release only"]
fn paired_profile_reuse() {
    for color in [false, true] {
        let curve = transfer(0.21);
        for scale in [0.25, 1.] {
            let original = source(1025, 1023, color);
            let raw = source(1025, 1023, color);
            let mut series = [Vec::new(), Vec::new()];
            isolated(LIMIT, || {
                for cycle in 0..13 {
                    let mut images = Vec::new();
                    for index in [cycle % 2, 1 - cycle % 2] {
                        let sample = |source: &Texture| {
                            let start = Instant::now();
                            let tip = source.with_profile(&curve, false).unwrap();
                            std::hint::black_box(tip.view(scale));
                            (tip, start.elapsed().as_nanos())
                        };
                        let (tip, elapsed) = if index == 0 { isolated(0, || sample(&original)) }
                            else { sample(&raw) };
                        images.push(tip);
                        if cycle >= 2 { series[index].push(elapsed); }
                    }
                    let old = images[0].view(scale);
                    let new = images[1].view(scale);
                    assert!(old.data == new.data && old.rgb == new.rgb);
                }
            });
            for times in &mut series { times.sort_unstable(); }
            println!("measurement profile_reuse color={color} scale={scale} source=1025x1023 repetitions=11 prior_p50_ns={} current_p50_ns={} prior_p95_ns={} current_p95_ns={}",
                series[0][5], series[1][5], series[0][10], series[1][10]);
        }
    }
}
