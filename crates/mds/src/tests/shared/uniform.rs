//! A file small on disk can still require extensive verification. Exercise
//! entire 8K and 16K surfaces with independent, constant RGBA16 cells.
use super::*;
use mousedraw_canvas::{Color, PIXELS, Tile};
use std::{sync::Arc, time::Instant};

mod limits;

fn tint(i: u16) -> Color {
    [i, i.wrapping_mul(5913), !i, if i.is_multiple_of(7) { 0 } else { 17 + i }]
}

fn create(path: &Path, n: u32, ctx: &Context) {
    let mut d = Document::new(n * 128, n * 128, Depth::Sixteen).unwrap();
    let mut page = vec![[0; 4]; PIXELS];
    for y in 0..n {
        for x in 0..n {
            page.fill(tint((y * n + x) as u16));
            d.active_mut().pixels.set([x, y], Some(Arc::new(Tile::compact_samples(&page, true).unwrap())));
        }
    }
    let saved = checkpoint(path, &d, None, 1, ctx).unwrap();
    assert_eq!(saved.stats.encoded_tiles as usize, (n * n) as usize);
}

fn verify(d: &Document, n: u32, edit: Option<Color>) {
    let plane = d.current_plane();
    assert_eq!(plane.len(), (n * n) as usize);
    for y in 0..n {
        for x in 0..n {
            let t = plane.tile([x, y]).unwrap();
            let expected = tint((y * n + x) as u16);
            if let Some(ink) = edit && x == 0 && y == 0 {
                let pixels = t.read_pixels();
                assert_eq!(pixels[0], ink);
                assert!(pixels[1..].iter().all(|&p| p == expected));
            } else {
                assert_eq!(t.packed_solid(), Some(expected));
                assert!(t.contiguous_pixels().is_none());
            }
        }
    }
}

#[test]
#[ignore = "all 4096 and 16384 distinct solid pages through the editor, version reader and COW"]
fn entire_verified_uniform_grid() {
    let dir = tempdir().unwrap();
    let ctx = Context::standalone();
    let mut ok = 0;
    for (edge, cap, control) in [(8192, 128usize, 256usize), (16384, 512, 768)] {
        let n = edge / 128;
        let path = dir.path().join(format!("atlas-{edge}.mds"));
        let start = Instant::now();
        create(&path, n, &ctx);
        let encode_us = start.elapsed().as_micros();
        let len = fs::metadata(&path).unwrap().len();
        let original = fs::read(&path).unwrap();
        assert_eq!(load_with_limit(&path, cap << 20, &ctx).err().as_deref(), Some(BUDGET));
        assert_eq!(load_for_placement(&path, cap << 20, &ctx).err().as_deref(), Some(BUDGET));
        assert_eq!(load_for_editing(&path, (cap - 1) << 20, &ctx).err().as_deref(), Some(BUDGET));
        for limit in [control, cap] {
            let budget = limit << 20;
            let at = Instant::now();
            let read = load_for_editing(&path, budget, &ctx);
            let decode_us = at.elapsed().as_micros();
            println!("uniform_grid {edge} {limit} {len} {encode_us} {decode_us} {}", u8::from(read.is_ok()));
            match read {
                Ok((d, _)) => {
                    verify(&d, n, None);
                    let cost = editable_postload_charge(&d, budget, &ctx).unwrap();
                    assert!(cost < budget);
                    ok += 1;
                }
                Err(e) => { assert_eq!(e, BUDGET); assert_eq!(limit, cap); }
            }
            assert!(fs::read(&path).unwrap() == original);
        }
        if let Ok((mut d, stamp)) = load_for_editing(&path, cap << 20, &ctx) {
            let previous = d.current_plane().clone();
            d.active_mut().pixels.row_mut(0, 0, edge)[0] = HIDDEN;
            let change = checkpoint(&path, &d, Some(&stamp), 2, &ctx).unwrap();
            assert_eq!(change.stats.encoded_tiles, 1);
            assert_eq!(previous.pixel(0, 0), tint(0));
            let (again, _) = load_for_editing(&path, cap << 20, &ctx).unwrap();
            verify(&again, n, Some(HIDDEN));
            verify(&load_version_for_editing(&path, 1, cap << 20, &ctx).unwrap(), n, None);
            assert_eq!(load_version_with_limit(&path, 1, cap << 20, &ctx).err().as_deref(), Some(BUDGET));
        }
    }
    assert_eq!(ok, 4);
}
