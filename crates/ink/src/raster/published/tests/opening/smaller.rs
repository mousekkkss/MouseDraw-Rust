//! A clipped first mark with 22 by 23 real register blocks. Keep both
//! displays through a pressure-changing motion and a real terminal group.
use super::*;
use crate::{Dab, dynamics::Mark, head::Head, raster::coated::FIRST_ROOM, symmetry::Arm};

mod static_paper;

const SIZE: [u32; 2] = [704, 736];
const COLS: usize = 6;
struct Grid(Vec<Sheet>);

impl Grid {
    fn new() -> Self { Self((0..COLS * COLS).map(|_| Sheet::new()).collect()) }

    fn slot(x: u32, y: u32) -> usize { (y / EDGE) as usize * COLS + (x / EDGE) as usize }

    fn blocks(&self) -> impl Iterator<Item = &CoatBlock> {
        self.0.iter().flat_map(|s| s.table.iter().flatten())
    }

    fn check(&self, reference: &Self) {
        for (a, b) in self.0.iter().zip(&reference.0) { assert!(a.pixels == b.pixels); }
    }
}

impl Surface for Grid {
    fn size(&self) -> [u32; 2] { SIZE }
    fn row(&self, x: u32, y: u32) -> &[Color] {
        let n = (EDGE - x % EDGE).min(SIZE[0] - x);
        &self.0[Self::slot(x, y)].row(x % EDGE, y % EDGE)[..n as usize]
    }
    fn row_mut(&mut self, x: u32, y: u32) -> &mut [Color] {
        let n = (EDGE - x % EDGE).min(SIZE[0] - x);
        &mut self.0[Self::slot(x, y)].row_mut(x % EDGE, y % EDGE)[..n as usize]
    }
    fn baseline_row(&self, x: u32, y: u32) -> Option<&[Color]> {
        let n = (EDGE - x % EDGE).min(SIZE[0] - x);
        Some(&self.0[Self::slot(x, y)].baseline_row(x % EDGE, y % EDGE)?[..n as usize])
    }
    fn has_baseline(&self) -> bool { true }
    fn immutable_pickup(&self) -> bool { true }
    fn unmasked_layer(&self) -> bool { true }
    fn share_coats(&self) -> bool { true }
    fn publish_coat(&mut self, [x, y]: [u32; 2], blocks: Table) -> bool {
        self.0[y as usize * COLS + x as usize].publish_coat([0, 0], blocks)
    }
    fn finish_opening(&mut self) {
        for sheet in &mut self.0 { sheet.finish_opening(); }
    }
}

fn first() -> Dab {
    Dab { x: 352., y: 368., radius: 416., flow: 0.49, ceiling: 0.42, ..pressure::stamp() }
}

fn with_room<T>(room: usize, draw: impl FnOnce() -> T) -> T {
    struct Reset;
    impl Drop for Reset { fn drop(&mut self) { FIRST_ROOM.set(None); } }
    let _reset = Reset;
    assert!(FIRST_ROOM.replace(Some(room)).is_none());
    draw()
}

#[test]
fn full_mono_directory_keeps_coverage_and_pressure_after_the_first_growth_boundary() {
    let mut brush = Brush { size: 1024., ..material() };
    brush.tip = Texture::new(97, 89, (0..97*89).map(|i: u16| i.wrapping_mul(10519).max(1)).collect());
    let mut t = pressure::raster();
    let mut control = pressure::raster();
    t.shared_material = true;
    control.shared_material = true;
    control.pages.reserve(600);
    let (mut frame, mut gold) = (Grid::new(), Grid::new());
    let one = first();
    t.coated_packet(&mut frame, &brush, INK, 157, &[one], false);
    control.coated_packet(&mut gold, &brush, INK, 157, &[one], false);
    assert_eq!(t.pages.len(), 506);
    assert!(t.pages.maps_mut().iter().all(|map| map.capacity() < 32));
    assert_eq!(control.pages.maps_mut().len(), 1);
    frame.check(&gold);
    let first_display = frame.0.iter().map(|s| (s.pixels.clone(), s.table.clone())).collect::<Vec<_>>();
    let moves = [Dab { x: 173., ceiling: 0.94, ..one }, Dab { x: 512., flow: 0.01, ..one }];
    for (part, terminal) in [(&moves[..], false), (&moves[1..], true)] {
        t.coated_packet(&mut frame, &brush, INK, 157, part, terminal);
        control.coated_packet(&mut gold, &brush, INK, 157, part, terminal);
        frame.check(&gold);
        assert_eq!(t.pages.len(), control.pages.len());
        for (key, page) in t.pages.iter() {
            let reference = &control.pages[key];
            assert_eq!(page.channels(), reference.channels());
            assert!(page.read_mono().unwrap().alpha == reference.read_mono().unwrap().alpha);
        }
    }
    assert!(!t.memory.refused() && !control.memory.refused());
    for ((pixels, table), s) in first_display.iter().zip(&frame.0) {
        assert!(render(&s.original, table) == *pixels);
    }
}

#[test]
fn first_frame_reuses_all_506_blocks_without_deferring_pigment_or_motion() {
    let b = Brush { size: 1024., ..material() };
    let one = first();
    let mut control = pressure::raster();
    let mut t = pressure::raster();
    let mut gold = Grid::new();
    let mut screen = Grid::new();
    with_room(usize::MAX, || control.coated_packet(&mut gold, &b, INK, 157, &[one], false));
    with_room(1 << 20, || t.coated_packet(&mut screen, &b, INK, 157, &[one], false));
    assert!(control.opening_live.is_none() && t.opening_live.is_some());
    assert_eq!(t.pages.len(), 506);
    assert_eq!(screen.blocks().count(), 506);
    assert!(gold.blocks().all(|block| matches!(&block.0, DisplayBlock::Strong(_))));
    assert!(screen.blocks().all(|block| block.lease_opening().is_some()));
    assert!(!t.pages.values().any(pressure::implicit));
    screen.check(&gold);
    let old: Vec<_> = screen.0.iter().map(|s| s.table.clone()).collect();
    let expected: Vec<_> = gold.0.iter().map(|s| s.pixels.clone()).collect();
    // An empty packet can acknowledge motion without making an impression.
    t.coated_packet(&mut screen, &b, INK, 157, &[], false);
    assert!(t.opening_live.is_some());
    let next = [
        Dab { x: 376., ceiling: 0.96, ..one },
        Dab { x: 428., angle: 0.38, ceiling: 0.32, flow: 0.02, ..one },
        Dab { x: 492., y: 329., mirror: [true, false], ceiling: 0.69, ..one },
    ];
    let baseline = copies(0, || control.coated_packet(&mut gold, &b, INK, 157, &next, false));
    assert!(baseline[0] > 0 && baseline[1] > 0);
    let actual = copies(1, || t.coated_packet(&mut screen, &b, INK, 157, &next, false));
    assert_eq!(actual, [0, 0]);
    assert!(!t.memory.refused() && !control.memory.refused() && t.opening_live.is_none());
    screen.check(&gold);
    for (key, page) in t.pages.iter() {
        assert!(page.channels() == control.pages[key].channels());
    }
    let end = Dab { x: 611., y: 301., angle: -0.22, ceiling: 0.51, ..one };
    control.coated_packet(&mut gold, &b, INK, 157, &[end], true);
    t.coated_packet(&mut screen, &b, INK, 157, &[end], true);
    assert!(!t.memory.refused() && !control.memory.refused());
    screen.check(&gold);
    drop(t);
    for ((table, pixels), sheet) in old.iter().zip(&expected).zip(&screen.0) {
        assert!(table.iter().flatten().all(CoatBlock::expired_opening));
        assert!(render(&sheet.original, table) == *pixels);
        for (i, block) in table.iter().enumerate() {
            let Some(block) = block else { continue; };
            for p in 0..SIDE * SIDE {
                let j = (i / 4 * SIDE + p / SIDE) * W + i % 4 * SIDE + p % SIDE;
                assert_eq!(block.pixel(p, sheet.original[j]), pixels[j]);
            }
        }
    }
    println!("small_rgb blocks=506 control_copies={baseline:?} pressured_copies={actual:?}");
}

#[test]
fn real_hit_count_and_tap_handover_are_independent_of_the_clipped_bounds() {
    for sparse in [false, true] {
        let mut b = Brush { size: 1280., ..material() };
        if sparse {
            b.tip = Texture::colored(97, 89, (0..97 * 89).map(|i| {
                [307, 4711, 533, if (43..54).contains(&(i % 97)) { 65535 } else { 0 }]
            }).collect());
        }
        let mut t = pressure::raster();
        let mut screen = Grid::new();
        with_room(0, || t.coated_packet(&mut screen, &b, INK, 157, &[first()], false));
        assert!(!t.memory.refused() && !t.pages.is_empty());
        assert_eq!(t.pages.len() < 256, sparse);
        assert_eq!(t.opening_live.is_none(), sparse);
        assert!(!t.pages.values().any(pressure::implicit));
        if !sparse { t.finish_opening(&mut screen); }
        drop(t);
        assert!(screen.blocks().all(|block| matches!(&block.0, DisplayBlock::Strong(_))));
        for s in screen.0 { assert!(render(&s.original, &s.table) == s.pixels); }
    }
}

#[test]
fn unproven_sources_and_small_clips_cannot_borrow_the_first_display() {
    let b = Brush { size: 1536., ..material() };
    let one = first();
    let eligible = |b: &Brush, dab: Dab, [w, h]: [u32; 2]| {
        let head = Head::new(b, Mark::fixed(dab, 157), false, Arm::Original, [w, h]);
        Opening::first_display(b, &head, dab, head.bounds(w, h), CAP).is_some()
    };
    with_room(0, || {
        assert!(eligible(&b, one, SIZE));
        assert!(!eligible(&b, one, [128, 128]));
        assert!(!eligible(&b, Dab { break_before: true, ..one }, SIZE));
        assert!(!eligible(&Brush { size: 1023., ..b.clone() }, one, SIZE));
        assert!(!eligible(&Brush { size: 2048., ..b.clone() }, one, SIZE));
        let dual = Brush { dual: Some(crate::DualTip::default()), ..b.clone() };
        assert!(!dual.supports_coated_packets(INK) && !eligible(&dual, one, SIZE));
        let mut scaled = b.clone();
        scaled.texture_scale = 0.02;
        scaled.texture = Texture::new(193, 191, vec![19313; 193 * 191]);
        assert!(!eligible(&scaled, one, SIZE));
    });
    with_room(usize::MAX, || assert!(!eligible(&b, one, SIZE)));
}

#[test]
fn constrained_display_survives_three_coalesced_marks_and_a_later_packet() {
    struct Reset;
    impl Drop for Reset { fn drop(&mut self) { DENY_HEADER.set(None); } }
    let _reset = Reset;
    let b = Brush { size: 1024., ..material() };
    let one = first();
    let marks = [
        one,
        Dab { x: 377., ceiling: 0.96, ..one },
        Dab { x: 435., y: 321., angle: 0.48, ceiling: 0.32, flow: 0.02, ..one },
        Dab { x: 481., y: 301., mirror: [true, false], ceiling: 0.69, ..one },
        Dab { x: 400., y: 262., angle: -0.37, ceiling: 0.99, flow: 0.35, ..one },
        Dab { x: 325., y: 303., radius: 311., ceiling: 0.48, ..one },
        Dab { x: 197., y: 366., radius: 316., ceiling: 0.63, ..one },
    ];
    let (mut t, mut control) = (pressure::raster(), pressure::raster());
    let (mut screen, mut gold) = (Grid::new(), Grid::new());
    let mut retained = Vec::new();
    for span in [0..1, 1..4, 4..5, 5..6, 6..7] {
        let part = &marks[span.clone()];
        DENY_HEADER.set(None);
        with_room(usize::MAX, || control.coated_packet(&mut gold, &b, INK, 157, part, false));
        // Exercise the guarded path that previously pinned the back
        // part of the first frame, even when its headers all fitted.
        DENY_HEADER.set(Some(usize::MAX));
        let count = copies(1, || with_room(0, || {
            t.coated_packet(&mut screen, &b, INK, 157, part, false);
        }));
        assert_eq!(count, [0, 0]);
        assert!(!t.memory.refused() && !control.memory.refused());
        screen.check(&gold);
        assert_eq!(t.opening_live.is_some(), span.end <= 6);
        for (key, page) in t.pages.iter() {
            assert!(!pressure::implicit(page));
            assert!(page.channels() == control.pages[key].channels());
        }
        if span.end <= 6 {
            assert!(screen.blocks().all(|v| v.lease_opening().is_some()));
            retained.push(screen.0.iter().map(|s| (s.table.clone(), s.pixels.clone())).collect::<Vec<_>>());
        }
    }
    DENY_HEADER.set(None);
    let last = Dab { x: 611., y: 301., angle: -0.22, ceiling: 0.51, ..one };
    control.coated_packet(&mut gold, &b, INK, 157, &[last], true);
    t.coated_packet(&mut screen, &b, INK, 157, &[last], true);
    assert!(!t.memory.refused());
    screen.check(&gold);
    drop(t);
    for frame in retained {
        for ((table, pixels), sheet) in frame.iter().zip(&screen.0) {
            assert!(render(&sheet.original, table) == *pixels);
        }
    }
}

#[test]
fn smaller_display_cannot_substitute_for_a_missing_register_header() {
    let b = Brush { size: 1024., ..material() };
    let mut screen = Grid::new();
    let mut t = pressure::raster();
    // first() itself drives a helper stroke. Arm the one-shot refusal
    // only for the raster whose published table we inspect below.
    let contact = first();
    DENY_HEADER.set(Some(0));
    with_room(0, || t.coated_packet(&mut screen, &b, INK, 157, &[contact], false));
    assert!(DENY_HEADER.take().is_none());
    assert!(t.memory.refused());
    assert!(screen.blocks().next().is_none());
    assert!(!t.pages.values().any(pressure::implicit));
}

#[test]
fn new_blocks_of_a_pressured_small_move_keep_the_exact_short_prefix() {
    struct Reset;
    impl Drop for Reset { fn drop(&mut self) { DEFER_MOTION.set(false); } }
    let _reset = Reset;
    let b = Brush { size: 1024., ..material() };
    let one = Dab { x: 286.75, y: 294.125, radius: 307., ..first() };
    let contacts = [
        one,
        Dab { x: 414., y: 427., angle: 0.4, flow: 0.3, ceiling: 0.82, ..one },
        Dab { x: 295., y: 343., angle: -0.63, flow: 0.0000007, ceiling: 1., ..one },
        Dab { x: 555., y: 451., mirror: [true, false], ceiling: 0.55, ..one },
        Dab { x: 469., y: 382., angle: -0.37, flow: 0.55, ceiling: 0.94, ..one },
        Dab { x: 537., y: 428., radius: 365., flow: 0.5, ceiling: 0.39, ..one },
        Dab { x: 361., y: 331., radius: 388., flow: 0.9, ceiling: 0.31, ..one },
    ];
    for flip in [false, true] {
        let (mut control, mut active) = (pressure::raster(), pressure::raster());
        let (mut truth, mut display) = (Grid::new(), Grid::new());
        let mut old_frames = Vec::new();
        let mut original = Vec::new();
        for span in [0..1, 1..5, 5..6, 6..7] {
            let marks = &contacts[span.clone()];
            let last = !flip && span.end == 7;
            DEFER_MOTION.set(false);
            with_room(usize::MAX, || control.coated_packet(&mut truth, &b, INK, 157, marks, last));
            DEFER_MOTION.set(true);
            with_room(0, || active.coated_packet(&mut display, &b, INK, 157, marks, last));
            assert!(!active.memory.refused() && !control.memory.refused());
            display.check(&truth);
            if last { break; }
            if span.end == 1 {
                original.extend(active.pages.iter().map(|(&k, _)| k));
                assert!(original.len() >= 256 && !active.pages.values().any(pressure::implicit));
            } else if span.end <= 6 {
                assert!(active.pages.values().any(pressure::implicit));
                assert!(original.iter().all(|k| !pressure::implicit(&active.pages[k])));
            }
            assert_eq!(active.pages.len(), control.pages.len());
            for (k, page) in active.pages.iter() {
                let mut decoded = page.snapshot().unwrap();
                decoded.thaw(&active.memory).unwrap();
                assert!(decoded.channels() == control.pages[k].channels());
            }
            old_frames.push(display.0.iter()
                .map(|sheet| (sheet.table.clone(), sheet.pixels.clone())).collect::<Vec<_>>());
        }
        if flip {
            active.finish_opening(&mut display);
            display.check(&truth);
        }
        drop(active);
        for frame in old_frames {
            for ((table, pixels), sheet) in frame.iter().zip(&display.0) {
                assert!(render(&sheet.original, table) == *pixels);
            }
        }
    }
}
