//! Deterministic allocation failures only in this thread's transfer and
//! cover buffers. Other tests, the allocator and the file format are untouched.
use super::*;
use std::cell::RefCell;
mod stream;
pub(crate) mod verification;

thread_local! {
    static WINDOW: RefCell<Option<(usize, Vec<usize>)>> = const { RefCell::new(None) };
}

pub(crate) fn request(size: usize) -> usize {
    WINDOW.with(|window| {
        let mut window = window.borrow_mut();
        let Some((limit, attempts)) = window.as_mut() else { return size; };
        attempts.push(size);
        // Exercise the same try_reserve_exact error branch, without
        // actually consuming memory or relying on an OS overcommit policy.
        if size > *limit { usize::MAX } else { size }
    })
}

pub(crate) fn limited<T>(limit: usize, run: impl FnOnce() -> T) -> (T, Vec<usize>) {
    struct Reset;
    impl Drop for Reset {
        fn drop(&mut self) { WINDOW.with(|w| { w.take(); }); }
    }
    WINDOW.with(|w| assert!(w.replace(Some((limit, Vec::new()))).is_none()));
    let _reset = Reset;
    let result = run();
    let (_, attempts) = WINDOW.with(RefCell::take).unwrap();
    (result, attempts)
}

#[test]
fn rejected_transfer_preserves_both_slots_and_a_small_window_reopens_the_complete_edit() {
    let dir = tempdir().unwrap();
    let path = dir.path().join("transfer.mds");
    let ctx = Context::standalone();
    let original = scene();
    let first = checkpoint(&path, &original, None, 1, &ctx).unwrap().stamp;
    // A newer checksummed slot past EOF would normally be invalidated
    // before an append. Refusing all windows must not even touch this slot.
    let next = checkpoint(&path, &original, Some(&first), 2, &ctx).unwrap().stamp;
    OpenOptions::new().write(true).open(&path).unwrap().set_len(first.len()).unwrap();
    let base = stamp(&path).unwrap();
    assert_eq!(base.incomplete_newer(), Some(next.head.version));
    let before = fs::read(&path).unwrap();
    let mut edited = original.clone();
    let mut seed = 8437u32;
    let data: Arc<[u8]> = (0..block::PART + 17013).map(|_| {
        seed ^= seed << 13;
        seed ^= seed >> 17;
        seed ^= seed << 5;
        seed as u8
    }).collect();
    edited.assets.insert("new".into(), data);
    edited.active_mut().pixels.row_mut(0, 0, 257)[0] = [123, 431, 799, 0];
    let save = || checkpoint(&path, &edited, Some(&base), 3, &ctx);
    let windows = [block::PART, 256 << 10, 64 << 10, 16 << 10];
    let (failure, attempts) = limited((16 << 10) - 1, save);
    assert_eq!(attempts, windows);
    assert_eq!(failure.err().unwrap(), write::LOW_MEMORY);
    assert_eq!(fs::read(&path).unwrap(), before);
    assert_eq!(stamp(&path).unwrap(), base);
    assert_same(&original, &load(&path, &ctx).unwrap().0);
    let (saved, attempts) = limited(16 << 10, save);
    let saved = saved.unwrap();
    assert_eq!(attempts, windows);
    assert!(saved.stamp.len() - base.len() > block::PART as u64);
    let (loaded, stamp) = load(&path, &ctx).unwrap();
    assert_eq!(stamp, saved.stamp);
    assert_eq!((stamp.generation, stamp.revision), (2, 3));
    assert_eq!(stamp.incomplete_newer(), None);
    assert_same(&edited, &loaded);
    assert_same(&original, &load_version(&path, 1, &ctx).unwrap());
}

#[test]
fn exact_save_and_cover_limits_preserve_pixels_on_both_png_fallbacks() {
    let dir = tempdir().unwrap();
    let path = dir.path().join("cover.mds");
    let ctx = Context::standalone();
    let original = Document::new(384, 384, Depth::Sixteen).unwrap();
    let base = checkpoint(&path, &original, None, 1, &ctx).unwrap().stamp;
    let before = fs::read(&path).unwrap();
    let mut edited = original.clone();
    edited.paper = None;
    for y in 0..384 {
        edited.active_mut().pixels.row_mut(y, y, 384)[0] = [563, 517, 65135, (y * 87) as u16];
    }
    let budget = save_reservation(&edited, Some(&base));
    assert_eq!(budget, 16 << 20);
    let save = |limit| save_with_limit(&path, &edited, Some(&base), 2, limit, &ctx);
    let source = 384 * 384 * 4;
    let single = source + 384 * 6 + 63;
    let output = source + 32 * 1024;
    let probe = 2 * source + 128 * 1024;
    let (err, requests) = limited(single, || save(budget - 1));
    assert!(err.err().unwrap().contains("内存额度"));
    assert!(requests.is_empty());
    // The renderer must still decline the original output allocation.
    // Only a staging writer may recover, with a fully verified raw block.
    let (err, requests) = limited(single - 1, || thumbnail::render(&edited, &ctx));
    assert_eq!(err.err().unwrap(), write::LOW_MEMORY);
    assert_eq!(requests, [single]);
    // Reject every transfer window after a successful streaming capture.
    // Neither original slot nor the document body may have been touched.
    let (err, requests) = limited((16 << 10) - 1, || save(budget));
    assert_eq!(err.err().unwrap(), write::LOW_MEMORY);
    assert_eq!(requests[0], single);
    assert!(requests[1] > single);
    assert_eq!(&requests[2..], &[256 << 10, 64 << 10, 16 << 10]);
    assert_eq!(before, fs::read(&path).unwrap());
    assert_eq!(base, stamp(&path).unwrap());
    assert_same(&original, &load(&path, &ctx).unwrap().0);

    let normal = thumbnail::render(&edited, &ctx).unwrap().unwrap();
    let (bounded, requests) = limited(output, || thumbnail::render(&edited, &ctx));
    assert_eq!(requests, [single, output, probe]);
    let bounded = bounded.unwrap().unwrap();
    assert_eq!(bounded.len(), single);
    let rgba = |png: &[u8]| image::load_from_memory(png).unwrap().to_rgba8();
    assert_eq!(rgba(&bounded), rgba(&normal));
    for limit in [single - 1, 16 << 10] {
        let copy = dir.path().join(format!("stream-{limit}.mds"));
        let prior = checkpoint(&copy, &original, None, 1, &ctx).unwrap().stamp;
        let (streamed, requests) = limited(limit, ||
            save_with_limit(&copy, &edited, Some(&prior), 2, budget, &ctx));
        let streamed = streamed.unwrap();
        assert_eq!(requests[0], single);
        assert!(!requests.contains(&output) && !requests.contains(&probe));
        assert_eq!(requests.last().copied(), Some(limit.min(256 << 10)));
        assert_eq!(preview(&copy).unwrap(), bounded);
        let (reopened, current) = load(&copy, &ctx).unwrap();
        assert_eq!(current, streamed.stamp);
        assert_eq!(current.generation, 2);
        assert_same(&edited, &reopened);
        assert_same(&original, &load_version(&copy, 1, &ctx).unwrap());
    }
    let (saved, requests) = limited(single, || save(budget));
    let saved = saved.unwrap();
    // The output request failed. No IDAT probe is needed, and the
    // appended stored PNG alone already exceeds the transfer window.
    assert_eq!(&requests[..2], &[single, output]);
    assert!(!requests.contains(&probe));
    assert_eq!(requests.last(), Some(&(256 << 10)));
    assert_eq!(preview(&path).unwrap(), bounded);
    let (reopened, stamp) = load(&path, &ctx).unwrap();
    assert_eq!(stamp, saved.stamp);
    assert_eq!(stamp.generation, 2);
    assert_same(&edited, &reopened);
    assert_same(&original, &load_version(&path, 1, &ctx).unwrap());
}
