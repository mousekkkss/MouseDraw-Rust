use super::*;

struct Snapshot<'a, T> {
    image: &'a mut T,
    before: &'a [Color],
    complete: bool,
}

impl<T: Surface> Surface for Snapshot<'_, T> {
    fn size(&self) -> [u32; 2] { self.image.size() }
    fn row(&self, x: u32, y: u32) -> &[Color] { self.image.row(x, y) }
    fn row_mut(&mut self, x: u32, y: u32) -> &mut [Color] { self.image.row_mut(x, y) }
    fn mask(&self, x: u32, y: u32) -> Option<&[u16]> { self.image.mask(x, y) }
    fn alpha_lock(&self) -> bool { self.image.alpha_lock() }
    fn mask_paint(&self) -> bool { self.image.mask_paint() }
    fn has_baseline(&self) -> bool { true }
    fn immutable_pickup(&self) -> bool { self.complete }
    fn baseline_row(&self, x: u32, y: u32) -> Option<&[Color]> {
        // A partial snapshot still covers the origin. A single successful
        // probe must never be taken as proof of availability for the page.
        if !self.complete && x >= 16 { return None; }
        let w = self.size()[0] as usize;
        let begin = y as usize * w + x as usize;
        Some(&self.before[begin..(y as usize + 1) * w])
    }
}

fn wet_brush(high: bool, size: f32, paper: bool, mix: bool) -> Brush {
    let mut b = Brush {
        spacing: 0.116,
        wetness: if mix { 0.47 } else { 0. },
        color_pickup: if mix { 0.53 } else { 0. },
        dilution: if mix { 0.09 } else { 0. },
        pickup_blur: 0.21,
        pressure_opacity: true,
        opacity: 0.79,
        flow: 0.63,
        hue_jitter: 0.042,
        contact: if high { Contact::Fine } else { Contact::Standard },
        ..brush(size, paper)
    };
    b.controls.wet_edges = Some(WetEdges { strength: 0.79, width: 0.12 });
    b.controls.deposition = Some(Deposition { adhesion: 0.13, glaze: 0.64 });
    b.for_precision(high)
}

#[test]
fn wet_packet_preserves_baseline_pickup_glaze_and_masks_through_reversal() {
    for high in [false, true] {
        for (paper, mix, complete) in [
            (false, false, true), (false, true, true), (true, true, true), (true, true, false),
        ] {
            let mut a = blank(19);
            let mut b = blank(19);
            let mut tool = wet_brush(high, 38.7, paper, mix);
            tool.document_per_pixel = 1.;
            tool.stabilization = 0.;
            tool.spacing = 0.28;
            let original = a.pixels.clone();
            check_packets(
                &mut Snapshot { image: &mut a, before: &original, complete },
                &mut Snapshot { image: &mut b, before: &original, complete },
                &tool, 5705, Kernel::Current,
            );
            assert!(a.writes > 0 && b.writes > 0);
            if complete {
                assert!(b.writes < a.writes, "unbatched output on a complete snapshot");
            } else {
                assert_eq!(b.writes, a.writes);
            }
        }
    }
}

#[test]
fn wet_packet_early_flush_at_one_page_keeps_gaps_and_lift_exact() {
    for high in [false, true] {
        let mut a = blank(13);
        let mut b = a.clone();
        let mut tool = wet_brush(high, 46.7, true, true);
        tool.document_per_pixel = 1.;
        tool.stabilization = 0.;
        tool.spacing = 0.24;
        let original = a.pixels.clone();
        check_packets(
            &mut Snapshot { image: &mut a, before: &original, complete: true },
            &mut Snapshot { image: &mut b, before: &original, complete: true },
            &tool, 517, Kernel::TinyWetBudget,
        );
        assert_eq!(a.writes, b.writes);
        assert!(a.writes > 0);
        // No snapshot at all: the row journal must observe every write.
        let mut a = blank(9);
        let mut b = a.clone();
        check_packets(&mut a, &mut b, &tool, 584, Kernel::Current);
        assert_eq!(a.writes, b.writes);
    }
}

#[test]
fn wet_packet_keeps_nonlocal_replays_and_active_pickup_sources_serial() {
    with_kernel(Kernel::Current, || {
        for case in 0..8 {
            let mut b = wet_brush(true, 92., false, true);
            let mut tool = Tool::Brush;
            match case {
                0 => b.controls.wet_edges = None,
                1 => b.symmetry = Symmetry::X,
                2 => b.taper_end = 12.,
                3 => b.sample_lower = true,
                4 => b.controls.closed_fill = true,
                5 => b.follow_initial = true,
                6 => tool = Tool::Smudge,
                _ => tool = Tool::Eraser,
            }
            assert!(!Stroke::new(b, tool, INK, 17).can_batch(), "case={case}");
        }
    });
}

#[test]
#[ignore = "ordered wet pickup plus edge-transfer delivery, release only"]
fn paired_wet_packet() {
    let pts = packet_fixture();
    let mut base: Vec<_> = (0..WIDTH*HEIGHT).map(pigment).collect();
    for (i, p) in base.iter_mut().enumerate() {
        if (i % WIDTH / 128 + i / WIDTH / 128) % 5 == 0 { *p = [0;4]; }
    }
    for high in [false, true] {
        for (size, paper, mix) in [
            (92., false, true), (192., false, false), (256., true, true),
        ] {
            let b = wet_brush(high, size, paper, mix);
            for packet in [6, 49] {
                let label = format!("wet_packet size={size} high={high} paper={paper} mix={mix} packet={packet}");
                pair(&label, [Kernel::SerialWet, Kernel::Current], &base, |g| {
                    let mut snapshot = Snapshot { image: g, before: &base, complete: true };
                    paint_batches(&mut snapshot, &b, &pts, packet)
                });
            }
        }
    }
}

mod scales;
