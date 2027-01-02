//! A real 4096 px byte-target contact over two clipped 128-row bands.
//! Preserve unrounded pigment and the independent opacity ceiling here.
use super::*;
use crate::Dab;

fn brush() -> Brush {
    Brush { size: 4096., contact: Contact::Standard, ..material() }.at_contact(Tool::Brush, false)
}

struct Bands([Sheet; 2]);

impl Bands {
    fn new() -> Self { Self([Sheet::new(), Sheet::new()]) }
    fn check(&self, truth: &Self) {
        for (a, b) in self.0.iter().zip(&truth.0) { assert!(a.pixels == b.pixels); }
    }
}

impl Surface for Bands {
    fn size(&self) -> [u32; 2] { [EDGE, 2 * EDGE] }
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
        for sheet in &mut self.0 { sheet.finish_opening(); }
    }
    fn project_coat(&mut self, x: u32, y: u32, n: usize) -> Option<&mut [Color]> {
        let sheet = &mut self.0[(y / EDGE) as usize];
        let start = (y % EDGE * EDGE + x) as usize;
        let dst = &mut sheet.pixels[start..start + n];
        dst.copy_from_slice(&sheet.original[start..start + n]);
        Some(dst)
    }
}

fn pressure_from(y: u32, draw: impl FnOnce()) {
    struct Reset(u32);
    impl Drop for Reset {
        fn drop(&mut self) { DEFER_AFTER_Y.set(self.0); }
    }
    let _reset = Reset(DEFER_AFTER_Y.replace(y));
    draw();
}

fn mixed(pen: &mut Stroke, screen: &mut Bands, point: InkPoint) -> [Table; 2] {
    pen.enable_standard_display();
    let mut marks = Vec::new();
    // A warning inside row 1 can only defer the second complete band.
    pressure_from(1, || pen.push_batch_into(&[point], screen, &mut marks));
    assert_eq!(marks.len(), 1);
    for (i, sheet) in screen.0.iter().enumerate() {
        assert!(sheet.pixels != sheet.original && sheet.table.iter().any(Option::is_some));
        for block in sheet.table.iter().flatten() {
            assert_eq!(block.lease_opening().is_some(), i == 0);
            assert_eq!(block.expired_opening(), i == 1);
        }
    }
    screen.0.each_ref().map(|s| s.table.clone())
}

#[test]
fn standard4096_only_a_fresh_single_stamp_skips_register_reads() {
    use crate::raster::coated::FRESH_STANDARD;

    // Revisit the same block on this row, then on the next 31 rows.
    // Each 11-pixel piece still addresses previously untouched cells.
    struct Split(Sheet);
    impl Surface for Split {
        fn size(&self) -> [u32; 2] { self.0.size() }
        fn row(&self, x: u32, y: u32) -> &[Color] { self.0.row(x, y) }
        fn row_mut(&mut self, x: u32, y: u32) -> &mut [Color] { self.0.row_mut(x, y) }
        fn baseline_row(&self, x: u32, y: u32) -> Option<&[Color]> { self.0.baseline_row(x, y) }
        fn has_baseline(&self) -> bool { true }
        fn immutable_pickup(&self) -> bool { true }
        fn unmasked_layer(&self) -> bool { true }
        fn share_coats(&self) -> bool { true }
        fn coated_span(&self, x: u32, _: u32) -> Option<usize> { Some(11.min(W - x as usize)) }
        fn publish_coat(&mut self, key: [u32; 2], table: Table) -> bool {
            self.0.publish_coat(key, table)
        }
    }

    let b = brush();
    let first = Dab { x: 55.5, radius: 2048., flow: 0.63, ceiling: 0.79, ..pressure::stamp() };
    let second = Dab { x: 451.5, flow: 0.42, ceiling: 0.13, ..first };
    let mut writer = pressure::raster();
    let mut reference = Raster { memory: StrokeMemory::tracked(), ..Default::default() };
    let (mut image, mut gold) = (Split(Sheet::new()), Sheet::new());
    for (i, dab) in [first, second].into_iter().enumerate() {
        // Even a repeated hint must not clear the first deposit.
        writer.opening_replay = true;
        FRESH_STANDARD.set(0);
        pressure_from(EDGE, || writer.coated_packet(&mut image, &b, INK, 157, &[dab], false));
        assert_eq!(FRESH_STANDARD.replace(0), if i == 0 { W * W } else { 0 });
        reference.coated_packet(&mut gold, &b, INK, 157, &[dab], false);
        assert_eq!(FRESH_STANDARD.get(), 0);
        assert!(!writer.memory.refused() && image.0.pixels == gold.pixels);
        assert_eq!(writer.pages.len(), 16);
        for (key, page) in writer.pages.iter() {
            assert!(page.channels() == reference.pages[key].channels());
        }
    }
    let mut combined = pressure::raster();
    let mut both = Sheet::new();
    combined.coated_packet(&mut both, &b, INK, 157, &[first, second], false);
    assert_eq!(FRESH_STANDARD.replace(0), 0);
    assert!(both.pixels == gold.pixels);
}

#[test]
fn standard4096_mixed_bands_match_ordered_ink_and_an_expired_reader() {
    for terminal in [false, true] {
        let mut pen = Stroke::new(brush(), Tool::Brush, INK, 157);
        let memory = pen.track_memory();
        let mut scalar = Stroke::new(brush(), Tool::Brush, INK, 157).scalar_reference();
        let (mut screen, mut gold) = (Bands::new(), Bands::new());
        scalar.push(down(), &mut gold);
        let first = gold.0.each_ref().map(|s| s.pixels.clone());
        let old = mixed(&mut pen, &mut screen, down());
        screen.check(&gold);
        let block = old[0][0].as_ref().unwrap();
        let reader = block.lease_opening().unwrap();
        let DisplayBlock::First { opening, .. } = &block.0 else { unreachable!() };
        let recipe = Arc::downgrade(opening);
        let points = [moved(), InkPoint::new(1123.25, 171., 0.52, 16668)];
        let up = InkPoint::new(1499.75, 121., 0., 20835);
        let (mut marks, mut truth) = (Vec::new(), Vec::new());
        for p in points { scalar.push_into(p, &mut gold, &mut truth); }
        if !terminal {
            pen.push_batch_into(&points, &mut screen, &mut marks);
            screen.check(&gold);
            assert_eq!(marks, truth);
        }
        let tail = if terminal { &points[..] } else { &[] };
        let end = scalar.finish_at_into(up, &mut gold, &mut truth);
        assert_eq!(pen.finish_batch_at_into(tail, up, &mut screen, &mut marks), end);
        assert!(marks.len() > 1 && !memory.refused());
        assert_eq!(marks, truth);
        screen.check(&gold);
        assert!(!block.expired_opening());
        runs::check(&old[0], &screen.0[0].original, &first[0]);
        drop(reader);
        for (i, s) in screen.0.iter_mut().enumerate() {
            s.table = Default::default();
            stale(&old[i], &s.original, &first[i]);
            runs::check(&old[i], &s.original, &first[i]);
        }
        drop(old);
        assert!(recipe.upgrade().is_none());
    }
}

#[test]
fn standard4096_stationary_lift_adopts_only_live_blocks_after_an_empty_move() {
    let b = Brush { angle: 0., ..brush() };
    let point = InkPoint::new(-1983.75, 141.25, 1., 0);
    let short = InkPoint { pressure: 0.23, time_us: 4167, ..point };
    let up = InkPoint { pressure: 0., time_us: 8334, ..point };
    let mut gold = Bands::new();
    let mut scalar = Stroke::new(b.clone(), Tool::Brush, INK, 157).scalar_reference();
    scalar.push(point, &mut gold);
    assert!(scalar.push(short, &mut gold).is_empty() && scalar.finish_at(up, &mut gold).is_empty());
    for batch in [false, true] {
        let mut pen = Stroke::new(b.clone(), Tool::Brush, INK, 157);
        let memory = pen.track_memory();
        let mut screen = Bands::new();
        let old = mixed(&mut pen, &mut screen, point);
        let mut marks = Vec::new();
        pen.push_batch_into(&[short], &mut screen, &mut marks);
        assert!(marks.is_empty());
        if batch {
            pen.finish_batch_at_into(&[], up, &mut screen, &mut marks).unwrap();
        } else {
            pen.finish_at_into(up, &mut screen, &mut marks).unwrap();
        }
        assert!(marks.is_empty() && !memory.refused());
        screen.check(&gold);
        for (i, s) in screen.0.iter_mut().enumerate() {
            assert_eq!(s.handovers, 1);
            assert_eq!(s.pixels[124], s.original[124]);
            assert!(s.pixels[124][3] == 0 && s.pixels[124][0] != 0);
            if i == 0 {
                verify_handoff(s, &old[i], &s.pixels);
            } else {
                assert!(s.table.iter().flatten().all(CoatBlock::expired_opening));
            }
            s.table = Default::default();
            stale(&old[i], &s.original, &s.pixels);
        }
    }
}

#[test]
fn standard4096_zero_word_does_not_raise_the_next_real_deposit() {
    // A single 32px block straddles the transition from full coverage to
    // a positive alpha of just 1. At 1/4 flow the latter rounds to zero.
    // Set explicit dab ceilings here: pressure_opacity drives flow.
    let b = Brush {
        angle: 0., ratio: 1., flow: 0.25,
        tip: Texture::colored(256, 64, (0..256 * 64).map(|i| {
            [44321, 2223, 37187, if i % 256 < 128 { 65535 } else { 1 }]
        }).collect()),
        texture: Texture::new(17, 17, vec![65535; 17 * 17]),
        ..brush()
    };
    let high = Dab {
        x: 48.5, y: 64.5, angle: 0., radius: 2048., ratio: 1.,
        flow: 0.25, ceiling: 1., ..pressure::stamp()
    };
    let low = Dab { x: 450.5, ceiling: 0.16, ..high };
    for terminal in [false, true] {
        let mut worker = pressure::raster();
        let mut control = Raster { memory: StrokeMemory::tracked(), ..Default::default() };
        let (mut image, mut gold) = (Sheet::new(), Sheet::new());
        pressure_from(0, || worker.coated_packet(&mut image, &b, INK, 157, &[high], false));
        control.coated_packet(&mut gold, &b, INK, 157, &[high], false);
        let old = image.table.clone();
        let before = gold.pixels.clone();
        assert!(image.pixels == before && old.iter().flatten().all(CoatBlock::expired_opening));
        assert!(pressure::implicit(&worker.pages[&(1, 0)]));
        for (key, page) in worker.pages.iter() {
            let mut expanded = page.snapshot().unwrap();
            expanded.thaw(&worker.memory).unwrap();
            assert!(expanded.channels() == control.pages[key].channels());
        }
        let (colors, peaks) = control.pages[&(1, 0)].channels();
        let peaks = peaks.unwrap();
        assert!(colors[0][3] > 0 && peaks[0] > 0);
        assert_eq!((colors[31], peaks[31]), ([0; 4], 0));
        assert_eq!(before[63], image.original[63]);
        worker.coated_packet(&mut image, &b, INK, 157, &[low], terminal);
        control.coated_packet(&mut gold, &b, INK, 157, &[low], terminal);
        assert!(!worker.memory.refused() && !control.memory.refused());
        assert!(image.pixels == gold.pixels && image.pixels[63] != before[63]);
        if !terminal {
            let (colors, peaks) = worker.pages[&(1, 0)].channels();
            let peaks = peaks.unwrap();
            assert!(colors[31][3] > 0 && peaks[31] > 0 && peaks[31] < peaks[0]);
            for (key, page) in worker.pages.iter() {
                assert!(page.channels() == control.pages[key].channels());
            }
        }
        stale(&old, &image.original, &before);
        runs::check(&old, &image.original, &before);
    }
}

#[test]
fn standard4096_display_is_not_a_generic_replay_switch() {
    for b in [
        Brush { size: 4095., ..brush() },
        Brush { contact: Contact::Fine, ..brush() },
        Brush { paper: None, ..brush() },
    ] {
        let mut pen = Stroke::new(b.clone(), Tool::Brush, INK, 157);
        let (mut image, mut gold) = (Sheet::new(), Sheet::new());
        pen.enable_standard_display();
        pressure_from(0, || pen.push_batch_into(&[down()], &mut image, &mut Vec::new()));
        drop(pen);
        Stroke::new(b, Tool::Brush, INK, 157).scalar_reference().push(down(), &mut gold);
        assert!(image.pixels == gold.pixels && image.pixels != image.original);
        assert!(image.table.iter().any(Option::is_some));
        assert!(image.table.iter().flatten().all(|b| matches!(&b.0, DisplayBlock::Strong(_))));
    }
}
