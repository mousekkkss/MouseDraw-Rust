use super::{Arc, Response, Texture, TEXEL_LIMIT};
use std::cell::Cell;

thread_local! {
    static REJECT_SIZE: Cell<usize> = const { Cell::new(0) };
}

// Exercise the actual try_reserve_exact error path without a large allocation.
pub(super) fn reservation<T>(extra: usize) -> usize {
    if REJECT_SIZE.get() == size_of::<T>() { usize::MAX } else { extra }
}

fn deny<T>(run: impl FnOnce()) {
    struct Restore(usize);
    impl Drop for Restore {
        fn drop(&mut self) { REJECT_SIZE.set(self.0); }
    }
    let _restore = Restore(REJECT_SIZE.replace(size_of::<T>()));
    run();
}

#[test]
fn exact_source_moves_once_and_spare_capacity_is_not_pinned() {
    let data: Vec<u16> = (0..4096).collect();
    let pixels = data.as_ptr();
    let tex = Texture::new(4096, 1, data).unwrap();
    assert_eq!(tex.coverage().as_ptr(), pixels);
    let copy = tex.clone();
    assert!(Arc::ptr_eq(&tex.coverage, &copy.coverage));
    assert_eq!(tex.preview_key(), copy.preview_key());
    assert!(tex.preview_owner().ptr_eq(&copy.preview_owner()));
    let mut extra = Vec::with_capacity(4096);
    extra.extend([7, 9, 11]);
    let tiny = Texture::new(1, 3, extra).unwrap();
    assert_eq!(tiny.coverage(), [7, 9, 11]);
    assert_eq!(tiny.coverage.capacity(), 3);
}

#[test]
fn streamed_rgba_preserves_every_word_and_matches_owned_source_and_mips() {
    for (w, h) in [(97, 89), (32, 64), (4096, 1), (1, 4096)] {
        let samples = || (0..w*h).map(|i| {
            let c = (i as u16).wrapping_mul(39_173);
            [!c, c.rotate_left(3), c, if i % 7 == 0 { 0 } else { c.rotate_left(13) }]
        });
        let tex = Texture::colored_from_iter(w, h, samples()).unwrap();
        let clone = tex.clone();
        assert!(Arc::ptr_eq(tex.rgb.as_ref().unwrap(), clone.rgb.as_ref().unwrap()));
        assert_eq!(tex.rgb.as_ref().unwrap().capacity(), (w*h) as usize);
        assert_eq!(tex.coverage.capacity(), (w*h) as usize);
        for (i, [r, g, b, a]) in samples().enumerate() {
            assert_eq!(tex.coverage()[i], a);
            assert_eq!(tex.rgb().unwrap()[i], [r, g, b]);
        }
        let owned = Texture::colored(w, h, samples().collect()).unwrap();
        assert_eq!(tex, owned);
        assert_eq!(tex.source_id(), owned.source_id());
        tex.prepare();
        owned.prepare();
        for level in 0..=12 { assert_eq!(tex.mip(level), owned.mip(level)); }
    }
}

#[test]
fn owned_rgba_handles_block_edges_and_unused_input_capacity() {
    for n in [1, 1023, 1024, 1025, 2047, 2048, 2049, 4095, 4096] {
        let mut pixels = Vec::with_capacity(n + 17);
        pixels.extend((0..n).map(|i| {
            let word = (i as u16).wrapping_mul(30_913);
            [word, !word, word.rotate_right(3), if i % 1024 <= 1 { 0 } else { word }]
        }));
        let reference = Texture::colored_from_iter(n as u32, 1, pixels.iter().copied()).unwrap();
        let owned = Texture::colored(n as u32, 1, pixels).unwrap();
        assert_eq!(owned, reference);
        assert_eq!(owned.source_id(), reference.source_id());
        assert_eq!(owned.coverage.capacity(), n);
        assert_eq!(owned.rgb.as_ref().unwrap().capacity(), n);
    }
}

#[test]
fn wire_format_and_identity_keep_unassociated_transparent_rgb() {
    let mono = r#"{"width":2,"height":1,"coverage":[0,32769]}"#;
    let color = r#"{"width":2,"height":1,"coverage":[0,32769],"rgb":[[1,2,65535],[44,55,66]]}"#;
    let original = Texture::colored_from_iter(2, 1, [[1, 2, 65535, 0], [44, 55, 66, 32769]]).unwrap();
    for (wire, expected) in [
        (mono, Texture::new(2, 1, vec![0, 32769]).unwrap()),
        (color, original.clone()),
    ] {
        let decoded = serde_json::from_str::<Texture>(wire).unwrap();
        assert_eq!(decoded, expected);
        assert_eq!(decoded.source_id(), expected.source_id());
        decoded.prepare();
        assert_eq!(serde_json::to_string(&decoded).unwrap(), wire);
    }
    let changed = Texture::colored_from_iter(2, 1, [[1, 2, 65534, 0], [44, 55, 66, 32769]]).unwrap();
    assert_ne!(changed.source_id(), original.source_id());
    for bad in [
        r#"{"width":1,"height":2,"coverage":[3]}"#,
        r#"{"width":1,"height":1,"coverage":[3],"rgb":[]}"#,
        r#"{"width":1,"height":1,"coverage":[3],"rgb":[[1,2,3],[4,5,6]]}"#,
        r#"{"width":1,"height":1,"coverage":[65536]}"#,
    ] {
        assert!(serde_json::from_str::<Texture>(bad).is_err());
    }
}

#[test]
fn streaming_checks_dimensions_and_both_ends_of_untrusted_streams() {
    assert_eq!(Texture::count(4096, 4096), Some(TEXEL_LIMIT));
    for (w, h) in [(0, 1), (1, 0), (4097, 1), (1, 4097), (u32::MAX, u32::MAX)] {
        let input = std::iter::from_fn(|| -> Option<crate::Color> {
            panic!("invalid dimensions must not read input")
        });
        assert!(Texture::colored_from_iter(w, h, input).is_none());
        assert!(Texture::new(w, h, Vec::new()).is_none());
    }
    for n in 0..=5 {
        let mut raw = (0..n).map(|_| [7; 4]);
        let stream = std::iter::from_fn(|| raw.next());
        assert_eq!(Texture::colored_from_iter(2, 2, stream).is_some(), n == 4);
        assert_eq!(Texture::colored(2, 2, vec![[7; 4]; n]).is_some(), n == 4);
    }
    let mut read = 0;
    let infinite = std::iter::from_fn(|| { read += 1; Some([7; 4]) });
    assert!(Texture::colored_from_iter(2, 2, infinite).is_none());
    assert_eq!(read, 5);
}

#[test]
fn denied_plane_does_not_consume_input_or_publish_a_partial_texture() {
    let wire = r#"{"width":1,"height":1,"coverage":[4],"rgb":[[1,2,3]]}"#;
    let reject = || {
        let input = std::iter::from_fn(|| -> Option<crate::Color> {
            panic!("both planes must be reserved first")
        });
        assert!(Texture::colored_from_iter(1, 1, input).is_none());
        assert!(Texture::colored(1, 1, vec![[1, 2, 3, 4]]).is_none());
        let error = serde_json::from_str::<Texture>(wire).unwrap_err();
        assert!(error.to_string().contains("insufficient texture memory"));
    };
    deny::<u16>(reject);
    deny::<[u16; 3]>(reject);
    deny::<u16>(|| {
        let mut oversized = Vec::with_capacity(256);
        oversized.push(5);
        assert!(Texture::new(1, 1, oversized).is_none());
        // Exact ownership transfer needs no second sample allocation.
        assert!(Texture::new(1, 1, vec![5]).is_some());
    });
    assert_eq!(Texture::colored(1, 1, vec![[1, 2, 3, 4]]).unwrap(),
        serde_json::from_str::<Texture>(wire).unwrap());
}

#[test]
fn denied_response_table_computes_identical_values_including_zero() {
    let response = Response::new(&crate::Curve(vec![[0., 0.2], [0.375, 0.6], [1., 0.9]]));
    let mut cached = response.native();
    deny::<u32>(|| {
        let mut uncached = response.native();
        for word in 0..=u16::MAX {
            assert_eq!(cached(word), uncached(word));
            assert_eq!(response.convert(word), uncached(word));
        }
    });
}

#[test]
fn owned_color_reuses_the_exact_buffer_under_either_reservation_failure() {
    for (w, h) in [(32, 32), (97, 89), (3073, 1), (1, 4096)] {
        let n = (w * h) as usize;
        let pixels = || (0..n).map(|i| {
            let c = (i as u16).wrapping_mul(43_207);
            [c, !c, c ^ 31, if i % 7 == 0 { 0 } else { c.rotate_left(5) }]
        }).collect::<Vec<_>>();
        let reference = Texture::colored_from_iter(w, h, pixels()).unwrap();
        let run = || {
            let v = pixels();
            assert_eq!(v.capacity(), n);
            let base = v.as_ptr().cast::<u16>();
            let t = Texture::colored(w, h, v).unwrap();
            assert_eq!(t.coverage.capacity(), 4 * n);
            assert_eq!(t.rgb().unwrap().as_flattened().as_ptr(), base);
            assert_eq!(t, reference);
            assert_eq!(t.source_id(), reference.source_id());
            let raw = t.view(1.);
            let kept = super::NativePlane::capture(&t, raw).unwrap();
            assert!(!kept.same_coverage(raw));
            assert_eq!(kept.view().data, reference.coverage());
            assert_eq!(kept.view().rgb, reference.rgb());
            assert!(super::NativePlane::capture(&t, reference.view(1.)).is_none());
            assert_eq!(kept.bytes(), n * 8 + 2 * size_of::<usize>() + size_of::<Vec<u16>>());
            let word = serde_json::to_string(&t).unwrap();
            assert_eq!(word, serde_json::to_string(&reference).unwrap());
            for level in 0..=12 { assert_eq!(reference.mip(level), t.mip(level)); }
            drop(t);
            assert_eq!(kept.view().rgb, reference.rgb());
        };
        deny::<u16>(run);
        deny::<[u16; 3]>(run);
        let packed = Texture::packed_input(w, h, pixels(), Vec::new()).unwrap();
        let wire = serde_json::to_string(&packed).unwrap();
        let decoded = serde_json::from_str::<Texture>(&wire).unwrap();
        assert_eq!(decoded, reference);
        let curve = crate::Curve(vec![[0., 0.1], [0.5, 0.77], [1., 0.9]]);
        let a = packed.with_profile(&curve, false).unwrap();
        let b = reference.with_profile(&curve, false).unwrap();
        for level in 0..=12 { assert_eq!(a.mip(level), b.mip(level)); }
        assert_eq!(a.view(1.).data, b.view(1.).data);
        assert_eq!(serde_json::to_string(&a).unwrap(), wire);
    }
}

#[test]
fn refusing_a_very_oversized_rgba_owner_never_pins_its_slack() {
    let mut pixels = Vec::with_capacity(65536);
    pixels.resize(1024, [57, 314, 41, 0]);
    deny::<[u16; 3]>(|| assert!(Texture::colored(32, 32, pixels).is_none()));
}
