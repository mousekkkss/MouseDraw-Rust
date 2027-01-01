//! Copy this probe unchanged to the comparison revision. Only the public
//! history API participates in the timings. All pages are synthetic.
use super::*;
use std::time::Instant;

const CASES: [&str; 10] = [
    "alpha", "fixed", "glaze", "hidden", "smooth", "rows", "tint", "rgba8", "rgb16", "noise",
];

fn document(case: &str) -> Document {
    let mut doc = Document::new(1024, 512, Depth::Sixteen).unwrap();
    let mut seed = 391557u32;
    let mut next = || {
        seed ^= seed << 13;
        seed ^= seed >> 17;
        seed ^= seed << 5;
        seed as u16
    };
    for n in 0..128usize {
        if n != 0 && n % 32 == 0 {
            doc.layers.push(Layer::empty(1 + (n / 32) as u64, "Plane"));
        }
        let lane = n % 3;
        let base = (n as u16).wrapping_mul(877);
        let samples: Vec<_> = (0..PIXELS).map(|i| {
            let [r, g, b, a] = [0; 4].map(|_| next());
            let x = (i % 128) as u16;
            let y = (i / 128) as u16;
            let mut p = [8191, 4309, 9781, a];
            p[lane] = r;
            match case {
                "alpha" => { if i % 53 == 0 { p[3] = 0; } p }
                "fixed" => {
                    p[(lane + 1) % 3] = g;
                    p[3] = if n % 2 == 0 { 0 } else { 62279 };
                    p
                }
                "glaze" | "hidden" => {
                    if case == "hidden" && i == PIXELS - 1 { p[3] = 0; p }
                    else if i % 11 == 0 { [0; 4] }
                    else { p[3] |= 1; p }
                }
                "smooth" => [37, 403, base.wrapping_add(x * 9 + y * 3), x * 31 + y * 17],
                "rows" => [37, base, x * 51, x * 17],
                "tint" => [37, 403, 813, a],
                "rgba8" => [r, g, b, a].map(|v| (v & 255) * 257),
                "rgb16" => [r, g, b, 65535],
                "noise" => [r, g, b, a],
                _ => unreachable!(),
            }
        }).collect();
        let tile = if let Some(packed) = Tile::compact_samples(&samples, true) {
            assert!(packed.matches_pixels(&samples));
            packed
        } else {
            Tile::from_pixels(samples).unwrap()
        };
        doc.layers.last_mut().unwrap().pixels.set(
            [(n % 8) as u32, (n / 8 % 4) as u32], Some(Arc::new(tile)),
        );
    }
    doc.validate().unwrap();
    doc
}

fn digest(doc: &Document) -> blake3::Hash {
    let mut hash = blake3::Hasher::new();
    for layer in &doc.layers {
        hash.update(&layer.id.to_le_bytes());
        for (key, page) in layer.pixels.iter() {
            hash.update(bytemuck::bytes_of(&key));
            hash.update(bytemuck::cast_slice(page.read_pixels().as_ref()));
        }
    }
    hash.finalize()
}

#[test]
#[ignore = "synthetic four-layer history under compact and spare disk quotas"]
fn pair_frame_roundtrip() {
    let ctx = Context::standalone();
    for case in CASES {
        for (policy, quota) in [("compact", 64u64 << 20), ("spare", 4096u64 << 20)] {
            let doc = document(case);
            let expected = digest(&doc);
            let charge = Spool::restore_charge(&doc);
            let dir = tempdir().unwrap();
            let disk = Spool::new(dir.path(), quota).unwrap();
            let at = Instant::now();
            let first = disk.freeze_history(&doc, None, charge, &ctx).unwrap();
            let write = at.elapsed().as_micros();
            let at = Instant::now();
            let second = disk.freeze_history(&doc, Some(&first), charge, &ctx).unwrap();
            let reuse = at.elapsed().as_micros();
            assert_eq!(second.page_count(), 128);
            assert_eq!(second.restore_bytes(), charge);
            assert_eq!(first.disk_bytes(), second.disk_bytes());
            assert_eq!(disk.used_bytes(), first.disk_bytes());
            let at = Instant::now();
            let live = second.history_read(&doc).thaw_with_limit(&ctx, 0).unwrap();
            let verify = at.elapsed().as_micros();
            assert_eq!(digest(&live), expected);
            drop((live, doc, first));
            assert!(second.thaw_with_limit(&ctx, charge - 1).is_err());
            let at = Instant::now();
            let loaded = second.thaw_with_limit(&ctx, charge).unwrap();
            let cold = at.elapsed().as_micros();
            assert_eq!(digest(&loaded), expected);
            assert!(Spool::restore_charge(&loaded) <= charge);
            let bytes = second.disk_bytes();
            drop((loaded, second));
            assert_eq!(disk.used_bytes(), 0);
            println!("pair_frame {policy} {case} {bytes} {charge} {expected} {write} {reuse} {verify} {cold}");
        }
    }
}
