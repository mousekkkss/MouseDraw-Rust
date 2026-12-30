use super::*;
use std::io::Cursor;
#[path = "fixture.rs"]
mod fixture;
use fixture::dng;
const BUDGET_BYTES: usize = 96 << 20;

#[test]
fn rotation_and_reflection_write_in_display_order_and_keep_linear_shadow_detail() {
    let ctx = Context::standalone();
    let samples: Vec<f32> = (1..=6)
        .flat_map(|v| [v as f32 * 0.00001, 0.25, 1.4])
        .collect();
    let cases = [
        [1, 2, 3, 4, 5, 6],
        [3, 2, 1, 6, 5, 4],
        [6, 5, 4, 3, 2, 1],
        [4, 5, 6, 1, 2, 3],
        [1, 4, 2, 5, 3, 6],
        [4, 1, 5, 2, 6, 3],
        [6, 3, 5, 2, 4, 1],
        [3, 6, 2, 5, 1, 4],
    ];
    for (case, order) in cases.iter().enumerate() {
        let w = if case < 4 { 3 } else { 2 };
        let pixels = convert(&samples, [3, 2], case as u8 + 1, -100, BUDGET_BYTES, &ctx).unwrap();
        for (j, i) in order.iter().enumerate() {
            let p = pixels.pixel(j as u32 % w, j as u32 / w);
            assert_eq!(p[0], channel(*i as f32 * 0.00001, 0.5));
            assert_eq!(p[1], channel(0.25, 0.5));
            assert_eq!(p[2], channel(1.4, 0.5));
            assert!(p[2] < 65535 && p[2] > p[1]);
            assert_eq!(p[3], 65535);
        }
    }
    assert!(convert(&[f32::NAN; 3], [1, 1], 1, 0, BUDGET_BYTES, &ctx).is_err());
    assert!(convert(&samples, [3, 2], 1, 0, 1, &ctx).is_err());
}

#[test]
fn generated_dng_opens_from_signature_survives_mds_and_can_be_developed_again() {
    let ctx = Context::standalone();
    let bytes = dng(6);
    assert_eq!(detected_extension(&bytes), Some("dng"));
    let imported = crate::from_bytes(&bytes, BUDGET_BYTES, &ctx).unwrap();
    let data = mousedraw_mds::encode(&imported.doc, 8, &ctx).unwrap();
    let d = mousedraw_mds::decode_with_limit(&data, BUDGET_BYTES, &ctx).unwrap();
    assert_eq!(d.dimensions(), [80, 128]);
    assert_eq!(d.depth, Depth::Sixteen);
    assert_eq!(d.assets[ORIGINAL_KEY].as_ref(), bytes.as_slice());
    let info = report(d.active_layer()).unwrap();
    assert!(info.bayer && info.embedded);
    assert_eq!(info.orientation, 6);
    let left = d.active_layer().pixels.pixel(27, 14);
    let right = d.active_layer().pixels.pixel(27, 100);
    assert!(left[1] < right[1] && left[1] > 0 && right[1] < 65535);
    assert!((20..70).any(|x| d.active_layer().pixels.pixel(x, 21)[0] % 257 != 0));
    let encoded = serde_json::to_string(&info).unwrap();
    assert!(!encoded.contains("serial") && !encoded.contains("gps"));
    let source = Source::for_layer(&d, d.active_layer()).unwrap();
    let hist = source.histogram(BUDGET_BYTES, &ctx).unwrap();
    assert_eq!(hist.total, 128 * 80);
    assert!(hist.channels);
    assert_eq!(hist.clipped, [0, 0]);
    assert_eq!(
        hist.counts.map(|b| b.into_iter().sum::<u32>()),
        [2560, 5120, 2560, 10240]
    );
    assert_eq!(hist.counts[3].iter().take(64).sum::<u32>(), 5120);
    let replay = source.decode(info.recipe, BUDGET_BYTES, &ctx).unwrap();
    for y in 0..128 {
        for x in 0..80 {
            assert_eq!(
                d.active_layer().pixels.pixel(x, y),
                replay.pixels.pixel(x, y)
            );
        }
    }
    let dark = source
        .decode(
            Recipe {
                compensation: -100,
                demosaic: Method::Bilinear,
                ..info.recipe
            },
            BUDGET_BYTES,
            &ctx,
        )
        .unwrap();
    assert!(dark.pixels.pixel(27, 100)[1] < right[1]);
    let mut changed = d.clone();
    changed.assets.insert(ORIGINAL_KEY.into(), dng(1).into());
    let bad = Source::for_layer(&changed, changed.active_layer()).unwrap();
    assert!(matches!(bad.decode(info.recipe,BUDGET_BYTES,&ctx),Err(e) if e==SOURCE));
}

#[test]
fn reject_torn_sensors_and_ambiguous_or_oversized_inputs() {
    let ctx = Context::standalone();
    let mut bytes = dng(1);
    let tag = bytes[..8].try_into().unwrap();
    assert!(sniff(&mut Cursor::new(&bytes), tag).unwrap());
    assert!(extension("nEf") && !extension("tiff") && !extension("dng.exe"));
    assert!(crate::from_bytes(&bytes, 1 << 20, &ctx).is_err());
    bytes.truncate(3000);
    assert!(crate::from_bytes(&bytes, BUDGET_BYTES, &ctx).is_err());
    assert!(dimensions([16384, 16384]).is_err());
    assert!(dimensions([64000, 1]).is_err());
    assert!(
        Recipe {
            compensation: 501,
            ..Default::default()
        }
        .check()
        .is_err()
    );
    let mut plain = vec![0u8; 300];
    plain[..8].copy_from_slice(&tag);
    plain[8] = 1;
    plain[10..12].copy_from_slice(&271u16.to_le_bytes());
    plain[12] = 2;
    plain[14] = 4;
    plain[18..22].copy_from_slice(b"RAW\0");
    let mut r = Cursor::new(&plain);
    assert!(!sniff(&mut r, tag).unwrap());
    assert_eq!(r.position(), 0);
}
