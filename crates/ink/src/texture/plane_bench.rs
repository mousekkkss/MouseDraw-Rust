//! Run one mode and size per test process for independent Linux RSS high-water marks.
use super::Texture;
use std::{hint::black_box, time::Instant};

// On revisions before the streaming constructor, resolve the same call to
// the original Vec-based input. The owned mode always uses that public API.
trait OwnedInput {
    fn colored_from_iter(w: u32, h: u32, input: impl Iterator<Item = crate::Color>) -> Option<Texture> {
        Texture::colored(w, h, input.collect())
    }
}
impl OwnedInput for Texture {}

fn pixel(i: u32) -> crate::Color {
    let v = i.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
    [v as u16, (v >> 7) as u16, (v >> 16) as u16, (v >> 3) as u16]
}

fn memory_kib() -> [Option<u64>; 2] {
    let status = std::fs::read_to_string("/proc/self/status").unwrap_or_default();
    ["VmRSS:", "VmHWM:"].map(|name| {
        let mut fields = status.lines().find_map(|l| l.strip_prefix(name))?.split_whitespace();
        let n = fields.next()?.parse().ok()?;
        (fields.next()? == "kB").then_some(n)
    })
}

#[test]
#[ignore = "synthetic texture source ingest, use a fresh process per case for peak RSS"]
fn texture_plane_ingest() {
    let size = std::env::var("MD_TEXTURE_EDGE").ok().map(|v| v.parse::<u32>().unwrap());
    let kind = std::env::var("MD_TEXTURE_KIND").ok();
    let mut cases = 0;
    for edge in [256, 1024, 2048, 4096] {
        if size.is_some_and(|v| v != edge) { continue; }
        for mode in ["mono", "owned", "color"] {
            if kind.as_deref().is_some_and(|v| v != mode) { continue; }
            cases += 1;
            let count = edge * edge;
            let [before, _] = memory_kib();
            let start = Instant::now();
            let input = (0..black_box(count)).map(pixel);
            let texture = black_box(match mode {
                "mono" => Texture::new(edge, edge, input.map(|p| p[3]).collect()),
                "owned" => <Texture as OwnedInput>::colored_from_iter(edge, edge, input),
                _ => Texture::colored_from_iter(edge, edge, input),
            }.unwrap());
            let us = start.elapsed().as_micros();
            let [after, peak] = memory_kib();
            assert_eq!(texture.coverage().len(), count as usize);
            assert_eq!(texture.rgb().map(|v| v.len()), (mode != "mono").then_some(count as usize));
            for (i, &alpha) in texture.coverage().iter().enumerate() {
                let [r, g, b, a] = pixel(i as u32);
                assert_eq!(a, alpha);
                if let Some(rgb) = texture.rgb() { assert_eq!([r, g, b], rgb[i]); }
            }
            eprintln!("plane_ingest kind={mode} edge={edge} us={us} before_kib={before:?} after_kib={after:?} peak_kib={peak:?}");
        }
    }
    assert_ne!(cases, 0, "invalid MD_TEXTURE_EDGE or MD_TEXTURE_KIND");
}
