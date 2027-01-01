//! Two independent checkerboard owners. Retain the complete first display
//! and its A16 words while each owner makes its own pressure decisions.
use super::*;
use crate::MultiplyMask;
use std::cell::Cell;
use std::ops::Range;

const WIDTH: u32 = 267;
const HEIGHT: u32 = 173;

#[derive(Clone)]
struct Frame {
    pixels: Arc<Vec<Color>>,
    weights: Arc<Vec<u16>>,
}

struct Panel {
    owner: Option<(u32, bool)>,
    pressure: [bool; 2],
    probes: Cell<[usize; 2]>,
    mask: Option<MultiplyMask>,
    base: Vec<Color>,
    live: Frame,
}

impl Panel {
    fn new(owner: Option<(u32, bool)>, pressure: [bool; 2]) -> Self {
        let base: Vec<_> = (0..WIDTH * HEIGHT).map(|i| {
            let v = (i as u16).wrapping_mul(41729);
            [!v, v.rotate_right(5), v, [0, 1, 31999, 65535][i as usize % 4]]
        }).collect();
        let live = Frame {
            pixels: Arc::new(base.clone()),
            weights: Arc::new(vec![0; base.len()]),
        };
        Self { owner, pressure, probes: Cell::new([0; 2]), mask: None, base, live }
    }

    fn owns(&self, x: u32, y: u32) -> bool {
        self.owner.is_none_or(|(edge, odd)| ((x / edge ^ y / edge) & 1 != 0) == odd)
    }

    fn span(&self, x: u32, y: u32) -> Range<usize> {
        let at = (y * WIDTH + x) as usize;
        let edge = self.owner.map_or(EDGE, |(e, _)| e.min(EDGE));
        at..at + (WIDTH - x).min(edge - x % edge) as usize
    }

    fn check(&self, view: &Frame, serial: &Frame) {
        for i in 0..self.base.len() {
            let owned = self.owns(i as u32 % WIDTH, i as u32 / WIDTH);
            assert_eq!(view.pixels[i], if owned { serial.pixels[i] } else { self.base[i] });
            assert_eq!(view.weights[i], if owned { serial.weights[i] } else { 0 });
        }
    }

    // The writer is gone. Reconstruct only this owner's 128px tables,
    // including all zeros beyond the clipped right and bottom edges.
    fn check_mask(&self, first: &Frame) {
        let mask = self.mask.as_ref().unwrap();
        let mut row = [0u16; W];
        let [r, g, b] = mask.rgb();
        for y in (0..HEIGHT).step_by(W) {
            for x in (0..WIDTH).step_by(W) {
                if !self.owns(x, y) { continue; }
                let origin = mask.origin([x / EDGE, y / EDGE]).unwrap();
                for dy in 0..EDGE {
                    row.fill(0x7fff);
                    mask.project(origin, dy as usize * W, &mut row);
                    for (dx, &a) in row.iter().enumerate() {
                        if x + dx as u32 >= WIDTH || y + dy >= HEIGHT {
                            assert_eq!(a, 0);
                            continue;
                        }
                        let at = ((y + dy) * WIDTH + x) as usize + dx;
                        assert_eq!(a, first.weights[at]);
                        let color = crate::blend::blend(self.base[at], [r, g, b, a], 65535, Blend::Multiply);
                        assert_eq!(color, first.pixels[at]);
                    }
                }
            }
        }
    }
}

impl Surface for Panel {
    fn size(&self) -> [u32; 2] { [WIDTH, HEIGHT] }
    fn row(&self, x: u32, y: u32) -> &[Color] { &self.live.pixels[self.span(x, y)] }
    fn row_mut(&mut self, x: u32, y: u32) -> &mut [Color] {
        assert!(self.owns(x, y));
        let span = self.span(x, y);
        &mut Arc::make_mut(&mut self.live.pixels)[span]
    }
    fn baseline_row(&self, x: u32, y: u32) -> Option<&[Color]> {
        Some(&self.base[self.span(x, y)])
    }
    fn has_baseline(&self) -> bool { true }
    fn immutable_pickup(&self) -> bool { true }
    fn unmasked_layer(&self) -> bool { true }
    fn recover_multiply(&self) -> bool { true }
    fn share_coats(&self) -> bool { true }
    fn publish_coat(&mut self, _: [u32; 2], _: Table) -> bool { panic!("partitioned RGB") }
    fn coated_span(&self, x: u32, y: u32) -> Option<usize> { Some(self.span(x, y).len()) }
    fn tight_multiply(&self, bytes: usize) -> bool {
        // Both size probes use their original minima on this small viewport.
        assert!(bytes == 4 << 20 || bytes == 2 << 20);
        let i = usize::from(bytes == 2 << 20);
        let mut probes = self.probes.get();
        probes[i] += 1;
        self.probes.set(probes);
        self.pressure[i]
    }
    fn terminal_multiply_mask(&mut self, mask: MultiplyMask) {
        assert!(self.mask.replace(mask).is_none());
    }
    fn update_multiply(&mut self, x: u32, y: u32, _: [u16; 3], src: &[u16], touched: &[bool]) -> bool {
        assert!(self.owns(x, y));
        let span = self.span(x, y);
        assert!(src.len() <= span.len() && touched.len() == src.len());
        let dst = &mut Arc::make_mut(&mut self.live.weights)[span];
        for ((w, &a), &mark) in dst.iter_mut().zip(src).zip(touched) {
            if mark { *w = a; }
        }
        // Observe the actual weight updates and independently let the
        // regular brush compositor write RGBA via the guarded row_mut.
        false
    }
}

#[test]
fn each_half_can_keep_or_decline_the_opening_and_the_terminal_mask_independently() {
    for (gap, opacity, probes) in [
        (false, 0.79, [[true, true], [true, true]]),
        (true, 0.001, [[true, true], [false, true]]),
        (true, 0.35, [[true, false], [true, true]]),
    ] {
        let b = Brush { opacity, ..brush() };
        let start = [down(), InkPoint::new(58., 64., 0.71, 4167)];
        let tail = [
            InkPoint::new(if gap { -175. } else { 175. }, 61., 0.73, 8334),
            InkPoint::new(264., 122., 0.83, 12501),
            InkPoint::new(582., 45., 0.31, 16668),
        ];
        let up = InkPoint::new(919., 165., 0., 20835);
        let mut scalar = Stroke::new(b.clone(), Tool::Brush, INK, 157).scalar_reference();
        let mut gold = Panel::new(None, [false; 2]);
        let mut full = Stroke::new(b.clone(), Tool::Brush, INK, 157);
        let mut serial = Panel::new(None, [false; 2]);
        let mut expected = Vec::new();
        let mut hints = Vec::new();
        for p in start { scalar.push_into(p, &mut gold, &mut expected); }
        full.push_batch_into(&start, &mut serial, &mut hints);
        assert_eq!(expected.len(), 1);
        assert_eq!(hints, expected);
        assert!(serial.live.pixels == gold.live.pixels);
        let first = serial.live.clone();
        if gap { scalar.start_segment(); full.start_segment(); }
        for p in tail { scalar.push_into(p, &mut gold, &mut expected); }
        let end = scalar.finish_at_into(up, &mut gold, &mut expected);
        assert_eq!(full.finish_batch_at_into(&tail, up, &mut serial, &mut hints), end);
        assert_eq!(hints, expected);
        assert_eq!(expected[1].break_before, gap);
        assert!(serial.live.pixels == gold.live.pixels && serial.live.pixels != first.pixels);
        for (odd, pressure) in [false, true].into_iter().zip(probes) {
            let mut pen = Stroke::new(b.clone(), Tool::Brush, INK, 157);
            assert!(pen.partition_image(EDGE, odd));
            let memory = pen.track_memory();
            let mut panel = Panel::new(Some((EDGE, odd)), pressure);
            let mut dabs = Vec::new();
            pen.push_batch_into(&start, &mut panel, &mut dabs);
            assert_eq!(panel.probes.get(), [1, 0]);
            let held = panel.live.clone();
            panel.check(&held, &first);
            if gap { pen.start_segment(); }
            assert_eq!(pen.finish_batch_at_into(&tail, up, &mut panel, &mut dabs), end);
            assert_eq!(dabs, expected);
            assert!(!memory.refused());
            assert_eq!(panel.probes.get(), [1, usize::from(pressure[0])]);
            assert_eq!(panel.mask.is_some(), pressure[0] && pressure[1]);
            panel.check(&panel.live, &serial.live);
            panel.check(&held, &first);
            if panel.mask.is_some() { panel.check_mask(&held); }
        }
    }
}

#[test]
fn partitioned_implicit_blocks_preserve_uncapped_words_and_thaw_on_motion() {
    let b = Brush { opacity: 0.001, ..brush() };
    let first = Dab { x: 119.25, y: 70.75, ..mark(&b) };
    let moved = Dab { x: 198.125, angle: -0.37, ..first };
    let mut full = Raster::default();
    let mut serial = Panel::new(None, [false; 2]);
    full.coated_packet(&mut serial, &b, INK, 157, &[first], false);
    let mut halves = [false, true].map(|odd| {
        let partition = Some((EDGE, odd));
        let mut writer = Raster { partition, memory: StrokeMemory::tracked(), ..Default::default() };
        let mut panel = Panel::new(partition, [true; 2]);
        writer.coated_packet(&mut panel, &b, INK, 157, &[first], false);
        assert!(!writer.pages.is_empty());
        panel.check(&panel.live, &serial.live);
        for (&key, page) in writer.pages.iter() {
            assert!(panel.owns(key.0 * SIDE as u32, key.1 * SIDE as u32));
            let Some(saved @ Stored::Stamp { .. }) = &page.frozen else { panic!("explicit coverage") };
            let raw = saved.expand(&writer.memory).unwrap();
            let expected = &full.pages[&key].read_mono().unwrap().alpha;
            assert!(raw.peaks.is_none() && &raw.mono.unwrap().alpha == expected);
        }
        (writer, panel)
    });
    assert_eq!(halves[0].0.pages.len() + halves[1].0.pages.len(), full.pages.len());
    for (dab, last) in [(moved, false), (first, true)] {
        full.coated_packet(&mut serial, &b, INK, 157, &[dab], last);
        for (writer, panel) in &mut halves {
            writer.coated_packet(panel, &b, INK, 157, &[dab], last);
            panel.check(&panel.live, &serial.live);
            assert!(panel.mask.is_none() && !writer.memory.refused());
            if !last { assert!(writer.pages.values().any(|page| page.frozen.is_none())); }
        }
    }
}

#[test]
fn only_4096_multiply_on_a_128_grid_can_request_a_partition_mask() {
    for (edge, size, rgb) in [
        (32, 4096., false), (64, 4096., false), (256, 4096., false),
        (128, 3072., false), (128, 4095., false), (128, 4096., true),
    ] {
        let b = Brush { size, ..if rgb { material() } else { brush() } };
        let partition = Some((edge, false));
        let mut writer = Raster {
            partition, opening_replay: true, memory: StrokeMemory::tracked(), ..Default::default()
        };
        let mut panel = Panel::new(partition, [true; 2]);
        let first = mark(&b);
        writer.coated_packet(&mut panel, &b, INK, 157, &[first], false);
        assert!(!writer.pages.is_empty() && writer.pages.values().all(|p| p.frozen.is_none()));
        writer.coated_packet(&mut panel, &b, INK, 157, &[first], true);
        assert_eq!(panel.probes.get(), [0, 0]);
        assert!(panel.mask.is_none() && !writer.memory.refused());
    }
}
