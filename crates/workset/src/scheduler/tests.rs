use super::*;
use std::sync::mpsc::channel;

const LIMIT: Duration = Duration::from_secs(5);

#[test]
fn admission_rejects_in_order_and_drops_captures_outside_the_queue_lock() {
    struct Capture(Arc<Shared>, mpsc::Sender<Option<u64>>);
    impl Drop for Capture {
        fn drop(&mut self) {
            let rejected = self.0.queue.try_lock().ok().map(|q| q.rejected);
            let _ = self.1.send(rejected);
        }
    }

    // Hold the only worker outside the mutex for a deterministic try_lock.
    let pool = Scheduler::new(1, 1, 8).unwrap();
    let (ready, running) = channel();
    let (release, gate) = channel();
    let active = pool.submit(Priority::Interactive, 8, move |_| {
        ready.send(()).unwrap();
        gate.recv_timeout(LIMIT).map_err(|_| "gate timeout".to_owned())
    }).unwrap();
    running.recv_timeout(LIMIT).unwrap();
    let pending = pool.submit(Priority::Idle, 1, |_| Ok(37u64)).unwrap();
    let (notice, dropped) = channel();
    for (cost, reason, rejected) in [(9, OVER_BUDGET, 1), (1, FULL, 2)] {
        let capture = Capture(Arc::clone(pool.shared()), notice.clone());
        let result = pool.submit(Priority::Idle, cost, move |_| {
            drop(capture);
            Ok(99u64)
        });
        assert_eq!(result.err().unwrap(), reason);
        assert_eq!(dropped.recv_timeout(LIMIT).unwrap(), Some(rejected));
    }
    let s = pool.stats();
    assert_eq!((s.running_bytes, s.queued, s.rejected, s.cancelled), (8, 1, 2, 0));
    release.send(()).unwrap();
    active.join().unwrap();
    assert_eq!(pending.join().unwrap(), 37);
    assert_eq!(pool.stats().completed, 2);
}

#[test]
fn typed_replies_preserve_ticket_identity_and_signal_only_published_results() {
    let pool = Scheduler::new(1, 5, 32).unwrap();
    let (ready, running) = channel();
    let (release, gate) = channel();
    let first = pool.submit(Priority::Interactive, 32, move |_| {
        ready.send(()).unwrap();
        gate.recv_timeout(LIMIT).map_err(|_| "gate timeout".to_owned())
    }).unwrap();
    running.recv_timeout(LIMIT).unwrap();

    // The running job predates registration. Its result, a detached
    // receiver and a queued cancellation must never wake this listener.
    let (notify, events) = channel();
    let shared = Arc::downgrade(pool.shared());
    pool.on_completion(Arc::new(move || {
        let shared = shared.upgrade().unwrap();
        let stats = shared.queue.try_lock().ok().map(|q| q.stats());
        let _ = notify.send(stats);
    }));
    pool.submit(Priority::Interactive, 8, |_| Ok(1u32)).unwrap().detach();
    let cancelled = pool.submit(Priority::Interactive, 8, |_| Ok(2u32)).unwrap();
    let mut live = pool.submit(Priority::Interactive, 9, |ctx| {
        Ok((ctx.priority, Arc::clone(&ctx.flag)))
    }).unwrap();
    let mut last = pool.submit(Priority::Save, 12, |_| Err::<u32, _>("expected".into())).unwrap();
    cancelled.cancel();
    assert_eq!(cancelled.join().unwrap_err(), CANCELLED);
    release.send(()).unwrap();
    first.join().unwrap();
    let s = events.recv_timeout(LIMIT).unwrap().unwrap();
    assert_eq!((s.completed, s.cancelled, s.running_bytes, s.queued), (3, 1, 0, 1));
    let (priority, flag) = live.try_take().unwrap().unwrap();
    assert_eq!(priority, Priority::Interactive);
    assert!(Arc::ptr_eq(&flag, &live.flag));
    let s = events.recv_timeout(LIMIT).unwrap().unwrap();
    assert_eq!((s.completed, s.cancelled, s.running_bytes, s.queued), (4, 1, 0, 0));
    assert_eq!(last.try_take().unwrap().unwrap_err(), "expected");
    assert!(events.try_recv().is_err());
}

#[test]
fn queued_read_only_requests_yields_when_it_can_use_them() {
    let mut q = Queue::new(2, 8, 100);
    q.jobs[0].push_back(Job {
        flag: Arc::new(Flag::default()),
        priority: Priority::Interactive,
        bytes: 80,
        run: Box::new(|_| Box::new(|| {})),
    });
    q.running_bytes = 21;
    q.active[2] = 1;
    assert!(q.needs_release(80));
    assert_eq!(q.checkpoint_delay(Priority::Background), 0);
    q.load.thermal = 3;
    assert_eq!(q.checkpoint_delay(Priority::Background), 3);
    q.drawing = true;
    assert_eq!(q.checkpoint_delay(Priority::Background), 4);
    assert_eq!(q.checkpoint_delay(Priority::Interactive), 0);
    q.drawing = false;
    q.load.thermal = 0;
    q.running_bytes = 20;
    assert!(!q.needs_release(80));
    assert_eq!(q.checkpoint_delay(Priority::Idle), 8);
    q.device = Some((16, 1));
    assert!(q.needs_release(80));
    assert_eq!(q.checkpoint_delay(Priority::Idle), 0);
    q.device = None;
    q.workers = 1;
    assert_eq!(q.checkpoint_delay(Priority::Save), 0);
    q.workers = 2;
    q.active[0] = 1;
    assert_eq!(q.checkpoint_delay(Priority::Save), 1);
    q.active = [0; 4];
    q.running_bytes = 0;
    q.device = Some((16, 1));
    assert!(!q.needs_release(80));
}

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
fn mobile_starts_one_worker_but_keeps_a_read_lane_during_a_save() {
    let pool = Scheduler::on_demand(3, 8, 100).unwrap();
    pool.set_parallel_limits(Some((50, 1)));
    assert_eq!(pool.shared().lock().started, 1);
    assert_eq!(pool.stats().workers, 3);
    let (started, running) = channel();
    let (release, gate) = channel();
    let save = pool.submit(Priority::Save, 5, move |_| {
        started.send(()).unwrap();
        gate.recv_timeout(LIMIT).map_err(|_| "save timeout".to_string())
    }).unwrap();
    running.recv_timeout(LIMIT).unwrap();
    let ordinary = pool.submit(Priority::Background, 5, |_| Ok(9)).unwrap();
    assert_eq!(pool.shared().lock().started, 1);
    pool.set_drawing(true);
    let (notify, ready) = channel();
    let urgent = pool.submit(Priority::Interactive, 5, move |_| {
        notify.send(()).unwrap();
        Ok(())
    }).unwrap();
    ready.recv_timeout(LIMIT).unwrap();
    urgent.join().unwrap();
    assert_eq!(pool.shared().lock().started, 2);
    assert!(!ordinary.is_finished());
    release.send(()).unwrap();
    save.join().unwrap();
    pool.set_drawing(false);
    assert_eq!(ordinary.join().unwrap(), 9);
}

#[test]
fn relaxing_a_mobile_limit_releases_already_waiting_work() {
    let pool = Scheduler::on_demand(3, 8, 100).unwrap();
    pool.set_parallel_limits(Some((50, 1)));
    let (started, running) = channel();
    let (release, gate) = channel();
    let save = pool.submit(Priority::Save, 5, move |_| {
        started.send(()).unwrap();
        gate.recv_timeout(LIMIT).map_err(|_| "save timeout".to_string())
    }).unwrap();
    running.recv_timeout(LIMIT).unwrap();
    let (notify, ready) = channel();
    let next = pool.submit(Priority::Background, 5, move |_| {
        notify.send(()).unwrap();
        Ok(())
    }).unwrap();
    assert_eq!(pool.shared().lock().started, 1);
    pool.set_parallel_limits(None);
    ready.recv_timeout(LIMIT).unwrap();
    next.join().unwrap();
    assert_eq!(pool.shared().lock().started, 2);
    release.send(()).unwrap();
    save.join().unwrap();
}

#[test]
fn mobile_worker_reservations_never_exceed_the_interactive_ceiling() {
    assert!(Scheduler::on_demand(0, 4, 50).is_err());
    assert!(Scheduler::on_demand(1, 0, 50).is_err());
    assert!(Scheduler::on_demand(3, 4, 0).is_err());
    let pool = Scheduler::on_demand(3, 8, 100).unwrap();
    let (notify, ready) = channel();
    let mut active = Vec::new();
    for _ in 0..3 {
        let (release, gate) = channel();
        let started = notify.clone();
        let job = pool.submit(Priority::Interactive, 5, move |_| {
            started.send(()).unwrap();
            gate.recv_timeout(LIMIT).map_err(|_| "read timeout".to_string())
        }).unwrap();
        active.push((release, job));
    }
    for _ in 0..3 { ready.recv_timeout(LIMIT).unwrap(); }
    let fourth = pool.submit(Priority::Interactive, 5, |_| Ok(4)).unwrap();
    assert_eq!(pool.shared().lock().started, 3);
    assert_eq!(pool.stats().queued, 1);
    for (release, job) in active {
        release.send(()).unwrap();
        job.join().unwrap();
    }
    assert_eq!(fourth.join().unwrap(), 4);
}

#[test]
fn large_history_uses_expensive_ranges_only_when_free_memory_is_tight() {
    let pool = Scheduler::new(2, 4, 400).unwrap();
    let read = || pool.submit(Priority::Interactive, 1, |ctx| {
        Ok((ctx.cold_read(127), ctx.cold_read(128)))
    }).unwrap().join().unwrap();
    use ColdRead::*;
    assert_eq!(read(), (Heap, Heap));
    pool.set_parallel_limits(Some((128, 1)));
    assert_eq!(read(), (Heap, Mapped));
    for (available_mib, expected) in [(1024, Mapped), (769, Mapped), (768, Tight), (164, Tight), (0, Mapped)] {
        pool.adapt(Load { available_mib, ..Default::default() });
        assert_eq!(read(), (Heap, expected));
    }
    pool.set_parallel_limits(None);
    let compact = || pool.submit(Priority::Interactive, 1, |ctx| {
        Ok(ctx.prefer_compact_tiles())
    }).unwrap().join().unwrap();
    // A large machine under real pressure gets the same safe read path
    // even when there is no permanent compact-device configuration.
    for (free, large) in [(0, Heap), (192, Heap), (129, Tight), (191, Tight),
                          (1, Tight), (192, Heap), (8192, Heap)] {
        pool.adapt(Load { available_mib: free, ..Default::default() });
        assert_eq!(read(), (Heap, large));
        assert_eq!(compact(), large == Tight);
    }
    pool.adapt(Load { thermal: 4, gpu_busy: true, ..Default::default() });
    assert_eq!(read(), (Heap, Heap));
    assert!(!compact());
    pool.adapt(Load { low_memory: true, ..Default::default() });
    assert_eq!(read(), (Heap, Tight));
}

#[test]
fn only_a_lone_urgent_history_writer_can_postpone_a_short_delay() {
    let mut q = Queue::new(2, 8, 100);
    let brief = Duration::from_millis(2);
    let can = |q: &Queue| q.defer_spill_delay(Priority::Save, brief);
    assert!(!can(&q));
    q.load.available_mib = 192;
    assert!(!can(&q));
    q.load.available_mib = 191;
    q.active[1] = 1;
    assert!(can(&q));
    q.load = Load { low_memory: true, target_ms: 8., frame_ms: 8., ..Load::default() };
    for drawing in [true, false] {
        q.drawing = drawing;
        assert!(can(&q));
        assert!(!q.defer_spill_delay(Priority::Save, Duration::from_millis(8)));
        for p in [Priority::Background, Priority::Idle, Priority::Interactive] {
            assert!(!q.defer_spill_delay(p, brief));
        }
        assert_eq!(q.checkpoint_delay(Priority::Save), if drawing { 1 } else { 3 });
        q.load.thermal = 2;
        assert!(!can(&q));
        q.load.thermal = 0;
        q.load.frame_ms = 9.;
        assert!(!can(&q));
        q.load.frame_ms = 8.;
        q.load.gpu_busy = true;
        assert!(!can(&q));
        q.load.gpu_busy = false;
        for p in [Priority::Interactive, Priority::Save] {
            let i = p as usize;
            q.active[i] += 1;
            assert!(!can(&q));
            q.active[i] -= 1;
            q.jobs[i].push_back(Job {
                flag: Arc::new(Flag::default()), priority: p, bytes: 1,
                run: Box::new(|_| Box::new(|| {})),
            });
            assert!(!can(&q));
            q.jobs[i].pop_front();
        }
    }
}
