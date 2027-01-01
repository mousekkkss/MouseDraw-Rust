//! Preserve the unscaled A16 value even under a near-zero final opacity.
//! A stale layer and a subsequent mark must both match the ordinary writer.
use super::*;
use crate::{Dab, PaintMode, blend::Blend};

mod partition;

struct Mask(Sheet);
impl Surface for Mask {
    fn size(&self) -> [u32; 2] { self.0.size() }
    fn row(&self, x: u32, y: u32) -> &[Color] { self.0.row(x, y) }
    fn row_mut(&mut self, x: u32, y: u32) -> &mut [Color] { self.0.row_mut(x, y) }
    fn baseline_row(&self, x: u32, y: u32) -> Option<&[Color]> { self.0.baseline_row(x, y) }
    fn has_baseline(&self) -> bool { true }
    fn immutable_pickup(&self) -> bool { true }
    fn unmasked_layer(&self) -> bool { true }
    fn recover_multiply(&self) -> bool { true }
    fn tight_multiply(&self, bytes: usize) -> bool { bytes == 2 << 20 }
    fn coated_span(&self, x: u32, _: u32) -> Option<usize> { Some((EDGE - x) as usize) }
}

fn brush() -> Brush {
    Brush {
        size: 4096., paper: None, paint_mode: PaintMode::Color(Blend::Multiply),
        tip: Texture::new(97, 89, (0..97*89).map(|i: u16| {
            if i % 7 < 2 { 0 } else { i.wrapping_mul(23467) }
        }).collect()),
        ..material()
    }
}

fn mark(b: &Brush) -> Dab {
    let mut stroke = Stroke::new(b.clone(), Tool::Brush, INK, 157);
    let mut dabs = Vec::new();
    stroke.push_batch_into(&[down()], &mut Mask(Sheet::new()), &mut dabs);
    Dab { radius: 1173.5625, angle: 0.39, ratio: 0.77, color: INK, flow: 0.47,
        break_before: false, ..dabs[0] }
}

fn apply(r: &mut Raster, sheet: &mut Mask, b: &Brush, d: &[Dab], last: bool) {
    struct Reset;
    impl Drop for Reset { fn drop(&mut self) { DEFER_MOTION.set(false); } }
    let _reset = Reset;
    DEFER_MOTION.set(true);
    r.coated_packet(sheet, b, INK, 157, d, last);
}

#[test]
fn terminal_mask_projects_capped_rows_holes_and_unaligned_subranges() {
    use crate::{MultiplyMask, color::unit};
    for (opacity, x, y) in [(0.001, -1081.7, -297.88), (0.79, 71.23, 55.25)] {
        let mut b = brush();
        b.opacity = opacity;
        let first = Dab { x, y, ..mark(&b) };
        let mut explicit = Raster { memory: StrokeMemory::tracked(), ..Default::default() };
        let mut tagged = Raster { memory: StrokeMemory::tracked(), ..Default::default() };
        let mut sheet = Mask(Sheet::new());
        explicit.coated_packet(&mut sheet, &b, INK, 157, &[first], false);
        apply(&mut tagged, &mut Mask(Sheet::new()), &b, &[first], false);
        let cap = mul(unit(opacity), INK[3]);
        let mask = MultiplyMask::terminal(&tagged, &sheet, INK, cap).unwrap();
        assert!(MultiplyMask::terminal(&tagged, &sheet, INK, cap ^ 1).is_none());
        assert!(MultiplyMask::terminal(&tagged, &sheet, [0; 4], cap).is_none());
        assert!(mask.origin([16384, 1]).is_none());
        assert!(mask.bytes() <= 32768);
        drop(tagged);
        for y in 0..W {
            for (start, len) in [(0, 128), (3, 32), (31, 67), (127, 1)] {
                let mut row = [65535; W];
                mask.project([0, 0], y * W + start, &mut row[..len]);
                for (i, &w) in row[..len].iter().enumerate() {
                    let x = start + i;
                    let key = ((x / SIDE) as u32, (y / SIDE) as u32);
                    let a = explicit.pages.get(&key).map_or(0, |p| {
                        p.read_mono().unwrap().alpha[(y % SIDE) * SIDE + x % SIDE]
                    });
                    assert_eq!(w, mul(a, cap));
                }
                assert!(row[len..].iter().all(|&w| w == 65535));
            }
        }
    }
}

#[test]
fn terminal_mask_refuses_mixed_blocks_and_oversized_sources() {
    use crate::{MultiplyMask, color::unit};
    let b = brush();
    let cap = mul(unit(b.opacity), INK[3]);
    let sheet = Mask(Sheet::new());
    let make = |b: &Brush| {
        let mut r = Raster { memory: StrokeMemory::tracked(), ..Default::default() };
        let first = Dab { x: 71.23, y: 55.25, ..mark(b) };
        apply(&mut r, &mut Mask(Sheet::new()), b, &[first], false);
        r
    };
    let mut a = make(&b);
    let other = make(&b);
    assert!(a.pages.len() > 1 && MultiplyMask::terminal(&a, &sheet, INK, cap).is_some());
    let key = *a.pages.iter().next().unwrap().0;
    a.pages.get_mut(&key).unwrap().frozen = other.pages[&key].frozen.clone();
    assert!(MultiplyMask::terminal(&a, &sheet, INK, cap).is_none());
    let mut large = b;
    large.tip = Texture::new(171, 177, vec![43519; 171 * 177]);
    let r = make(&large);
    assert!(r.pages.values().any(|v| matches!(v.frozen, Some(Stored::Stamp { .. }))));
    assert!(MultiplyMask::terminal(&r, &sheet, INK, cap).is_none());
}

#[cfg(feature = "heap-trace")]
#[test]
fn traced_first_mask_projects_exact_words_without_pinning_the_opening() {
    use crate::color::{mul, unit};
    let mut b = brush();
    b.opacity = 0.001;
    let first = Dab { x: -1081.7, y: -297.88, ..mark(&b) };
    let mut ordinary = Raster { memory: StrokeMemory::tracked(), ..Default::default() };
    let mut compact = Raster { memory: StrokeMemory::tracked(), ..Default::default() };
    ordinary.coated_packet(&mut Mask(Sheet::new()), &b, INK, 157, &[first], false);
    apply(&mut compact, &mut Mask(Sheet::new()), &b, &[first], false);
    let Some(Stored::Stamp { source, .. }) = &compact.pages.values().next().unwrap().frozen
        else { panic!("missing mask"); };
    let owners = || (Arc::strong_count(source), Arc::weak_count(source));
    let before = owners();
    let cap = mul(unit(b.opacity), INK[3]);
    let mut y = 0;
    let bytes = source.trace_projected([0, 0], &mut |row| {
        for (x, &word) in row.iter().enumerate() {
            let key = ((x / SIDE) as u32, (y / SIDE) as u32);
            let raw = ordinary.pages.get(&key).map_or(0, |p| {
                p.read_mono().unwrap().alpha[(y % SIDE) * SIDE + x % SIDE]
            });
            assert_eq!(word, mul(raw, cap));
        }
        y += 1;
    });
    assert_eq!(bytes, Some(source.bytes()));
    assert_eq!(y, W);
    assert_eq!(owners(), before);
    assert_eq!(source.trace_projected([u32::MAX, 0], &mut |_| panic!()), None);
}

#[test]
fn clipped_multiply_keeps_a16_after_rounded_projection_and_subsequent_marks() {
    for (i, x) in [71.23, -1081.7, -413., 962.57, 115.39].into_iter().enumerate() {
        let mut b = brush();
        b.opacity = [0.79, 0.001, 0.34, 0.48, 0.99][i];
        assert!(!b.dynamic_ceiling() && b.pigment_strength() == 1.);
        let first = Dab { x, y: [55.25, -297.88, 795.9, 771.25, -569.21][i], ..mark(&b) };
        let next = Dab { x: 73.375, y: 44.125, radius: 1607., angle: -0.315, ..first };
        let mut ordinary = Raster { memory: StrokeMemory::tracked(), ..Default::default() };
        let mut compact = Raster { memory: StrokeMemory::tracked(), ..Default::default() };
        let mut a = Mask(Sheet::new());
        let mut c = Mask(Sheet::new());
        ordinary.coated_packet(&mut a, &b, INK, 157, &[first], false);
        apply(&mut compact, &mut c, &b, &[first], false);
        assert!(a.0.pixels == c.0.pixels && !compact.memory.refused());
        assert_eq!(ordinary.pages.len(), compact.pages.len());
        assert!(!compact.pages.is_empty(), "stamp {i} missed every cell");
        for (key, page) in compact.pages.iter() {
            let Some(saved @ Stored::Stamp { .. }) = &page.frozen else { panic!("explicit page") };
            let expected = &ordinary.pages[key].read_mono().unwrap().alpha;
            let recovered = saved.expand(&compact.memory).unwrap();
            assert!(recovered.peaks.is_none() && &recovered.mono.unwrap().alpha == expected,
                "raw A16 changed at {key:?}, stamp {i}");
        }
        let old = a.0.pixels.clone();
        let terminal = i % 2 == 0;
        ordinary.coated_packet(&mut a, &b, INK, 157, &[next], terminal);
        apply(&mut compact, &mut c, &b, &[next], terminal);
        assert!(a.0.pixels == c.0.pixels && a.0.pixels != old && !compact.memory.refused());
        if !terminal {
            ordinary.coated_packet(&mut a, &b, INK, 157, &[first], true);
            apply(&mut compact, &mut c, &b, &[first], true);
            assert!(a.0.pixels == c.0.pixels && !compact.memory.refused());
        }
    }
}

#[test]
fn no_implicit_weight_after_a_gap_material_or_multi_mark_start() {
    for i in 0..5 {
        let mut b = brush();
        let mut first = mark(&b);
        if i == 0 { first.break_before = true; }
        if i == 1 { b.paper = material().paper; }
        if i == 2 { b.size = 2048.; }
        let mut writer = Raster { memory: StrokeMemory::tracked(), ..Default::default() };
        let mut output = Mask(Sheet::new());
        apply(&mut writer, &mut output, &b, &[first; 2][..if i == 3 { 2 } else { 1 }], i == 4);
        assert!(!writer.memory.refused());
        assert!(writer.pages.values().all(|p| p.frozen.is_none()));
    }
}

#[test]
fn only_the_same_stationary_sheet_can_supply_the_deferred_coverage() {
    use crate::raster::coated::SEEDED;
    for i in 0..6 {
        let b = brush();
        let first = Dab { x: 64.25, y: 55.5, ..mark(&b) };
        let mut next = Dab { x: 39.25, y: 69.75, angle: -0.35, radius: 930., ..first };
        let mut ordinary = Raster { memory: StrokeMemory::tracked(), ..Default::default() };
        let mut deferred = Raster { memory: StrokeMemory::tracked(), ..Default::default() };
        let mut a = Mask(Sheet::new());
        let mut c = Mask(Sheet::new());
        ordinary.coated_packet(&mut a, &b, INK, 157, &[first], false);
        apply(&mut deferred, &mut c, &b, &[first], false);
        assert!(!deferred.pages.is_empty());
        assert!(deferred.pages.values().all(|p| matches!(p.frozen.as_ref(), Some(Stored::Stamp { .. }))));
        let mut b = b;
        match i {
            0 => (),
            1 => next.texture *= 0.27,
            2 => b.texture_angle = -0.45,
            3 => b.texture_scale = 1.5,
            // Already sampled: changing only the preset does not alter this dab.
            5 => b.texture_strength = 0.27,
            _ => b.texture = Texture::new(67, 59, vec![1010; 67 * 59]),
        }
        ordinary.coated_packet(&mut a, &b, INK, 157, &[next], true);
        SEEDED.set(false);
        apply(&mut deferred, &mut c, &b, &[next], true);
        assert_eq!(SEEDED.replace(false), matches!(i, 0 | 5), "test {i}");
        assert!(a.0.pixels == c.0.pixels && !deferred.memory.refused());
    }
}
