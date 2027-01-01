use super::*;
use super::super::pacing::{Pacing, Work, prefix_us};

fn sample(n: usize) -> InkPoint {
    InkPoint::new(10.25 + n as f32 * 3.25, 20.25 + (n % 7) as f32,
        0.45 + (n % 11) as f32 * 0.04, 1_000 + n as u64 * 4167)
}

fn spec() -> StrokeSpec {
    let brush = Brush {
        shape: mousedraw_ink::Program::Pencil.shape(),
        size: 19., opacity: 0.82, spacing: 0.11, stabilization: 0.,
        ..Default::default()
    };
    StrokeSpec { tool: Tool::Brush, seed: 81, color: [4124, 24573, 58123, 65535], brush }
}

#[test]
fn cost_follows_the_worker_not_the_render_clock() {
    let mut pace = Pacing::default();
    let budget = prefix_us(120.);
    assert_eq!(budget, 4000);
    assert_eq!(pace.chunk(20, budget, true), 8);
    pace.observe(1, Duration::from_secs(5));
    assert_eq!(pace.chunk(20, budget, true), 8);
    pace.observe(8, Duration::from_micros(240));
    assert_eq!(pace.chunk(20, budget, true), 20);
    pace.observe(4, Duration::from_millis(16));
    assert_eq!(pace.chunk(20, budget, true), 7);
    assert_eq!(pace.chunk(10, budget, true), 4);
    assert_eq!(pace.chunk(1000, budget, true), 334);
    assert_eq!(pace.chunk(5, budget, true), 5);
    assert_eq!(pace.chunk(0, budget, true), 0);
}

#[test]
fn display_rate_and_observed_cost_bound_prefixes_at_both_depths() {
    let mut pace = Pacing::default();
    assert_eq!(pace.chunk(20, prefix_us(240.), false), 20);
    assert_eq!(prefix_us(480.), 2000);
    assert_eq!(prefix_us(24.), 6000);
    pace.observe(10, Duration::from_millis(4));
    for sixteen in [false, true] {
        assert_eq!(pace.chunk(20, prefix_us(60.), sixteen), 20);
        assert_eq!(pace.chunk(20, prefix_us(120.), sixteen), 10);
        assert_eq!(pace.chunk(20, prefix_us(240.), sixteen), 7);
    }
}

fn percentile(durations: &[u64], p: usize) -> u64 {
    let mut values = durations.to_vec();
    values.sort_unstable();
    values[(values.len() * p).div_ceil(100) - 1]
}

// Exercise the real sender, adoption and 16-bit editor with a deterministic
// two-slot mailbox. Hold both replies across a simulated scheduling stall.
// All times below are simulated, including the 120 Hz submission clock.
fn delayed(legacy: bool, gaps: bool, lifted: bool, both: bool) -> [u64; 5] {
    const COUNT: usize = 37;
    const PERIOD: u64 = 4167;
    let lift = sample(COUNT);
    let origin = Instant::now();
    let mut editor = Editor::new(Document::new(160, 48, Depth::Sixteen).unwrap());
    let mut direct = Editor::new(editor.doc().clone());
    let mut worker = Editor::new(editor.doc().clone());
    let (tx, inbox) = sync_channel(2);
    let (reply, rx) = sync_channel(2);
    let mut paint = Paint::with_lane(Some(Lane { tx, rx, redirect: None }));
    paint.legacy_dispatch = legacy;
    paint.action_results = Some(ActionResults::default());
    let mut timing = Timing::default();
    assert!(direct.begin(spec()));
    assert!(paint.start(&mut editor, spec(), sample(0)));
    direct.push(sample(0));
    let is_gap = |n| gaps && matches!(n, 5 | 12 | 13 | 17 | 28 | 36);
    for i in 1..COUNT {
        if is_gap(i) {
            direct.start_segment();
            paint.resume_segment(&mut editor, sample(i));
        } else {
            paint.point(&mut editor, sample(i));
        }
        direct.push(sample(i));
    }
    assert_eq!((paint.trails[0].sent, paint.trails[0].in_flight), (5, 2));
    let released = COUNT as u64 * PERIOD;
    if lifted {
        paint.release_at(&mut editor, lift, origin + Duration::from_micros(released));
    }
    assert!(direct.end_at(lift));
    let mut now = released;
    let mut offset = 0;
    let mut latencies = vec![];
    let mut count = 0;
    while paint.busy() {
        let batch = inbox.try_recv().unwrap();
        assert_eq!(batch.offset, offset);
        assert!(batch.points.iter().copied().eq((offset..offset + batch.points.len()).map(sample)));
        let through = offset + batch.points.len();
        assert_eq!(batch.gaps, (offset..through).filter(|i| is_gap(*i)).collect::<Vec<_>>());
        assert_eq!(batch.end, if lifted { through == COUNT } else { offset == COUNT });
        assert_eq!(batch.up, batch.end.then_some(lift));
        if let Some(init) = batch.init {
            assert_eq!(offset, 0);
            assert!(worker.begin(init.1));
        }
        for (n, point) in batch.points.iter().enumerate() {
            if batch.gaps.contains(&(offset + n)) { worker.start_segment(); }
            worker.push(*point);
        }
        let sealed = batch.up.map(|up| worker.end_at(up));
        let started = origin + Duration::from_micros(now);
        now += 120 + batch.points.len() as u64 * 1750;
        let shown = now.div_ceil(8333) * 8333;
        for i in offset..through {
            latencies.push(shown - i as u64 * PERIOD);
        }
        let work = Some(Work {
            submitted: started, started,
            #[cfg(feature = "diagnostics")]
            lift_suffix: None,
        });
        let packet = Packet { refused: false, id: batch.id, ack: through, work, sealed,
            pixels: worker.doc().current_plane().clone(), change: worker.take_change(),
            completed: origin + Duration::from_micros(now) };
        assert!(reply.try_send(packet).is_ok());
        if !both || count > 0 {
            paint.poll(&mut editor, &mut timing);
        }
        if count == 1 {
            assert_eq!(paint.trails[0].sent, COUNT, "do not defer the tail to another frame");
        }
        if !lifted && !batch.end && through == COUNT {
            paint.release_at(&mut editor, lift, origin + Duration::from_micros(now));
        }
        offset = through;
        count += 1;
        assert!(count <= COUNT);
    }
    assert_eq!((offset, paint.committed, paint.backlog()), (COUNT, 1, 0));
    let actions = paint.action_results.unwrap();
    assert_eq!(actions.strokes.len(), 1);
    let recorded = &actions.strokes[0].1;
    assert!(recorded.points.iter().copied().eq((0..=COUNT).map(sample)));
    assert!(recorded.release);
    for y in 0..48 {
        for x in 0..160 {
            assert_eq!(editor.doc().current_plane().pixel(x,y), direct.doc().current_plane().pixel(x,y));
        }
    }
    assert!(editor.undo());
    assert!(!editor.can_undo() && editor.doc().current_plane().is_empty());
    [percentile(&latencies, 50), percentile(&latencies, 95), percentile(&latencies, 99),
        now - released, count as u64]
}

#[test]
fn simulated_delayed_16bit_two_slot_delivery() {
    for gaps in [false, true] {
        for (lifted, both) in [(false, true), (false, false), (true, true), (true, false)] {
            let old = delayed(true, gaps, lifted, both);
            let paced = delayed(false, gaps, lifted, both);
            println!("SIMULATED slow 16-bit; gaps={gaps} lifted={lifted} both={both}; [submit_p50_us,submit_p95_us,submit_p99_us,drain_us,packets] whole={old:?} adaptive={paced:?}");
            if both && !lifted {
                assert!(paced[1] < old[1] && paced[2] < old[2]);
                assert_eq!(paced[3], old[3] + 120);
                assert_eq!(paced[4], old[4] + 1);
            } else {
                assert_eq!(paced, old);
            }
        }
    }
}
