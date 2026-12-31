//! Measure temporary memory separately from re-import in fresh processes.
use super::*;
use mousedraw_canvas::tiles::{SIDE, Tile};
use std::{io::Cursor, sync::Arc, time::Instant};

fn peak() -> usize {
    std::fs::read_to_string("/proc/self/status").ok()
        .and_then(|s| s.lines().find(|s| s.starts_with("VmHWM:"))
            .and_then(|line| line.split_whitespace().nth(1)?.parse().ok())).unwrap_or_default()
}
fn resident(doc: &Document) -> usize {
    let layer = doc.active_layer();
    std::iter::once(&layer.pixels).chain(layer.mask.iter())
        .flat_map(|p| p.iter()).map(|(_, t)| t.buffer_bytes()).sum()
}
fn sample(x: usize, y: usize, kind: &str) -> Color {
    let i = (y * 4096 + x) as u32;
    let s = i.wrapping_add(117).wrapping_mul(2654435769).rotate_left(13)
        .wrapping_mul(2462630053);
    match kind {
        "mono" => [12899, 32285, 257, s as u16],
        "sparse" | "rgba" => [0,8,16,24].map(|n| ((s >> n) as u8 as u16) * 257),
        "mask" => [0, 0, 0, s as u16],
        _ => unreachable!(),
    }
}
fn plane(kind: &str, cols: usize, rows: usize) -> Tiles {
    let mut plane = Tiles::default();
    for y in 0..rows {
        for x in 0..cols {
            if kind == "sparse" && (x + y * 7) % 15 != 1 { continue; }
            let data: Vec<_> = (0..SIDE*SIDE).map(|p|
                sample(x * SIDE + p % SIDE, y * SIDE + p / SIDE, kind)).collect();
            let packed = Tile::compact_samples(&data, true).unwrap();
            plane.set([x as u32,y as u32], Some(Arc::new(packed)));
        }
    }
    plane
}
pub(super) fn document(kind:&str) -> Document {
    let (cols, rows) = if kind == "sparse" { (32,16) } else { (16, 12) };
    let depth = if kind == "mono" { Depth::Sixteen } else { Depth::Eight };
    let mut d = Document::new((cols*SIDE) as u32,(rows*SIDE) as u32,depth).unwrap();
    d.paper = None;
    let l = d.active_mut();
    l.pixels = plane(kind,cols,rows);
    if kind == "mono" {
        l.mask = Some(plane("mask",cols,rows));
        l.mask_enabled = true;
        l.mask_density = 39139;
        l.mask_default = 14321;
    }
    d
}

#[test]
#[ignore = "manual lossless export pressure"]
fn round_trip_cold_layers() {
    let kind = std::env::var("MD_EXPORT_CASE").unwrap_or("mono".into());
    let d = document(&kind);
    let ctx = Context::standalone();
    let before = resident(&d);
    let start = Instant::now();
    let mut writer = Cursor::new(Vec::new());
    let warnings = crate::write_ora(&mut writer,&d,64<<20,&ctx).unwrap();
    assert!(warnings.is_empty(),"{warnings:?}");
    let us = start.elapsed().as_micros();
    let after = resident(&d);
    let hwm = peak();
    let bytes = writer.into_inner();
    let started = Instant::now();
    let copy = crate::from_bytes(&bytes,384<<20,&ctx).unwrap();
    let read_us = started.elapsed().as_micros();
    assert!(copy.warnings.is_empty(),"{:?}",copy.warnings);
    assert_eq!(copy.doc.depth, d.depth);
    let l = d.active_layer();
    let r = copy.doc.active_layer();
    assert_eq!(l.mask.is_some(),r.mask.is_some());
    let mut hash = Sha256::new();
    for (p,q) in std::iter::once((&l.pixels,&r.pixels)).chain(l.mask.iter().zip(&r.mask)) {
        assert_eq!(p.len(),q.len());
        for (key,page) in p.iter() {
            let recovered = q.tile(key).unwrap().read_pixels();
            assert!(page.read_pixels() == recovered, "{key:?}");
            for c in recovered.as_ref() { for v in c { hash.update(v.to_le_bytes()); } }
        }
    }
    if kind == "mono" {
        assert_eq!(r.mask_density,l.mask_density);
        assert_eq!(r.mask_default,l.mask_default);
    }
    println!("cold_export {kind} {us} {before} {after} {hwm} {} {read_us} {:x}",bytes.len(),hash.finalize());
    if std::env::var_os("MD_MUST_STAY_COLD").is_some() { assert_eq!(before,after); }
}
