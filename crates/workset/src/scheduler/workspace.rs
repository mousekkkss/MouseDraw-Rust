use super::*;

fn target(pool: &Scheduler) -> Option<usize> {
    let cap = pool.stats().memory_limit;
    pool.submit(Priority::Background, cap, |ctx| Ok(ctx.preferred_workspace()))
        .unwrap().join().unwrap()
}

#[test]
fn solitary_job_observes_steady_and_transient_limits_without_changing_admission() {
    let cap = 512 << 20;
    let pool = Scheduler::new(1, 4, cap).unwrap();
    assert_eq!(Context::standalone().preferred_workspace(), None);
    assert_eq!(Context::from_stop(Arc::default()).preferred_workspace(), None);
    assert_eq!(target(&pool), None);
    for mib in [48, 96, 160, 256, 384] {
        pool.set_parallel_limits(Some((mib << 20, 1)));
        assert_eq!(target(&pool), Some(mib << 20));
        assert_eq!(pool.stats().memory_limit, cap);
    }
    pool.adapt(Load { low_memory: true, ..Default::default() });
    assert_eq!(target(&pool), Some(48 << 20));
    pool.adapt(Load::default());
    assert_eq!(target(&pool), Some(384 << 20));
    pool.set_parallel_limits(None);
    for (available_mib, expected) in [(191, Some(48 << 20)), (192, None), (0, None)] {
        pool.adapt(Load { available_mib, ..Default::default() });
        assert_eq!(target(&pool), expected);
    }
    pool.adapt(Load { thermal: 3, gpu_busy: true, ..Default::default() });
    assert_eq!(target(&pool), None);
    pool.adapt(Load { low_memory: true, ..Default::default() });
    assert_eq!(target(&pool), Some(48 << 20));
    pool.set_memory_limit(24 << 20);
    assert_eq!(target(&pool), Some(24 << 20));
    assert!(pool.submit(Priority::Background, (24 << 20) + 1, |_| Ok(())).is_err());
}
