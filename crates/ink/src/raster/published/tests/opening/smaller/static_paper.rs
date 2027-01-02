//! Same packets, old display lifetimes, sparse holes and release on both
//! sides of the address probe. The reference has ordinary A16 pressure.
use super::*;
use crate::{color::unit, raster::published::{Compact, Material}};

const ROOM: usize = 12 << 20;

struct Target<S>(S, usize);

impl<S: Surface> Surface for Target<S> {
    fn size(&self) -> [u32; 2] { self.0.size() }
    fn row(&self, x: u32, y: u32) -> &[Color] { self.0.row(x, y) }
    fn row_mut(&mut self, x: u32, y: u32) -> &mut [Color] { self.0.row_mut(x, y) }
    fn baseline_row(&self, x: u32, y: u32) -> Option<&[Color]> { self.0.baseline_row(x, y) }
    fn has_baseline(&self) -> bool { true }
    fn immutable_pickup(&self) -> bool { true }
    fn unmasked_layer(&self) -> bool { true }
    fn share_coats(&self) -> bool { true }
    fn tight_multiply(&self, bytes: usize) -> bool {
        assert_eq!(bytes, ROOM);
        bytes > self.1
    }
    fn publish_coat(&mut self, key: [u32; 2], blocks: Table) -> bool {
        self.0.publish_coat(key, blocks)
    }
}

fn mono() -> Brush {
    Brush {
        size: 1024.,
        tip: Texture::new(97, 89, (0..97 * 89).map(|i: u16| i.wrapping_mul(10519).max(1)).collect()),
        ..material()
    }
}

fn writer() -> Raster {
    Raster { shared_material: true, memory: StrokeMemory::tracked(), ..Default::default() }
}

#[test]
fn real_pressure_samples_and_release_keep_the_order_and_only_pack_fine_mono() {
    let events = (0..24).map(|i| InkPoint::new(
        -91. + 26. * i as f32, 59. + ((i % 8) as f32 - 4.).abs() * 7.,
        0.6 + (i % 7) as f32 * 0.063, i * 4167,
    )).collect::<Vec<_>>();
    for sixteen in [false, true] {
        let b = Brush {
            pressure_size: true, minimum_size: 0.41, contact: Contact::Legacy, ..mono()
        }.at_contact(Tool::Brush, sixteen);
        let new_stroke = || {
            let mut stroke = Stroke::new(b.clone(), Tool::Brush, INK, 157);
            let mem = stroke.track_memory();
            stroke.enable_opening_replay();
            assert!(stroke.live_display());
            (stroke, mem)
        };
        let (mut reference, old_mem) = new_stroke();
        Material::take_reused();
        let (mut active, mem) = new_stroke();
        let mut gold = Target(Sheet::new(), ROOM);
        let mut display = Target(Sheet::new(), ROOM - 1);
        let (mut expected, mut actual) = (Vec::new(), Vec::new());
        for range in [0..1, 1..10, 10..14, 14..20] {
            reference.push_batch_into(&events[range.clone()], &mut gold, &mut expected);
            active.push_batch_into(&events[range], &mut display, &mut actual);
            assert_eq!(actual, expected);
            assert!(display.0.pixels == gold.0.pixels);
            let packed = display.0.table.iter().flatten()
                .any(|v| matches!(v.0, DisplayBlock::Compact(_)));
            assert_eq!(packed, sixteen);
        }
        let up = InkPoint::new(21., 73., 0.29, 100_008);
        let a = reference.finish_batch_at_into(&events[20..], up, &mut gold, &mut expected);
        let b = active.finish_batch_at_into(&events[20..], up, &mut display, &mut actual);
        assert!(b.is_some() && a == b);
        assert_eq!(Material::take_reused() > 0, sixteen);
        assert!(!old_mem.refused() && !mem.refused());
        assert_eq!(actual, expected);
        assert!(display.0.pixels == gold.0.pixels);
    }
}

// Inspect raw words as well as the projected image. A half-away change
// below a capped, near-transparent overlay can be invisible on this frame.
fn check_pages(actual: &Raster, reference: &Raster) -> usize {
    assert!(!actual.memory.refused() && !reference.memory.refused());
    assert_eq!(actual.pages.len(), reference.pages.len());
    let mut packed = 0;
    let [old, new] = Compact::comparison();
    for (key, page) in actual.pages.iter() {
        let gold = &reference.pages[key];
        assert!(!matches!(gold.frozen, Some(Stored::Compact(_))));
        let mut raw = page.snapshot().unwrap();
        if matches!(page.frozen, Some(Stored::Compact(_))) {
            assert_eq!(page.bytes(), new);
            assert_eq!(gold.bytes(), old);
            packed += 1;
            raw.thaw(&actual.memory).unwrap();
        }
        assert_eq!(raw.read_mono().unwrap().tint, gold.read_mono().unwrap().tint);
        assert!(raw.read_mono().unwrap().alpha == gold.read_mono().unwrap().alpha, "alpha {key:?}");
        assert!(raw.channels().1.unwrap() == gold.channels().1.unwrap(), "pressure {key:?}");
    }
    packed
}

#[test]
fn dense_and_compact_full_mono_match_all_words_and_old_frames_through_release() {
    let b = mono();
    let mut active = writer();
    let mut reference = writer();
    let mut display = Target(Grid::new(), ROOM - 1);
    let mut gold = Target(Grid::new(), ROOM);
    let dab = Dab { ceiling: 1., ..first() };
    let moved = [Dab { x: 173., ..dab }, Dab { x: 512., flow: 0.01, ..dab }];
    let mut retained = Vec::new();
    for (index, packet) in [&[dab][..], &moved[..], &moved[1..]].iter().enumerate() {
        let last = index == 2;
        reference.coated_packet(&mut gold, &b, INK, 157, packet, last);
        active.coated_packet(&mut display, &b, INK, 157, packet, last);
        display.0.check(&gold.0);
        let count = check_pages(&active, &reference);
        if last { continue; }
        assert_eq!(count, 506);
        let dense = reference.pages.values().map(Page::bytes).sum::<usize>();
        let compact = active.pages.values().map(Page::bytes).sum::<usize>();
        assert!(compact * 5 < dense * 3);
        let tables = |screen: &Grid| screen.0.iter()
            .map(|s| CoatBlock::table_bytes(&s.table)).sum::<usize>();
        assert!(tables(&display.0) < tables(&gold.0));
        eprintln!("mono_static_ab packet={index} blocks={count} dense_bytes={dense} stored_bytes={compact} dense_table_bytes={} stored_table_bytes={}",
            tables(&gold.0), tables(&display.0));
        for s in &display.0.0 {
            retained.push((s.original.clone(), s.table.clone(), s.pixels.clone()));
        }
    }
    drop((active, display, b));
    for (base, table, exact) in retained { assert!(render(&base, &table) == exact); }
}

#[test]
fn sparse_holes_and_dense_predecessors_survive_sheet_and_ceiling_changes() {
    let b = mono();
    let mut active = writer();
    let mut reference = writer();
    let mut display = Target(Sheet::new(), ROOM);
    let mut gold = Target(Sheet::new(), ROOM);
    let dab = Dab { x: 14.5, y: 14.5, radius: 10., ..first() };
    let mut old = Vec::new();
    let middle = Dab { x: 64., y: 64., radius: 59., ..dab };
    let edge = Dab { x: 82., y: 31., radius: 12., ..dab };
    let changed = Dab { ceiling: 0.84, ..edge };
    let shifted = Dab { x: 29., y: 75., texture: 0.127, ..edge };
    let packets: [&[Dab]; 5] = [&[dab], &[middle], &[edge, changed], &[shifted], &[middle]];
    for (i, group) in packets.into_iter().enumerate() {
        if i == 1 { display.1 = ROOM - 1; }
        let terminal = i == 4;
        reference.coated_packet(&mut gold, &b, INK, 157, group, terminal);
        active.coated_packet(&mut display, &b, INK, 157, group, terminal);
        assert!(display.0.pixels == gold.0.pixels, "frame {i}");
        let n = check_pages(&active, &reference);
        if i == 0 {
            assert_eq!(n, 0);
            assert!(display.0.table.iter().any(Option::is_none));
        } else if !terminal {
            assert!(n > 0 && n < active.pages.len(), "missing mixed frame {i}");
        }
        if !terminal { old.push((display.0.table.clone(), gold.0.pixels.clone())); }
    }
    for (table, pixels) in old { assert!(render(&display.0.original, &table) == pixels); }
}

fn with_material(run: impl FnOnce(&Material, &crate::head::Paper<'_>, Dab)) {
    let b = mono();
    let dab = first();
    let head = Head::new(&b, Mark::fixed(dab, 157), false, Arm::Original, SIZE);
    let p = head.texture().unwrap();
    let target = Target(Sheet::new(), 0);
    let m = Material::capture(&target, &b, p, &[dab]).unwrap();
    run(&m, p, dab);
}

#[test]
fn all_row_bits_crossings_and_zero_alpha_preserve_exact_low_words() {
    with_material(|m, p, dab| {
        let mut t = writer();
        let key = (2047, 2047);
        let mut words = [0; N];
        let mut alpha = [0; N];
        for row in 0..SIDE {
            let at = row * SIDE;
            let mut paint = [INK; SIDE];
            for i in 0..SIDE {
                alpha[at+i] = [0, 1, 257, 65534, 65535][(i + row) % 5];
                paint[i][3] = alpha[at+i];
                if (i + row) % 3 != 2 {
                    let factor = p.factor(65504.5 + i as f32, 65504.5 + row as f32);
                    words[at+i] = unit(dab.ceiling * factor);
                }
            }
            for span in [0..1, 1..31, 31..32] {
                assert!(m.write(&mut t.pages, key, &t.memory, INK, CAP, at + span.start,
                    &paint[span.clone()], &words[at + span.start..at + span.end], None));
            }
        }
        assert_eq!(alpha[0], 0);
        assert!(words[0] > 1 && words.iter().any(|&v| v % 257 != 0));
        // Neither an off-by-one A16 word nor another tint may partially
        // commit the preceding valid words in the span.
        let before = t.pages[&key].snapshot().unwrap();
        let record = before.frozen.as_ref().unwrap();
        let mut invalid = words[..SIDE].to_vec();
        invalid[SIDE-1] -= 1;
        assert!(!m.write(&mut t.pages, key, &t.memory, INK, CAP, 0, &[INK; SIDE], &invalid, None));
        assert!(!m.write(&mut t.pages, key, &t.memory, INK, CAP, 0, &[NEW], &words[..1], None));
        let Stored::Compact(saved) = record else { panic!("expected compact paper") };
        let view = CoatBlock(DisplayBlock::Compact(saved.clone()));
        let mut pixels = [[32113, 217, 60001, 0]; N];
        for (i, pixel) in pixels.iter_mut().enumerate() { pixel[3] = [0,1,29487,65535][i % 4]; }
        let original = pixels;
        for (i, chunk) in pixels.chunks_mut(37).enumerate() { view.compose(37 * i, chunk); }
        let raw = Page::prepare(&mut t.pages, key, &t.memory, true, true, Some(INK)).unwrap();
        assert_eq!(&raw.read_mono().unwrap().alpha[..], &alpha[..]);
        assert_eq!(raw.channels().1.unwrap(), &words[..]);
        for i in 0..N {
            let want = over_span(original[i], INK, mul(alpha[i], mul(CAP, words[i])));
            assert_eq!(view.pixel(i, original[i]), want, "single {i}");
            assert_eq!(pixels[i], want, "run {i}");
        }
    });
}

#[test]
fn fixed_row_reuse_requires_identical_data_transform_position_and_length() {
    for (w, h) in [(67, 59), (64, 32)] {
        let make = || Texture::new(w, h,
            (0..w * h).map(|i| (i as u16).wrapping_mul(23501)).collect());
        let b = Brush { texture: make(), texture_angle: -1.23, ..mono() };
        let separate = Brush { texture: make(), ..b.clone() };
        let rotated = Brush { texture_angle: 0.13, ..b.clone() };
        let dab = first();
        let head = |brush, dab| Head::new(brush, Mark::fixed(dab, 157), false, Arm::Original, SIZE);
        let source = head(&b, dab);
        let other = head(&separate, dab);
        let shifted = head(&rotated, dab);
        let faded = head(&b, Dab { texture: 0.37, ..dab });
        let p = source.texture().unwrap();
        let m = Material::capture(&Target(Sheet::new(), 0), &b, p, &[dab]).unwrap();
        let mut repeat = crate::texture::Repeat::default();
        let mut row = [0.; W];
        let mut t = writer();
        let key = (2047, 2047);
        // Exercise the direct projection and then the precomputed bilinear
        // table. The late reader always projects from the original texels.
        for warm in [false, true] {
            if warm {
                for y in 0..160 { p.factor_row(&mut repeat, 65408, y, &mut row); }
            }
            p.factor_row(&mut repeat, 65408, 65535, &mut row);
            for (col, len) in [(0, 32), (1, 13), (29, 3), (31, 1)] {
                let at = N - SIDE + col;
                let pos = [65504 + col as u32, 65535];
                let start = W - SIDE + col;
                let values = &row[start..start + len];
                let mut words = [0; SIDE];
                for (i, dst) in words[..len].iter_mut().enumerate() {
                    let exact = p.factor((pos[0] + i as u32) as f32 + 0.5, 65535.5);
                    assert_eq!(values[i].to_bits(), exact.to_bits());
                    *dst = unit(dab.ceiling * exact);
                    assert!(*dst > 1);
                }
                let paint = [[0; 4]; SIDE];
                let mut put = |sheet, origin, factors, peaks: &[u16]| m.write(
                    &mut t.pages, key, &t.memory, INK, CAP, at, &paint[..len], peaks,
                    Some((sheet, origin, factors)));
                Material::take_reused();
                assert!(put(p, pos, values, &words[..len]));
                assert_eq!(Material::take_reused(), len);
                let mut off = words;
                off[len-1] -= 1;
                assert!(!put(p, pos, values, &off[..len]));
                assert_eq!(Material::take_reused(), len);
                // Invalid metadata must use the captured decoder even if
                // the supplied row would have produced a plausible peak.
                let wrong = [0.; SIDE];
                for next in [other.texture(), shifted.texture(), faded.texture()] {
                    assert!(put(next.unwrap(), pos, &wrong[..len], &words[..len]));
                }
                assert!(put(p, [pos[0] - 1, pos[1]], &wrong[..len], &words[..len]));
                assert!(put(p, [pos[0], pos[1] - 1], &wrong[..len], &words[..len]));
                assert!(put(p, pos, &wrong[..len-1], &words[..len]));
                assert_eq!(Material::take_reused(), 0);
                let raw = t.pages[&key].frozen.as_ref().unwrap().expand(&t.memory).unwrap();
                assert_eq!(&raw.channels().1.unwrap()[at..at + len], &words[..len]);
                assert!(raw.read_mono().unwrap().alpha.iter().all(|&v| v == 0));
            }
        }
    }
}

#[test]
fn held_prefix_survives_failed_alpha_header_and_expansion() {
    with_material(|m, p, dab| {
        let peak = unit(dab.ceiling * p.factor(0.5, 0.5));
        for mode in 0..3 {
            let mut t = writer();
            assert!(m.write(&mut t.pages, KEY, &t.memory, INK, CAP, 0, &[INK], &[peak], None));
            let old = t.pages[&KEY].snapshot().unwrap();
            let mut next = INK;
            next[3] -= 1;
            if mode == 1 { DENY_HEADER.set(Some(0)); }
            let count = copies(if mode == 1 { 0 } else { 1 }, || {
                if mode == 2 {
                    assert!(Page::prepare(&mut t.pages, KEY, &t.memory, true, true, Some(INK)).is_none());
                } else {
                    m.write(&mut t.pages, KEY, &t.memory, INK, CAP, 0, &[next], &[peak], None);
                }
            });
            assert_eq!(count, [0, 1]);
            assert!(DENY_HEADER.get().is_none());
            assert!(t.memory.refused());
            let fresh = StrokeMemory::tracked();
            for page in [&old, &t.pages[&KEY]] {
                let restored = page.frozen.as_ref().unwrap().expand(&fresh).unwrap();
                assert_eq!(restored.read_mono().unwrap().alpha[0], INK[3]);
                assert_eq!(restored.channels().1.unwrap()[0], peak);
            }
        }
    });
}
