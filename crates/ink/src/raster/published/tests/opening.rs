use super::*;

mod capacity;
mod coalesced;
mod peaks;
mod runs;
mod headers;
mod pressure;
mod smaller;
mod standard;
mod multiply;
use crate::{Brush, Contact, InkPoint, Paper, Stroke, Texture, Tool};

const W: usize = EDGE as usize;
const INK: Color = [1611, 23971, 11039, 61787];
type Table = [Option<CoatBlock>; 16];

fn material() -> Brush {
    Brush {
        size: 2048., spacing: 0.085, opacity: 0.76, flow: 0.52, hardness: 0.63,
        stabilization: 0., pressure_size: false, contact: Contact::Fine, angle: 0.43, ratio: 0.82,
        tip: Texture::colored(97, 89, (0..97*89).map(|i: u16| {
            let word = i.wrapping_mul(2087);
            [word, !word, word.rotate_left(3), word.max(1)]
        }).collect()),
        texture: Texture::new(67, 59, (0..67*59).map(|i: u16| i.wrapping_mul(23501)).collect()),
        texture_angle: 0.39, texture_strength: 0.81, texture_scale: 1.31,
        paper: Some(Paper { depth: 0.71, stretch: 1.25 }),
        ..Brush::studio_default(Tool::Brush)
    }
}

fn down() -> InkPoint { InkPoint::new(55.5, 66.25, 0.61, 0) }
fn moved() -> InkPoint { InkPoint::new(465.25, 60.75, 0.87, 12501) }

struct Sheet {
    original: Vec<Color>,
    pixels: Vec<Color>,
    table: Table,
    handovers: usize,
    private_releases: Option<usize>,
}

fn render(base: &[Color], table: &Table) -> Vec<Color> {
    let mut pixels = base.to_vec();
    for (i, block) in table.iter().enumerate() {
        let Some(block) = block else { continue; };
        for y in 0..SIDE {
            let x = (i % 4) * SIDE;
            let start = (i / 4 * SIDE + y) * W + x;
            block.compose(y * SIDE, &mut pixels[start..start + SIDE]);
        }
    }
    pixels
}

impl Sheet {
    fn new() -> Self {
        let original = (0..W*W).map(|i| {
            let v = i as u16;
            [!v, v.rotate_left(4), 313, [0, 1, 23711, 65535][i % 4]]
        }).collect::<Vec<_>>();
        Self {
            pixels: original.clone(), original, table: Default::default(),
            handovers: 0, private_releases: None,
        }
    }
}

impl Surface for Sheet {
    fn size(&self) -> [u32; 2] { [EDGE; 2] }
    fn row(&self, x: u32, y: u32) -> &[Color] {
        if self.private_releases.is_some() {
            assert!(self.table.iter().any(Option::is_some), "read after retirement");
        }
        &self.pixels[y as usize * W + x as usize..(y as usize + 1) * W]
    }
    fn row_mut(&mut self, x: u32, y: u32) -> &mut [Color] {
        &mut self.pixels[y as usize * W + x as usize..(y as usize + 1) * W]
    }
    fn baseline_row(&self, x: u32, y: u32) -> Option<&[Color]> {
        Some(&self.original[y as usize * W + x as usize..(y as usize + 1) * W])
    }
    fn has_baseline(&self) -> bool { true }
    fn immutable_pickup(&self) -> bool { true }
    fn unmasked_layer(&self) -> bool { true }
    fn share_coats(&self) -> bool { true }
    fn reset_to_baseline(&mut self) {
        self.pixels.copy_from_slice(&self.original);
        self.table = Default::default();
        self.private_releases = None;
    }
    fn retire_coat(&mut self, key: [u32; 2]) {
        let Some(releases) = &mut self.private_releases else { return; };
        assert_eq!(key, [0; 2]);
        assert!(self.table.iter().any(Option::is_some));
        self.table = Default::default();
        *releases += 1;
    }
    fn publish_coat(&mut self, key: [u32; 2], blocks: Table) -> bool {
        assert_eq!(key, [0; 2]);
        self.pixels = render(&self.original, &blocks);
        self.table = blocks;
        true
    }
    fn finish_opening(&mut self) {
        self.handovers += 1;
        for block in self.table.iter_mut().flatten() { block.hold_opening(); }
    }
}

#[test]
fn private_display_retires_before_the_first_thaw_and_readers_keep_their_frame() {
    let mut truth = Sheet::new();
    let mut scalar = Stroke::new(material(), Tool::Brush, INK, 157).scalar_reference();
    scalar.push(down(), &mut truth);
    let first = truth.pixels.clone();
    scalar.push(moved(), &mut truth);
    assert!(first != truth.pixels);
    for (private, held, deny, expected) in [
        (false, false, 0, 16), // The surface cannot release a shared directory.
        (true, false, 1, 0),   // Even the first row must reuse all four buffers.
        (true, true, 0, 16),   // An independent reader owns all the old blocks.
        (true, true, 1, 1),    // Fail after retirement, before any new publication.
    ] {
        let mut stroke = Stroke::new(material(), Tool::Brush, INK, 157);
        let mem = stroke.track_memory();
        let mut screen = Sheet::new();
        stroke.push_batch_into(&[down()], &mut screen, &mut Vec::new());
        assert!(screen.pixels == first && screen.table.iter().all(Option::is_some));
        let reader = held.then(|| screen.table.clone());
        screen.private_releases = private.then_some(0);
        let count = copies(deny, || {
            stroke.push_batch_into(&[moved()], &mut screen, &mut Vec::new());
        });
        assert_eq!(count, [expected, 0]);
        assert_eq!(screen.private_releases, private.then_some(1));
        assert_eq!(mem.refused(), held && deny == 1);
        if mem.refused() {
            assert!(screen.table.iter().all(Option::is_none));
            assert!(screen.pixels == first);
            screen.reset_to_baseline();
            assert!(screen.pixels == screen.original);
        } else {
            assert!(screen.pixels == truth.pixels);
        }
        if let Some(table) = reader { assert!(render(&screen.original, &table) == first); }
    }
}

#[test]
fn touching_a_saturated_display_does_not_retire_it() {
    let mut brush = material();
    brush.flow = 1.;
    brush.tip = Texture::colored(8, 8, vec![[1357, 54123, 8001, 65535]; 64]);
    let mut stroke = Stroke::new(brush, Tool::Brush, INK, 157);
    let mut screen = Sheet::new();
    stroke.push_batch_into(&[down()], &mut screen, &mut Vec::new());
    let first = screen.pixels.clone();
    assert!(first != screen.original);
    screen.private_releases = Some(0);
    let mut dabs = Vec::new();
    stroke.push_batch_into(&[moved()], &mut screen, &mut dabs);
    assert!(!dabs.is_empty());
    assert_eq!(screen.private_releases, Some(0));
    assert!(screen.pixels == first && render(&screen.original, &screen.table) == first);
}

fn start(b: Brush, point: InkPoint) -> (Stroke, Sheet) {
    let mut stroke = Stroke::new(b.clone(), Tool::Brush, INK, 157);
    let mut sheet = Sheet::new();
    stroke.enable_opening_replay();
    let mut dabs = Vec::new();
    stroke.push_batch_into(&[point], &mut sheet, &mut dabs);
    assert_eq!(dabs.len(), 1);
    let mut truth = Sheet::new();
    Stroke::new(b, Tool::Brush, INK, 157).scalar_reference().push(point, &mut truth);
    assert!(sheet.pixels == truth.pixels);
    assert!(sheet.table.iter().flatten().next().is_some());
    for block in sheet.table.iter().flatten() {
        let DisplayBlock::First { registers, .. } = &block.0 else { panic!("strong opening") };
        assert_eq!(registers.strong_count(), 1);
    }
    (stroke, sheet)
}

fn stale(frame: &Table, base: &[Color], expected: &[Color]) {
    assert!(render(base, frame) == expected);
    for (i, block) in frame.iter().enumerate() {
        let Some(block) = block else { continue; };
        let DisplayBlock::First { registers, .. } = &block.0 else { panic!("not an opening") };
        assert!(registers.upgrade().is_none());
        let index = |j: usize| ((i / 4) * SIDE + j / SIDE) * W + i % 4 * SIDE + j % SIDE;
        let mut local = std::array::from_fn::<_, N, _>(|j| base[index(j)]);
        for (j, chunk) in local.chunks_mut(37).enumerate() {
            block.compose(j * 37, chunk);
        }
        for (j, &value) in local.iter().enumerate() {
            let k = index(j);
            assert_eq!(value, expected[k]);
            assert_eq!(block.pixel(j, base[k]), expected[k]);
        }
    }
}

#[test]
fn retained_first_view_needs_no_register_copies_on_motion() {
    let (mut stroke, mut screen) = start(material(), down());
    let old = screen.table.clone();
    let expected = screen.pixels.clone();
    let held = CoatBlock::table_bytes(&old);
    let first = old[0].as_ref().unwrap();
    assert!(old.iter().all(Option::is_some));
    assert_eq!(held, first.bytes() + CHANNEL_BYTES * 15);
    let DisplayBlock::First { opening, .. } = &first.0 else { unreachable!() };
    let lease = Arc::downgrade(opening);
    assert_eq!(copies(0, || {
        stroke.push_batch_into(&[moved()], &mut screen, &mut Vec::new());
    }), [0, 0]);
    assert!(screen.table.iter().flatten().all(|b| matches!(&b.0, DisplayBlock::Strong(_))));
    assert!(screen.pixels != expected);
    let mut truth = Sheet::new();
    let mut scalar = Stroke::new(material(), Tool::Brush, INK, 157).scalar_reference();
    scalar.push(down(), &mut truth);
    scalar.push(moved(), &mut truth);
    assert!(screen.pixels == truth.pixels);
    let up = InkPoint::new(850.25, 20.75, 0., 16668);
    stroke.finish_batch_at_into(&[], up, &mut screen, &mut Vec::new()).unwrap();
    assert_eq!(screen.handovers, 0);
    scalar.finish_at(up, &mut truth);
    assert!(screen.pixels == truth.pixels);
    assert_eq!(CoatBlock::table_bytes(&old), held);
    screen.table = Default::default();
    stale(&old, &screen.original, &expected);
    drop(old);
    assert!(lease.upgrade().is_none());
}

#[test]
fn stationary_up_cancel_and_clipped_fringe_keep_hidden_words() {
    for cancel in [false, true] {
        let mut brush = material();
        brush.angle = 0.;
        // Half the little test viewport is beyond the stamp's right edge.
        let point = InkPoint::new(-959.75, 71.25, 1., 0);
        let (stroke, mut screen) = start(brush, point);
        let old = screen.table.clone();
        let expected = screen.pixels.clone();
        assert_eq!(expected[124], screen.original[124]);
        assert!(expected[124][3] == 0 && expected[124][0] != 0);
        if cancel {
            drop(stroke);
            screen.reset_to_baseline();
            assert_eq!(screen.handovers, 0);
        } else {
            let up = InkPoint { time_us: 4167, pressure: 0., ..point };
            let mut dabs = Vec::new();
            stroke.finish_batch_at_into(&[], up, &mut screen, &mut dabs).unwrap();
            assert!(dabs.is_empty());
            assert!(screen.pixels == expected);
            assert_eq!(screen.handovers, 1);
            verify_handoff(&screen, &old, &expected);
            screen.table = Default::default();
        }
        stale(&old, &screen.original, &expected);
    }
}

fn verify_handoff(screen: &Sheet, old: &Table, expected: &[Color]) {
    let mut held = 0;
    for (live, prior) in screen.table.iter().zip(old) {
        let Some(prior) = prior else { assert!(live.is_none()); continue; };
        let DisplayBlock::First { registers, .. } = &prior.0 else { unreachable!() };
        let DisplayBlock::Strong(frozen) = &live.as_ref().unwrap().0 else { panic!("not adopted") };
        assert!(Arc::ptr_eq(&registers.upgrade().unwrap(), &frozen.0));
        held += CHANNEL_BYTES + 10 * N + SHARED_BYTES;
    }
    assert_eq!(CoatBlock::table_bytes(&screen.table), held);
    assert!(render(&screen.original, &screen.table) == expected);
    assert!(render(&screen.original, old) == expected);
}

#[test]
fn unbatched_lift_and_motion_shorter_than_spacing_adopt_the_same_opening() {
    for batch in [false, true] {
        let (mut stroke, mut screen) = start(material(), down());
        let old = screen.table.clone();
        let expected = screen.pixels.clone();
        let mut dabs = Vec::new();
        let short = InkPoint::new(57., 64., 0.44, 4167);
        stroke.push_batch_into(&[short], &mut screen, &mut dabs);
        assert!(dabs.is_empty());
        let up = InkPoint { pressure: 0., time_us: 8334, ..short };
        let count = copies(0, || {
            if batch {
                stroke.finish_batch_at_into(&[], up, &mut screen, &mut dabs).unwrap();
            } else {
                stroke.finish_at_into(up, &mut screen, &mut dabs).unwrap();
            }
        });
        assert_eq!(count, [0, 0]);
        assert!(dabs.is_empty());
        assert_eq!(screen.handovers, 1);
        verify_handoff(&screen, &old, &expected);
        screen.table = Default::default();
        let mut late = old.clone();
        for block in late.iter_mut().flatten() { block.hold_opening(); }
        stale(&late, &screen.original, &expected);
    }
}

#[test]
fn a_reader_that_won_the_upgrade_keeps_just_its_original_block() {
    let (mut stroke, mut screen) = start(material(), down());
    let old = screen.table.clone();
    let expected = screen.pixels.clone();
    let base = screen.original.clone();
    std::thread::scope(|scope| {
        let (ready, wait) = std::sync::mpsc::sync_channel(0);
        let (release, written) = std::sync::mpsc::sync_channel(0);
        let frame = &old;
        let truth = &expected;
        scope.spawn(move || {
            let DisplayBlock::First { registers, .. } = &frame[0].as_ref().unwrap().0
                else { unreachable!() };
            let reader = registers.upgrade().unwrap();
            ready.send(()).unwrap();
            written.recv().unwrap();
            assert!(render(&base, frame) == *truth);
            assert!(Arc::ptr_eq(&reader, &registers.upgrade().unwrap()));
        });
        wait.recv().unwrap();
        let requests = copies(0, || {
            stroke.push_batch_into(&[moved()], &mut screen, &mut Vec::new());
        });
        release.send(()).unwrap();
        assert_eq!(requests[0], 1);
    });
    drop(stroke);
    screen.table = Default::default();
    stale(&old, &screen.original, &expected);
}

#[cfg(any(target_os = "linux", target_os = "android"))]
#[test]
fn the_initial_contact_stays_off_direct_mappings() {
    let mut stroke = Stroke::new(material(), Tool::Brush, INK, 157);
    let memory = stroke.track_memory();
    let mut screen = Sheet::new();
    stroke.enable_opening_replay();
    assert!(!memory.direct_pages());
    stroke.push_batch_into(&[down()], &mut screen, &mut Vec::new());
    assert!(memory.direct_pages());
    for block in screen.table.iter().flatten() {
        let DisplayBlock::First { registers, .. } = &block.0 else { unreachable!() };
        let first = registers.upgrade().unwrap();
        assert!(matches!(&first.colors, Pigment::Heap(_)));
    }
    let mut control = Stroke::new(material(), Tool::Brush, INK, 157);
    let control_memory = control.track_memory();
    control.push_batch_into(&[down()], &mut Sheet::new(), &mut Vec::new());
    assert!(!control_memory.direct_pages());
}

#[test]
fn reader_copy_refusal_never_replaces_the_first_display_and_retry_is_exact() {
    let (mut stroke, mut screen) = start(material(), down());
    let mem = stroke.track_memory();
    let old = screen.table.clone();
    let expected = screen.pixels.clone();
    let DisplayBlock::First { registers, .. } = &old[3].as_ref().unwrap().0
        else { unreachable!() };
    // Three earlier blocks can already have returned their buffers to
    // the worker when it encounters a reader holding the fourth block.
    let reader = registers.upgrade().unwrap();
    assert_eq!(copies(1, || {
        stroke.push_batch_into(&[moved()], &mut screen, &mut Vec::new());
    }), [1, 0]);
    assert!(mem.refused());
    assert!(screen.pixels == expected);
    assert!(render(&screen.original, &screen.table) == expected);
    drop(reader);
    drop(stroke);
    screen.reset_to_baseline();
    stale(&old, &screen.original, &expected);

    let mut retry = Stroke::new(material(), Tool::Brush, INK, 157);
    let fresh = retry.track_memory();
    retry.enable_opening_replay();
    for point in [down(), moved()] {
        retry.push_batch_into(&[point], &mut screen, &mut Vec::new());
    }
    let mut reference = Stroke::new(material(), Tool::Brush, INK, 157).scalar_reference();
    let mut truth = Sheet::new();
    reference.push(down(), &mut truth);
    reference.push(moved(), &mut truth);
    assert!(mem.refused() && !fresh.refused());
    assert!(screen.pixels == truth.pixels);
    stale(&old, &screen.original, &expected);
}

#[test]
fn ordinary_or_ambiguous_openings_remain_strong() {
    for case in 0..6 {
        let mut b = material();
        if case == 1 { b.contact = Contact::Standard; }
        if case == 2 { b.size = 1024.; }
        if case == 3 { b.paper = None; }
        if case == 5 {
            // The selected paper level is not the native source.
            b.texture_scale = 0.02;
            b.texture = Texture::new(193, 191, vec![19313; 193 * 191]);
        }
        let mut stroke = Stroke::new(b, Tool::Brush, INK, 157);
        let mut sheet = Sheet::new();
        if case != 0 { stroke.enable_opening_replay(); }
        let points = [down(), moved()];
        stroke.push_batch_into(&points[..if case == 4 { 2 } else { 1 }], &mut sheet, &mut Vec::new());
        drop(stroke);
        assert!(sheet.table.iter().flatten().next().is_some());
        assert!(sheet.table.iter().flatten().all(|b| matches!(&b.0, DisplayBlock::Strong(_))));
        assert!(render(&sheet.original, &sheet.table) == sheet.pixels);
    }
}
