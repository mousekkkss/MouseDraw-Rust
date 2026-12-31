use super::*;
use std::sync::mpsc::channel;

const LIMIT: Duration = Duration::from_secs(5);

#[test]
fn queued_history_can_follow_a_save_during_continuous_input() {
    let pool = Scheduler::new(3, 5, 120).unwrap();
    pool.set_drawing(true);
    let (release, gate) = channel();
    let (ready, running) = channel();
    let active = pool.submit(Priority::Save, 40, move |_| {
        ready.send(()).unwrap();
        gate.recv_timeout(LIMIT).map_err(|_| "timed out".to_owned())
    }).unwrap();
    running.recv_timeout(LIMIT).unwrap();
    let still_idle = pool.submit(Priority::Idle, 2, |_| Ok(0)).unwrap();
    let history = pool.submit(Priority::Idle, 3, |ctx| Ok(ctx.priority)).unwrap();
    let first = pool.submit(Priority::Save, 1, |_| Ok(1)).unwrap();
    assert!(history.promote_pending_save());
    assert!(!history.promote_pending_save());
    assert!(!first.promote_pending_save());
    assert_eq!(pool.stats().queued_by_priority, [0, 2, 0, 1]);
    assert_eq!(pool.submit(Priority::Interactive, 1, |_| Ok(5)).unwrap().join().unwrap(), 5);
    release.send(()).unwrap();
    active.join().unwrap();
    assert_eq!(first.join().unwrap(), 1);
    assert_eq!(history.join().unwrap(), Priority::Save);
    assert!(!still_idle.is_finished());
    still_idle.cancel();
    assert!(!still_idle.promote_pending_save());
}

#[test]
fn a_device_hint_serializes_large_jobs_without_rejecting_or_cancelling_them() {
    let pool = Scheduler::new(5, 12, 100).unwrap();
    assert_eq!(pool.stats().background_limit, 4);
    let (release, gate) = channel();
    let (ready, rx) = channel();
    let first = pool.submit(Priority::Background, 40, move |ctx| {
        ready.send(ctx.prefer_compact_tiles()).unwrap();
        gate.recv_timeout(LIMIT).map_err(|_| "等待超时".into())
    }).unwrap();
    assert!(!rx.recv_timeout(LIMIT).unwrap());
    // Both operations were already admitted when the platform sample arrived.
    let (continue_read, wait_read) = channel();
    let (reading, got_read) = channel();
    let read = pool.submit(Priority::Interactive, 80, move |ctx| {
        reading.send(ctx.prefer_compact_tiles()).unwrap();
        wait_read.recv_timeout(LIMIT).map_err(|_| "等待超时".into())
    }).unwrap();
    pool.set_parallel_limits(Some((32, 1)));
    let save = pool.submit(Priority::Save, 10, |_| Ok(123)).unwrap();
    let s = pool.stats();
    assert_eq!((s.memory_limit, s.parallel_limit, s.background_limit), (100, 32, 1));
    assert_eq!((s.running_bytes, s.queued), (40, 2));
    release.send(()).unwrap();
    first.join().unwrap();
    assert!(got_read.recv_timeout(LIMIT).unwrap());
    let s = pool.stats();
    assert_eq!((s.running_bytes, s.queued, s.cancelled, s.rejected), (80, 1, 0, 0));
    // Restore the normal ceiling while the large interactive job is running.
    pool.set_parallel_limits(None);
    assert_eq!(save.join().unwrap(), 123);
    continue_read.send(()).unwrap();
    read.join().unwrap();
    assert_eq!(pool.stats().parallel_limit, 100);
    assert!(!Context::standalone().prefer_compact_tiles());
}

#[test]
fn speculative_preparation_and_ordinary_work_share_the_smaller_ceiling() {
    let pool = Scheduler::new(4, 12, 100).unwrap();
    pool.set_parallel_limits(Some((20, 2)));
    pool.set_drawing(true);
    let idle = pool.prepare_if_spare(11, |_| Ok(())).unwrap();
    assert_eq!(pool.stats().queued_by_priority, [0, 0, 0, 1]);
    drop(idle);
    let (ready, rx) = channel();
    let (release, gate) = channel();
    let first = pool.submit(Priority::Interactive, 12, move |_| {
        ready.send(()).unwrap();
        gate.recv_timeout(LIMIT).map_err(|_| "等待超时".into())
    }).unwrap();
    rx.recv_timeout(LIMIT).unwrap();
    let second = pool.submit(Priority::Save, 9, |_| Ok(())).unwrap();
    let enough = pool.submit(Priority::Interactive, 8, |_| Ok(1)).unwrap();
    assert_eq!(enough.join().unwrap(), 1);
    assert_eq!((pool.stats().running_bytes, pool.stats().queued), (12, 1));
    release.send(()).unwrap();
    first.join().unwrap();
    second.join().unwrap();
    pool.set_memory_limit(10);
    assert_eq!(pool.stats().parallel_limit, 10);
    assert!(pool.submit(Priority::Interactive, 11, |_| Ok(())).is_err());
}

#[test]
fn next_interaction_can_prepare_during_ui_cooldown_but_not_take_the_reserve() {
    let pool = Scheduler::new(2, 2, 32).unwrap();
    pool.set_drawing(true);
    let idle = pool.submit(Priority::Idle, 1, |_| Ok(())).unwrap();
    let (tx, ready) = channel();
    let (release, gate) = channel();
    let work = pool.prepare_if_spare(8, move |ctx| {
        tx.send(ctx.priority).unwrap();
        gate.recv_timeout(LIMIT).map_err(|_| "等待超时".into())
    }).unwrap();
    assert_eq!(ready.recv_timeout(LIMIT).unwrap(), Priority::Interactive);
    let extra = pool.prepare_if_spare(1, |_| Ok(())).unwrap();
    assert_eq!(pool.stats().queued_by_priority, [0, 0, 0, 2]);
    assert!(pool.prepare_if_spare(1, |_| Ok(())).is_err());
    let (signal, delivered) = channel();
    let restore = pool.submit(Priority::Interactive, 24, move |_| {
        signal.send(()).unwrap();
        Ok(())
    }).unwrap();
    delivered.recv_timeout(LIMIT).unwrap();
    restore.join().unwrap();
    release.send(()).unwrap();
    work.join().unwrap();
    assert_eq!(pool.stats().queued_by_priority, [0, 0, 0, 2]);
    drop((extra, idle));
}

#[test]
fn preparation_stays_idle_under_pressure_or_with_one_worker() {
    for (workers, thermal, bytes) in [(1, 0, 1), (3, 2, 1), (3, 0, 17)] {
        let pool = Scheduler::new(workers, 2, 32).unwrap();
        pool.set_drawing(true);
        pool.adapt(Load { thermal, ..Default::default() });
        let pending = pool.prepare_if_spare(bytes, |_| Ok(())).unwrap();
        assert_eq!(pool.stats().queued_by_priority, [0, 0, 0, 1]);
        drop(pending);
        assert_eq!(pool.stats().queued, 0);
    }
}

#[test]
fn full_queue_still_accepts_interactive_and_orders_ready_work() {
    let pool = Scheduler::new(1, 3, 32).unwrap();
    let (entered, start) = channel();
    let (release, gate) = channel();
    let first = pool
        .submit(Priority::Interactive, 32, move |_| {
            entered.send(()).unwrap();
            gate.recv_timeout(LIMIT).map_err(|_| "等待超时".into())
        })
        .unwrap();
    start.recv_timeout(LIMIT).unwrap();
    let (tx, rx) = channel();
    let work = |priority: Priority| {
        let tx = tx.clone();
        pool.submit(priority, 1, move |_| {
            tx.send(priority).unwrap();
            Ok(())
        })
    };
    let idle = work(Priority::Idle).unwrap();
    let background = work(Priority::Background).unwrap();
    let save = work(Priority::Save).unwrap();
    assert!(work(Priority::Background).is_err());
    let interactive = work(Priority::Interactive).unwrap();
    assert!(work(Priority::Interactive).is_err());
    assert_eq!(pool.stats().queued_by_priority, [1, 1, 1, 1]);
    assert_eq!(pool.stats().rejected, 2);
    release.send(()).unwrap();
    first.join().unwrap();
    for expected in [
        Priority::Interactive,
        Priority::Save,
        Priority::Background,
        Priority::Idle,
    ] {
        assert_eq!(rx.recv_timeout(LIMIT).unwrap(), expected);
    }
    for ticket in [interactive, save, background, idle] {
        ticket.join().unwrap();
    }
    assert_eq!(pool.stats().completed, 5);
}

#[test]
fn cancellation_reclaims_waiting_slots_and_shrinking_the_limit_never_strands_a_ticket() {
    let pool = Scheduler::new(2, 1, 32).unwrap();
    pool.set_drawing(true);
    let mut ticket = pool.submit(Priority::Idle, 16, |_| Ok(18)).unwrap();
    assert!(ticket.try_take().is_none());
    ticket.cancel();
    assert_eq!(ticket.try_take().unwrap().unwrap_err(), CANCELLED);
    assert!(ticket.try_take().is_none());
    let impossible = pool.submit(Priority::Background, 24, |_| Ok(())).unwrap();
    pool.set_memory_limit(8);
    assert_eq!(impossible.join().unwrap_err(), CANCELLED);
    assert!(pool.submit(Priority::Save, 9, |_| Ok(())).is_err());
    drop(pool.submit(Priority::Background, 8, |_| Ok(())).unwrap());
    assert_eq!(pool.stats().cancelled, 3);
    assert_eq!(pool.stats().queued, 0);
    let save = pool.submit(Priority::Save, 8, |_| Ok(123)).unwrap();
    assert_eq!(save.join().unwrap(), 123);
}

#[test]
fn concurrent_reservations_never_exceed_the_hard_budget() {
    let pool = Scheduler::new(4, 4, 10).unwrap();
    let (tx, rx) = channel();
    let mut gates = Vec::new();
    let mut tickets = Vec::new();
    for i in 0_usize..3 {
        let (open, gate) = channel();
        gates.push(open);
        let tx = tx.clone();
        tickets.push(
            pool.submit(Priority::Interactive, 5, move |_| {
                tx.send(i).unwrap();
                gate.recv_timeout(LIMIT).map_err(|_| "等待超时".into())
            })
            .unwrap(),
        );
    }
    let first = rx.recv_timeout(LIMIT).unwrap();
    let second = rx.recv_timeout(LIMIT).unwrap();
    assert_eq!(pool.stats().running_bytes, 10);
    assert_eq!(pool.stats().queued, 1);
    assert!(rx.try_recv().is_err());
    gates[first].send(()).unwrap();
    let third = rx.recv_timeout(LIMIT).unwrap();
    gates[second].send(()).unwrap();
    gates[third].send(()).unwrap();
    for ticket in tickets {
        ticket.join().unwrap();
    }
    assert_eq!(pool.stats().running_bytes, 0);
}

#[test]
fn drawing_reserves_a_lane_and_running_work_observes_cancellation() {
    let pool = Scheduler::new(2, 4, 100).unwrap();
    let (sender, receiver) = channel();
    let (open, gate) = channel();
    let active = pool
        .submit(Priority::Background, 40, move |ctx| {
            sender.send(()).unwrap();
            gate.recv_timeout(LIMIT).unwrap();
            ctx.checkpoint()
        })
        .unwrap();
    receiver.recv_timeout(LIMIT).unwrap();
    pool.set_drawing(true);
    let mut waiting = pool.submit(Priority::Idle, 10, |_| Ok(())).unwrap();
    let pen = pool.submit(Priority::Interactive, 60, |_| Ok(7)).unwrap();
    assert_eq!(pen.join().unwrap(), 7);
    assert!(waiting.try_take().is_none());
    active.cancel();
    open.send(()).unwrap();
    assert_eq!(active.join().unwrap_err(), CANCELLED);
    assert!(waiting.try_take().is_none());
    drop(pool);
    assert_eq!(waiting.join().unwrap_err(), CANCELLED);
}

#[test]
fn recovery_ramps_up_without_wall_clock_sleeps() {
    let at = Instant::now();
    let mut state = Queue::new(8, 16, 4096);
    state.cooling = Some(at);
    for (ms, ordinary, idle) in [
        (0, 0, false),
        (80, 1, false),
        (240, 4, false),
        (600, 7, true),
    ] {
        let lanes = state.lanes(at + Duration::from_millis(ms));
        assert_eq!((lanes.ordinary, lanes.idle), (ordinary, idle));
    }
    state.cooling = None;
    state.load = Load {
        gpu_busy: true,
        ..Default::default()
    };
    assert_eq!(state.lanes(at).ordinary, 4);
    state.load = Load {
        thermal: 5,
        ..Default::default()
    };
    assert!(!state.lanes(at).idle);
    assert_eq!(state.lanes(at).ordinary, 1);
    state.load = Load {
        available_mib: 150,
        ..Default::default()
    };
    assert_eq!(state.lanes(at).ordinary, 1);
    state.load = Load {
        target_ms: 8.3,
        frame_ms: 24.0,
        ..Default::default()
    };
    assert_eq!(state.lanes(at).ordinary, 1);
}

#[test]
fn a_failed_or_panicked_job_does_not_poison_the_worker() {
    let pool = Scheduler::new(1, 2, 10).unwrap();
    let bad = pool
        .submit::<(), _>(Priority::Background, 10, |_| panic!("synthetic error"))
        .unwrap();
    assert!(bad.join().is_err());
    let good = pool.submit(Priority::Save, 10, |_| Ok(42)).unwrap();
    assert_eq!(good.join().unwrap(), 42);
    assert_eq!(pool.stats().running_bytes, 0);
    assert!(Scheduler::new(0, 8, 10).is_err());
    assert!(Scheduler::new(3, 0, 10).is_err());
    assert!(Scheduler::new(1, 4, 0).is_err());
}

#[test]
fn exclusive_compact_load_hint_never_waits_for_busy_or_unavailable_workers() {
    let cap = 48 << 20;
    let pool = Scheduler::new(4, 16, cap).unwrap();
    pool.set_parallel_limits(Some((32 << 20, 1)));
    let mut tickets = Vec::new();
    for i in 0..12 {
        tickets.push(pool.submit(Priority::Interactive, cap, move |_| Ok(i)).unwrap());
    }
    for (i, ticket) in tickets.into_iter().enumerate() {
        assert_eq!(ticket.join().unwrap(), i);
    }
    let q = pool.shared().lock();
    assert!(q.last_decode.is_some());
    assert!(q.exclusive_decode(Priority::Interactive, cap));
    assert!(!q.exclusive_decode(Priority::Save, cap));
    assert!(!q.exclusive_decode(Priority::Interactive, 1 << 20));
    drop(q);
    pool.set_parallel_limits(None);
    assert!(!pool.shared().lock().exclusive_decode(Priority::Interactive, cap));

    let mut state = Queue::new(32, 8, cap);
    state.last_decode = Some(31);
    state.device = Some((32 << 20, 1));
    state.jobs[0].push_back(Job {
        flag: Arc::new(Flag::default()), bytes: cap, priority: Priority::Interactive,
        run: Box::new(|_| Box::new(|| {})),
    });
    assert!(!state.prefer_sleeper(0));
    state.sleeping = 1 << 31;
    assert!(state.prefer_sleeper(0));
    assert!(!state.prefer_sleeper(31));
    state.active[1] = 1;
    assert!(!state.prefer_sleeper(0));
}
