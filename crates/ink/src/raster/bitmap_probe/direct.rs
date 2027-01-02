//! Production direct rows versus their previous single-sample path. Keep
//! the component timing inputs in the parent module unchanged.
use super::*;
use crate::{Stroke, Surface, raster::Raster, symmetry::Projection};

mod boundary;

const W: usize = 157;
const H: usize = 17;

#[derive(Clone)]
struct Sheet {
    base: Vec<Color>,
    now: Vec<Color>,
    tile: usize,
    packets: std::cell::Cell<usize>,
}

impl Sheet {
    fn new(fine: bool, tile: usize) -> Self {
        let base: Vec<_> = (0..W * H).map(|i| {
            let w = (i as u16).wrapping_mul(42773);
            let a = [0, 1, 32767, 65534, 65535, !w][i % 6];
            let rgba = [w, !w, w.rotate_left(3), a];
            if fine { rgba } else { rgba.map(|v| (v >> 8) * 257) }
        }).collect();
        Self { now: base.clone(), base, tile, packets: std::cell::Cell::new(0) }
    }

    fn range(&self, x: u32, y: u32) -> std::ops::Range<usize> {
        let start = y as usize * W;
        let end = ((x as usize / self.tile + 1) * self.tile).min(W);
        start + x as usize..start + end
    }
}

impl Surface for Sheet {
    fn size(&self) -> [u32; 2] { [W as u32, H as u32] }
    fn has_baseline(&self) -> bool { true }
    fn immutable_pickup(&self) -> bool { true }
    fn unmasked_layer(&self) -> bool { true }
    fn row(&self, x: u32, y: u32) -> &[Color] { &self.now[self.range(x, y)] }
    fn row_mut(&mut self, x: u32, y: u32) -> &mut [Color] {
        let r = self.range(x, y);
        &mut self.now[r]
    }
    fn baseline_row(&self, x: u32, y: u32) -> Option<&[Color]> {
        Some(&self.base[self.range(x, y)])
    }
    fn coated_span(&self, x: u32, y: u32) -> Option<usize> {
        self.packets.set(self.packets.get() + 1);
        Some(self.range(x, y).len())
    }
}

fn centered(color: bool, fine: bool, size: u32) -> (Brush, Dab) {
    let (brush, mut dab) = fixture(color, fine, size);
    dab.x = 78.375;
    dab.y = 8.625;
    dab.radius = size as f32 * 0.5;
    (brush, dab)
}

fn compare_rows(b: &Brush, dabs: &[Dab], tile: usize) -> (Sheet, usize) {
    let mut reference = Sheet::new(b.contact == Contact::Fine, tile);
    let mut output = reference.clone();
    let mut old = Raster::default();
    let mut new = Raster::default();
    let mut taps = 0;
    for &dab in dabs {
        let mark = || Projection {
            mark: Mark::fixed(dab, 4004), prior: None, arm: Arm::Original,
            index: 0, overlaps: 0, all: &[], crop: None,
        };
        QUAD_TAPS.set(0);
        SINGLE_TAPS.set(true);
        old.draw(&mut reference, Tool::Brush, b, mark());
        SINGLE_TAPS.set(false);
        assert_eq!(QUAD_TAPS.get(), 0);
        new.draw(&mut output, Tool::Brush, b, mark());
        taps += QUAD_TAPS.get();
        check(&reference.now, &output.now);
    }
    assert_eq!(output.packets.get(), 0);
    (output, taps)
}

#[test]
fn full_quads_stay_inside_density_blocks_and_visible_rows() {
    for fine in [false, true] {
        for color in [false, true] {
            for size in [2048, 4096] {
                let (b, d) = centered(color, fine, size);
                for tile in [23, 24, 25, 26, 27, 31, 32, 59, W] {
                    let (sheet, taps) = compare_rows(&b, &[d], tile);
                    let mut expected = 0;
                    for first in (0..W).step_by(tile) {
                        let mut x = first;
                        let end = (first + tile).min(W);
                        while x < end {
                            let n = (SIDE - x % SIDE).min(end - x);
                            if n >= 24 { expected += n / 4 * 4; }
                            x += n;
                        }
                    }
                    assert_eq!(taps, H * expected, "tile={tile}, size={size}");
                    assert_ne!(sheet.base, sheet.now);
                }
            }
            let (b, mut d) = centered(color, fine, 4096);
            d.radius = 70.;
            assert_eq!(compare_rows(&b, &[d], W).1, 0);
            d.radius = 2048.;
            d.depth = 0.3;
            assert_eq!(compare_rows(&b, &[d], W).1, 0);
            let (mut small, d) = centered(color, fine, 1024);
            // Even if its source texels would repeat, the small tip stays scalar.
            small.tip = if color { Texture::colored(9, 7, vec![INK; 63]) }
                else { Texture::new(9, 7, vec![32767; 63]) };
            assert_eq!(compare_rows(&small, &[d], W).1, 0);
        }
    }
}

#[test]
fn rotated_mirrored_edges_and_sparse_fine_peaks_keep_every_channel() {
    for fine in [false, true] {
        for color in [false, true] {
            for size in [2048, 4096] {
                let (mut b, d) = centered(color, fine, size);
                let (s, c) = d.angle.sin_cos();
                let edge = Dab {
                    x: 37.125 + d.radius * c, y: 7.375 + d.radius * s,
                    mirror: [true, false], ..d
                };
                let ry = d.radius * d.ratio * 89. / 97.;
                let corner = Dab {
                    x: edge.x - ry * s, y: edge.y + ry * c, mirror: [false, true], ..d
                };
                let (_, taps) = compare_rows(&b, &[edge], 53);
                assert!(taps > 0 && taps < W * H);
                compare_rows(&b, &[corner, edge, d], 41);

                // Sub-word alpha may still affect later Fine peaks. Keep
                // invisible RGB at the source and on the destination.
                let sparse: Vec<Color> = (0..97 * 89).map(|i| {
                    let w = (i as u16).wrapping_mul(5171);
                    let a = match (i % 97, i / 97) {
                        (48, 44) => u16::MAX,
                        (49, 44) => 1,
                        (47, 45) => 32768,
                        _ => 0,
                    };
                    [w, !w, w.rotate_right(3), a]
                }).collect();
                b.tip = if color { Texture::colored(97, 89, sparse) }
                    else { Texture::new(97, 89, sparse.iter().map(|p| p[3]).collect()) };
                let stamps = [
                    Dab { ceiling: 0.12, ..d },
                    Dab { angle: -0.91, mirror: [true, true], ceiling: 1., flow: 0.24 / 65535., ..d },
                    Dab { angle: 1.49, ceiling: 0.88, flow: 0.5 / 65535., ..d },
                    Dab { x: d.x + 17.5, ceiling: 0.39, mirror: [true, false], ..d },
                ];
                let (sheet, taps) = compare_rows(&b, &stamps, 73);
                assert!(taps > 0);
                assert_ne!(sheet.base, sheet.now);
                assert!(sheet.now.iter().zip(&sheet.base).any(|(a, b)| b[3] == 0 && a == b));
            }
        }
    }
}

// A down, a full motion packet, one new standalone contact, then a
// terminal packet. Keep the two owners' untouched halves observable.
#[test]
fn alternating_direct_and_packets_keep_ownership_pressure_and_release() {
    // On the 4096 px advanced brush, pitch can reach 4096 * 0.065
    // despite the authored 1.1% spacing. Travel 297 px after the packet
    // so even its longest residual gap must yield a new direct impression.
    // The wide tip still covers both owners with its centre off the sheet.
    let points: Vec<_> = [73., 153., -6., 134., 4., 301., 15., 125., -7., 143.]
        .into_iter().enumerate().map(|(i, x)| InkPoint::new(
            x + 0.375, (i * 7 % H) as f32 + 0.125, 0.92 - 0.13 * (i % 4) as f32,
            i as u64 * 4167,
        )).collect();
    let up = InkPoint::new(12.625, 9.875, 0.119, 10 * 4167);
    for fine in [false, true] {
        for color in [false, true] {
            for size in [2048, 4096] {
                let (mut b, _) = centered(color, fine, size);
                b.spacing = 0.011;
                b.opacity = 0.79;
                let mut ink = INK;
                ink[3] = 42109;
                let pen = || Stroke::new(b.clone(), Tool::Brush, ink, 4004);
                let mut serial = pen().scalar_reference();
                let mut reference = Sheet::new(fine, 59);
                let mut raw = Vec::new();
                let mut expected = Vec::new();
                for (i, &p) in points.iter().enumerate() {
                    serial.push_into(p, &mut reference, &mut raw);
                    if [0, 4, 5].contains(&i) {
                        expected.push((reference.now.clone(), raw.len()));
                    }
                }
                let end = serial.finish_at_into(up, &mut reference, &mut raw);
                let mode = if color { "color" } else { "multiply" };
                let bits = if fine { 16 } else { 8 };
                let case = format!("mode={mode}, bits={bits}, size={size}");
                assert!(end.is_some(), "{case}");
                for owner in [None, Some(false), Some(true)] {
                    let case = format!("{case}, owner={owner:?}");
                    let mut stroke = pen();
                    if let Some(odd) = owner { assert!(stroke.partition_image(128, odd), "{case}"); }
                    assert!(stroke.can_batch_layer(), "{case}");
                    let mut output = Sheet::new(fine, 59);
                    let mut dabs = Vec::new();
                    let verify = |s: &Sheet, rgba: &[Color], phase: &str| {
                        for (i, &pixel) in rgba.iter().enumerate() {
                            let owned = owner.is_none_or(|odd| odd == (i % W >= 128));
                            assert_eq!(s.now[i], if owned { pixel } else { s.base[i] }, "{phase}, pixel={i}");
                        }
                    };
                    for (step, (pixels, count)) in expected.iter().enumerate() {
                        let stage = ["down", "packet", "direct"][step];
                        let first = dabs.len();
                        let phase = format!("{case}, stage={stage}, expected_dabs={first}..{count}");
                        assert!(*count > first, "no new scalar impression: {phase}");
                        QUAD_TAPS.set(0);
                        output.packets.set(0);
                        if step == 1 {
                            stroke.push_batch_into(&points[1..5], &mut output, &mut dabs);
                        } else {
                            let p = if step == 0 { points[0] } else { points[5] };
                            stroke.push_into(p, &mut output, &mut dabs);
                        }
                        assert_eq!(dabs.as_slice(), &raw[..*count], "{phase}");
                        if step == 1 {
                            assert!(output.packets.get() > 0, "{phase}");
                            assert_eq!(QUAD_TAPS.get(), 0, "{phase}");
                        } else {
                            assert_eq!(output.packets.get(), 0, "{phase}");
                            assert!(QUAD_TAPS.get() > 0, "{phase}");
                        }
                        verify(&output, pixels, &phase);
                    }
                    let phase = format!("{case}, stage=lift, expected_dabs={}..{}", dabs.len(), raw.len());
                    assert!(raw.len() > dabs.len(), "no terminal scalar impression: {phase}");
                    QUAD_TAPS.set(0);
                    output.packets.set(0);
                    let at = stroke.finish_batch_at_into(&points[6..], up, &mut output, &mut dabs);
                    assert!(output.packets.get() > 0, "{phase}");
                    assert_eq!(QUAD_TAPS.get(), 0, "{phase}");
                    assert_eq!(at, end, "{phase}");
                    assert_eq!(dabs, raw, "{phase}");
                    verify(&output, &reference.now, &phase);
                }
            }
        }
    }
}
