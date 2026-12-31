use super::*;

#[test]
#[ignore = "bounded synthetic archive throughput"]
fn timed_archive_roundtrip() {
    use std::{hash::{DefaultHasher,Hash,Hasher},time::Instant};
    let digest=|doc:&Document| {
        let mut h=DefaultHasher::new();
        for l in &doc.layers {
            for plane in std::iter::once(&l.pixels).chain(l.mask.iter()) {
                for (key,p) in plane.iter() {
                    key.hash(&mut h);
                    p.read_pixels().as_ref().hash(&mut h);
                }
            }
        }
        h.finish()
    };
    const CAP: usize = 192 << 20;
    let ctx = Context::standalone();
    for profile in 0..3 {
        let mut doc = Document::new(8192, 8192, Depth::Sixteen).unwrap();
        let mut rng = 61937231_u32;
        for k in 0..128_u32 {
            if k != 0 { doc.layers.push(Layer::empty(k as u64 + 1, "Sheet")); }
            let layer = doc.layers.last_mut().unwrap();
            if k % 4 == 1 { layer.mask = Some(Tiles::default()); }
            for x in 0..4 {
                let values = (0..PIXELS).map(|i| {
                    let mut next = || {
                        rng = rng.wrapping_mul(1664525).wrapping_add(1013904223);
                        (rng >> 16) as u16
                    };
                    match profile {
                        0 => [next(), next(), next(), next()],
                        1 if x % 2 == 0 => [1234, 4620, 113, next()],
                        1 => [next(), next(), next(), next()].map(|c| (c >> 8) * 257),
                        _ => [k as u16 * 181, x * 217, (i % 128) as u16, (i / 1792) as u16],
                    }
                }).collect();
                let tile = Tile::from_pixels(values).unwrap();
                let key = [u32::from(x), k % 64];
                let packed = tile.compact_for_memory().unwrap_or(tile);
                layer.pixels.set(key, Some(Arc::new(packed)));
                if let Some(mask) = layer.mask.as_mut() {
                    let coverage = Tile::from_pixels(vec![[0, 0, 0, (k * 4 + u32::from(x)) as u16]; PIXELS]).unwrap();
                    mask.set(key, Some(Arc::new(coverage.compact_rows().unwrap())));
                }
            }
        }
        let expected=digest(&doc);
        let dir = tempdir().unwrap();
        let spool = Spool::new(dir.path(), 256 << 20).unwrap();
        let now = Instant::now();
        let a = spool.freeze_history(&doc, None, CAP, &ctx).unwrap();
        let write = now.elapsed().as_micros();
        let now = Instant::now();
        let b = spool.freeze_history(&doc, Some(&a), CAP, &ctx).unwrap();
        let reuse = now.elapsed().as_micros();
        drop(doc);
        let now = Instant::now();
        let first = a.thaw_with_limit(&ctx, CAP).unwrap();
        let cold = now.elapsed().as_micros();
        let now = Instant::now();
        let next = b.thaw_with_limit(&ctx, CAP).unwrap();
        let live = now.elapsed().as_micros();
        for (l, r) in first.layers.iter().zip(&next.layers) {
            for (key, p) in l.pixels.iter() {
                assert!(Arc::ptr_eq(p, r.pixels.tile(key).unwrap()));
            }
            if let Some(mask) = &l.mask {
                for (key, p) in mask.iter() {
                    assert!(Arc::ptr_eq(p, r.mask.as_ref().unwrap().tile(key).unwrap()));
                }
            }
        }
        assert_eq!(expected,digest(&first));
        assert_eq!(expected,digest(&next));
        assert_eq!(a.page_count(), 640);
        assert_eq!(a.disk_bytes(), b.disk_bytes());
        assert_eq!(a.restore_bytes(), b.restore_bytes());
        println!("scratch_io {profile} {} {} {write} {reuse} {cold} {live} {expected}", a.disk_bytes(), a.restore_bytes());
    }
}
