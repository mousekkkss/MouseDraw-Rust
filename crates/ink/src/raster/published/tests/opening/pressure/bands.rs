//! Three consecutive 128-row bands of the same 4096 px bitmap. Keep the
//! actual global block coordinates even when reusing a small test sheet.
use super::*;

const COUNT: usize = 3;
struct Bands([Sheet; COUNT]);

impl Bands {
    fn new() -> Self { Self(std::array::from_fn(|_| Sheet::new())) }

    fn frame(&self) -> [Table; COUNT] {
        self.0.each_ref().map(|s| s.table.clone())
    }

    fn check(&self, expected: &Self) {
        for (i, (a, b)) in self.0.iter().zip(&expected.0).enumerate() {
            assert!(a.pixels == b.pixels, "different pixels in band {i}");
        }
    }
}

impl Surface for Bands {
    fn size(&self) -> [u32; 2] { [EDGE, EDGE * COUNT as u32] }
    fn row(&self, x: u32, y: u32) -> &[Color] {
        self.0[(y / EDGE) as usize].row(x, y % EDGE)
    }
    fn row_mut(&mut self, x: u32, y: u32) -> &mut [Color] {
        self.0[(y / EDGE) as usize].row_mut(x, y % EDGE)
    }
    fn baseline_row(&self, x: u32, y: u32) -> Option<&[Color]> {
        self.0[(y / EDGE) as usize].baseline_row(x, y % EDGE)
    }
    fn has_baseline(&self) -> bool { true }
    fn immutable_pickup(&self) -> bool { true }
    fn unmasked_layer(&self) -> bool { true }
    fn share_coats(&self) -> bool { true }
    fn publish_coat(&mut self, [x, y]: [u32; 2], table: Table) -> bool {
        self.0[y as usize].publish_coat([x, 0], table)
    }
    fn finish_opening(&mut self) {
        for s in &mut self.0 { s.finish_opening(); }
    }
}

fn mixed(after: u32, draw: impl FnOnce()) {
    struct Reset;
    impl Drop for Reset {
        fn drop(&mut self) {
            DEFER_AFTER_Y.set(u32::MAX);
            DEFER_MOTION.set(false);
        }
    }
    let _reset = Reset;
    DEFER_AFTER_Y.set(after);
    DEFER_MOTION.set(true);
    draw();
}

fn check_split(sheet: &Bands, real: usize) {
    for (i, s) in sheet.0.iter().enumerate() {
        assert!(s.pixels != s.original && s.table.iter().any(Option::is_some));
        for block in s.table.iter().flatten() {
            assert!(matches!(&block.0, DisplayBlock::First { .. }));
            assert_eq!(block.lease_opening().is_some(), i < real, "band {i}");
        }
    }
}

#[test]
fn a_terminal_row_requires_one_unbroken_recipe_and_exact_coordinates() {
    let b = Brush { size: 4096., ..material() };
    let mark = Dab { x: 69.5, y: 193.125, radius: 2048., angle: 0.43, ..stamp() };
    let prepared = || {
        let mut writer = raster();
        mixed(0, || writer.coated_packet(&mut Bands::new(), &b, INK, 157, &[mark], false));
        assert!(writer.terminal_source(15, 269, 112).is_some());
        writer
    };
    let mut writer = prepared();
    let second = prepared();
    assert!(writer.terminal_source(15, 269, 114).is_none());
    let cell = (2, 8);
    let page = writer.pages.get_mut(&cell).unwrap();
    let old = page.frozen.take().unwrap();
    assert!(writer.terminal_source(15, 269, 112).is_none());
    writer.pages.get_mut(&cell).unwrap().frozen = second.pages[&cell].frozen.clone();
    // Identical pixels alone do not allow borrowing a different descriptor.
    assert!(writer.terminal_source(15, 269, 112).is_none());
    let Stored::Stamp { source, .. } = old else { unreachable!() };
    for key in [[1, 8], [2, 7]] {
        writer.pages.get_mut(&cell).unwrap().frozen = Some(Stored::Stamp { source: source.clone(), key });
        assert!(writer.terminal_source(15, 269, 112).is_none());
        assert!(writer.terminal_source(0, 269, 64).is_some());
    }
}

#[test]
fn wide_opening_stationary_lift_adopts_only_real_bands_and_keeps_stale_readers() {
    let b = Brush { size: 4096., angle: 0., ..material() };
    let point = InkPoint::new(-1983.75, 181.25, 1., 0);
    let mut expected = Bands::new();
    Stroke::new(b.clone(), Tool::Brush, INK, 157).scalar_reference().push(point, &mut expected);
    let mut pen = Stroke::new(b, Tool::Brush, INK, 157);
    let memory = pen.track_memory();
    pen.enable_opening_replay();
    let mut screen = Bands::new();
    let mut dabs = Vec::new();
    mixed(EDGE, || pen.push_batch_into(&[point], &mut screen, &mut dabs));
    assert_eq!(dabs.len(), 1);
    check_split(&screen, 1);
    screen.check(&expected);
    let first = screen.frame();
    dabs.clear();
    let up = InkPoint { pressure: 0., time_us: 4167, ..point };
    pen.finish_batch_at_into(&[], up, &mut screen, &mut dabs).unwrap();
    assert!(!memory.refused() && dabs.is_empty());
    screen.check(&expected);
    for (i, (s, old)) in screen.0.iter_mut().zip(&first).enumerate() {
        assert_eq!(s.handovers, 1);
        assert_eq!(s.pixels[124], s.original[124]);
        assert!(s.pixels[124][3] == 0 && s.pixels[124][0] != 0);
        if i == 0 {
            verify_handoff(s, old, &s.pixels);
        } else {
            assert!(s.table.iter().flatten().all(CoatBlock::expired_opening));
            assert!(render(&s.original, &s.table) == s.pixels);
        }
        s.table = Default::default();
        stale(old, &s.original, &s.pixels);
    }
}

#[test]
fn wide_opening_mixed_bands_preserve_pressure_through_overlaps_and_multi_dab_packets() {
    let b = Brush { size: 4096., ..material() };
    let first = Dab { x: 69.5, y: 193.125, radius: 2048., angle: 0.43, ..stamp() };
    let overlap = Dab { x: 374.25, y: 95.75, angle: -0.37, mirror: [true, false],
        ceiling: 0.93, flow: 0.61, ..first };
    let marks = [
        Dab { x: 715.75, flow: 0.000001, ceiling: 0.97, ..first },
        Dab { x: 924.5, angle: 0.68, flow: 0.43, ceiling: 0.33, ..first },
        Dab { x: 1146.25, flow: 0.72, mirror: [false, true], ..first },
    ];
    for terminal in [false, true] {
        use crate::raster::coated::{JOINED, RECORDED};
        JOINED.set(0);
        RECORDED.set(0);
        let mut reference = Raster { memory: StrokeMemory::tracked(), ..Default::default() };
        let mut writer = raster();
        let mut gold = Bands::new();
        let mut screen = Bands::new();
        reference.coated_packet(&mut gold, &b, INK, 157, &[first], false);
        assert_eq!(RECORDED.get(), 0);
        // A shortage partway down a band must only change the next band.
        mixed(EDGE + 1, || writer.coated_packet(&mut screen, &b, INK, 157, &[first], false));
        check_split(&screen, 2);
        screen.check(&gold);
        let reused = RECORDED.replace(0);
        assert!(reused > 0 && reused <= (EDGE * EDGE) as usize);
        let old = screen.frame();
        let original = gold.0.each_ref().map(|s| s.pixels.clone());
        reference.coated_packet(&mut gold, &b, INK, 157, &[overlap], false);
        mixed(u32::MAX, || writer.coated_packet(&mut screen, &b, INK, 157, &[overlap], false));
        check_split(&screen, 2);
        screen.check(&gold);
        let reused = RECORDED.replace(0);
        assert!(reused > 0 && reused <= (EDGE * EDGE) as usize);
        let second = screen.frame();
        let prior = gold.0.each_ref().map(|s| s.pixels.clone());
        assert!(original != prior);
        for (key, page) in writer.pages.iter() {
            assert_eq!(implicit(page), key.1 >= 2 * EDGE / SIDE as u32);
            let mut copy = page.snapshot().unwrap();
            copy.thaw(&writer.memory).unwrap();
            assert!(copy.channels() == reference.pages[key].channels());
        }
        reference.coated_packet(&mut gold, &b, INK, 157, &marks, terminal);
        writer.coated_packet(&mut screen, &b, INK, 157, &marks, terminal);
        assert_eq!(RECORDED.get(), 0);
        let joined = JOINED.replace(0);
        assert_eq!(joined > 0, terminal);
        assert!(joined <= (EDGE * EDGE) as usize);
        assert!(!writer.memory.refused() && !reference.memory.refused());
        screen.check(&gold);
        assert!(gold.0.iter().zip(&prior).all(|(s, p)| s.pixels != *p));
        drop((screen, writer));
        for (i, sheet) in gold.0.iter().enumerate() {
            for (frame, expected) in [(&old[i], &original[i]), (&second[i], &prior[i])] {
                assert!(frame.iter().flatten().all(CoatBlock::expired_opening));
                assert!(render(&sheet.original, frame) == *expected);
            }
        }
    }
}
