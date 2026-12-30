//! Compare the actual batched API with a serial pen, including each
//! published intermediate image, the recorded dabs and the real release.
use super::*;

mod wet;

fn scattered(high: bool, size: f32, paper: bool, count: u32, scatter: f32) -> Brush {
    Brush {
        count,
        scatter,
        scatter_both: true,
        pressure_opacity: true,
        flat_deposit: false,
        flow: 0.52,
        flow_jitter: 0.21,
        size_jitter: 0.13,
        opacity: 0.79,
        ..brush(size, paper)
    }.for_precision(high)
}

fn turns() -> Vec<InkPoint> {
    (0..39).map(|i| {
        let t = i as f32 * 0.27;
        InkPoint::new(38.71 + 56.2 * t.sin(), 26.32 + 28.7 * (2. * t).cos(),
            0.16 + 0.8 * (0.89 * t).sin().abs(), i * 4167)
    }).collect()
}

fn exercise(surface: &mut impl Surface, b: &Brush, seed: u64, batch: bool,
    outgoing: &mut Vec<Dab>, points: &[InkPoint], mut check: impl FnMut(&[Dab], Vec<Color>),
) -> Option<InkPoint> {
    let mut pen = Stroke::new(b.clone(), Tool::Brush, INK, seed);
    if batch { assert!(pen.can_batch()); }
    let mut start = 0;
    for stop in [1, 6, 20, 23, 24, 32] {
        if start == 20 { pen.start_segment(); }
        let group = &points[start..stop];
        if batch { pen.push_batch_into(group, surface, outgoing); }
        else { for &p in group { pen.push_into(p, surface, outgoing); } }
        check(outgoing, pixels(surface));
        start = stop;
    }
    let up = InkPoint::new(52.31, 39.79, 0., 190123);
    if batch {
        pen.finish_batch_at_into(&points[start..], up, surface, outgoing)
    } else {
        for &p in &points[start..] { pen.push_into(p, surface, outgoing); }
        pen.finish_at_into(up, surface, outgoing)
    }
}

fn pixels(surface: &impl Surface) -> Vec<Color> {
    let [w, h] = surface.size();
    (0..h).flat_map(|y| (0..w).map(move |x| surface.row(x, y)[0])).collect()
}

fn check_packets(a: &mut impl Surface, b: &mut impl Surface, brush: &Brush, seed: u64, mode: Kernel) {
    let points = turns();
    let mut snapshots = Vec::new();
    let (mut prior, mut now) = (Vec::new(), Vec::new());
    let end = exercise(a, brush, seed, false, &mut prior, &points, |marks, output| {
        snapshots.push((marks.len(), output));
    });
    let mut expected = snapshots.into_iter();
    let actual = with_kernel(mode, || exercise(b, brush, seed, true, &mut now, &points, |marks, output| {
        let (len, old) = expected.next().unwrap();
        assert_eq!(marks, &prior[..len]);
        assert!(old == output, "changed packet ending at {len} dabs");
    }));
    assert!(expected.next().is_none() && !prior.is_empty());
    assert_eq!(actual, end);
    assert_eq!(prior, now);
    assert!(pixels(a) == pixels(b));
}

fn blank(span: usize) -> Grid {
    let mut grid = Grid::blank(span);
    grid.pixels = (0..W*H).map(pigment).collect();
    grid.mask = Some((0..W*H).map(|i| pigment(i + 19)[3]).collect());
    grid
}

#[test]
fn scatter_packet_preserves_streams_masked_overlap_gaps_and_partial_packets() {
    for high in [false, true] {
        for (paper, count, scatter, classic) in [
            (false, 4, 0., false), (true, 3, 0.22, false),
            (false, 1, 0.71, true), (true, 12, 0.32, true),
        ] {
            let mut b = scattered(high, 133.7, paper, count, scatter);
            b.document_per_pixel = 1.;
            b.stabilization = 0.;
            b.classic_random = classic;
            b.spacing = 0.14;
            if classic { b.flow = 0.0039; }
            for seed in [17, 20270107] {
                check_packets(&mut blank(11), &mut blank(29), &b, seed, Kernel::Current);
            }
        }
    }
}

#[test]
fn scatter_packet_rejects_tangent_and_pigment_dependencies() {
    with_kernel(Kernel::Current, || {
        for case in 0..10 {
            let mut b = scattered(true, 512., true, 4, 0.4);
            match case {
                0 => b.scatter_both = false,
                1 => b.scatter = 1.91,
                2 => b.airbrush_hz = 17.,
                3 => b.wetness = 0.001,
                4 => b.follow_direction = true,
                5 => b.dual = Some(DualTip::default()),
                6 => b.color_pickup = 0.27,
                7 => b.sample_lower = true,
                8 => b.follow_initial = true,
                _ => b.hue_jitter = 0.03,
            }
            assert!(!Stroke::new(b, Tool::Brush, INK, 2).can_batch());
        }
    });
}

fn paint_batches(g: &mut impl Surface, b: &Brush, pts: &[InkPoint], packet: usize)
    -> (Vec<Dab>, u128)
{
    let (&up, mut points) = pts.split_last().unwrap();
    let mut dabs = Vec::new();
    let mut pen = Stroke::new(b.clone(), Tool::Brush, INK, 17);
    let clock = Instant::now();
    while points.len() > packet {
        pen.push_batch_into(&points[..packet], g, &mut dabs);
        points = &points[packet..];
    }
    pen.finish_batch_at_into(points, up, g, &mut dabs);
    (dabs, clock.elapsed().as_nanos())
}

#[test]
#[ignore = "serial vs grouped dry scatter, release only"]
fn paired_scatter_packet() {
    let pts = packet_fixture();
    let base: Vec<_> = (0..WIDTH*HEIGHT).map(pigment).collect();
    for high in [false, true] {
        for (size, paper, count, scatter) in [
            (176., false, 1, 0.52), (256., false, 4, 0.24), (384., true, 3, 0.31),
        ] {
            let b = scattered(high, size, paper, count, scatter);
            for packet in [7, 49] {
                let name = format!("scatter_packet size={size} paper={paper} count={count} scatter={scatter} high={high} packet={packet}");
                pair(&name, [Kernel::SerialScatter, Kernel::Current], &base, |g| {
                    paint_batches(g, &b, &pts, packet)
                });
            }
        }
    }
}
