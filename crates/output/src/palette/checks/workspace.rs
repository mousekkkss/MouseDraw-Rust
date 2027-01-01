//! Mirror the Studio delivery path. Its single job can be admitted even
//! if its reservation exceeds the device's concurrent working-set target.
use super::*;
use crate::palette::bounded::PASSES;
use mousedraw_workset::{Load, Priority, Scheduler};

fn export(pool: &Scheduler, doc: &Document, budget: usize) -> Result<(u8, Vec<u8>)> {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("scheduled.png");
    let dest = Destination::File(path.clone());
    let doc = doc.clone();
    let settings = Settings { indexed: true, ..Default::default() };
    let plan = Plan::new(&doc, Batch { settings, ..Default::default() })?;
    let result = pool.submit(Priority::Background, budget, move |ctx| {
        PASSES.with(|n| n.set(0));
        let report = deliver(&dest, &doc, &plan, budget, ctx, |_, _, _| {})?;
        assert_eq!(report.count, 1);
        Ok(PASSES.with(std::cell::Cell::get))
    })?.join();
    if result.is_err() {
        assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 0);
    }
    Ok((result?, std::fs::read(path).unwrap()))
}

#[test]
fn large_indexed_delivery_honours_device_warning_and_recovers_under_the_same_hard_limit() {
    let cap = 512 << 20;
    let pool = Scheduler::new(1, 4, cap).unwrap();
    let mut doc = Document::new(16384, 448, Depth::Sixteen).unwrap();
    doc.paper = None;
    doc.active_mut().pixels.row_mut(5, 13, 16384)[0] = [171, 3701, 3198, 53197];
    let (mode, normal) = export(&pool, &doc, cap).unwrap();
    assert_eq!(mode, 0);
    // 7 Mi pixels. The original path needs over 62 MiB, the one-pass
    // option over 49 MiB, and the streamed path stays under 48 MiB.
    for (mib, expected) in [(96, 0), (56, 1), (48, 2), (1, 2)] {
        pool.set_parallel_limits(Some((mib << 20, 1)));
        let (mode, result) = export(&pool, &doc, cap).unwrap();
        assert_eq!(mode, expected);
        limits::identical(&normal, &result);
    }
    // A target may be missed, a hard operation limit must never be raised.
    assert_eq!(export(&pool, &doc, 16 << 20).unwrap_err(), LIMIT);
    pool.set_parallel_limits(None);
    pool.adapt(Load { low_memory: true, ..Default::default() });
    let (mode, warned) = export(&pool, &doc, cap).unwrap();
    assert_eq!(mode, 2);
    limits::identical(&normal, &warned);
    pool.adapt(Load::default());
    let (mode, recovered) = export(&pool, &doc, cap).unwrap();
    assert_eq!(mode, 0);
    assert_eq!(normal, recovered);
    assert_eq!(pool.stats().memory_limit, cap);
}
