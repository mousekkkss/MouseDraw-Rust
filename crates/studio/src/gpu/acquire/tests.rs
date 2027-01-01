use super::*;
use std::{
    sync::{Mutex, atomic::AtomicUsize, mpsc::Sender},
    thread::ThreadId,
    time::{Duration, Instant},
};

const LIMIT: Duration = Duration::from_secs(10);

fn notifications() -> (Wake, Receiver<ThreadId>) {
    let (tx, rx) = mpsc::channel();
    (Arc::new(move || { let _ = tx.send(thread::current().id()); }), rx)
}

struct Source {
    entered: Sender<ThreadId>,
    permit: Mutex<Receiver<()>>,
    discarded: Sender<ThreadId>,
}

struct Texture(Sender<ThreadId>);
impl Drop for Texture {
    fn drop(&mut self) {
        let _ = self.0.send(thread::current().id());
    }
}

fn blocking(surface: &Source) -> Texture {
    surface.entered.send(thread::current().id()).unwrap();
    surface.permit.lock().unwrap().recv_timeout(LIMIT).unwrap();
    Texture(surface.discarded.clone())
}

fn surface() -> (Arc<Source>, Receiver<ThreadId>, Sender<()>, Receiver<ThreadId>) {
    let (entered, reads) = mpsc::channel();
    let (permit, waiting) = mpsc::channel();
    let (discarded, discarded_on) = mpsc::channel();
    let source = Source { entered, permit: Mutex::new(waiting), discarded };
    (Arc::new(source), reads, permit, discarded_on)
}

#[test]
fn stalled_read_leaves_owner_free_and_never_issues_a_second_read() {
    let owner = thread::current().id();
    let (source, reads, permit, discarded) = surface();
    let (wake, wakes) = notifications();
    let mut lane = Lane::new(true, blocking);
    assert!(lane.acquire(&source, Some(wake.clone()), true).unwrap().is_pending());
    let driver = reads.recv_timeout(LIMIT).unwrap();
    assert_ne!(driver, owner);
    // Simulate input and worker completions while the GPU is stalled. Even
    // a change of policy or callback cannot issue a second surface read.
    for n in 0..256 {
        let notify = (n % 2 == 0).then(|| wake.clone());
        assert!(lane.acquire(&source, notify, n % 3 != 0).unwrap().is_pending());
        assert!(!lane.ready());
    }
    assert!(wakes.try_recv().is_err());
    permit.send(()).unwrap();
    assert_eq!(wakes.recv_timeout(LIMIT).unwrap(), driver);
    assert!(lane.ready());
    let Poll::Ready(frame) = lane.acquire(&source, None, false).unwrap() else { panic!() };
    #[cfg(feature = "device-trial")]
    {
        let [entered, returned] = lane.completed.take().expect("one completed acquire");
        assert!(entered <= returned && returned <= Instant::now());
        assert!(lane.completed.is_none());
    }
    assert!(!lane.ready());
    assert!(discarded.try_recv().is_err());
    drop(frame);
    assert_eq!(discarded.recv_timeout(LIMIT).unwrap(), owner);
    assert_eq!(Arc::strong_count(&source), 1);
    assert!(reads.try_recv().is_err() && wakes.try_recv().is_err());
}

#[test]
fn detach_joins_in_flight_driver_and_discards_on_the_owner_before_window_release() {
    let (source, reads, permit, discarded) = surface();
    let (wake, wakes) = notifications();
    let mut lane = Lane::new(true, blocking);
    assert!(lane.acquire(&source, Some(wake), true).unwrap().is_pending());
    reads.recv_timeout(LIMIT).unwrap();
    let state = lane.worker.as_ref().unwrap().state.clone();
    let driver = thread::spawn(move || {
        let deadline = Instant::now() + LIMIT;
        while state.load(Ordering::Acquire) != STOP && Instant::now() < deadline {
            thread::sleep(Duration::from_millis(1));
        }
        permit.send(()).unwrap();
        assert_eq!(state.load(Ordering::Acquire), STOP);
    });
    drop(lane);
    assert_eq!(discarded.try_recv().unwrap(), thread::current().id());
    assert_eq!(Arc::strong_count(&source), 1);
    assert!(wakes.try_recv().is_err());
    driver.join().unwrap();
}

#[test]
fn resize_retires_unconsumed_texture_before_another_generation_can_start() {
    let (wake, wakes) = notifications();
    let mut lane = Lane::new(true, blocking);
    for _ in 0..3 {
        let (source, reads, permit, discarded) = surface();
        assert!(lane.acquire(&source, Some(wake.clone()), true).unwrap().is_pending());
        let driver = reads.recv_timeout(LIMIT).unwrap();
        permit.send(()).unwrap();
        assert_eq!(wakes.recv_timeout(LIMIT).unwrap(), driver);
        assert!(lane.ready());
        lane.cancel();
        assert_eq!(discarded.try_recv().unwrap(), thread::current().id());
        assert_eq!(Arc::strong_count(&source), 1);
        assert!(!lane.ready() && lane.worker.is_none());
    }
}

fn sequence(count: &AtomicUsize) -> (usize, ThreadId) {
    (count.fetch_add(1, Ordering::Relaxed), thread::current().id())
}

#[test]
fn pressure_missing_waker_and_failed_spawn_use_the_original_owner() {
    let count = Arc::new(AtomicUsize::new(0));
    let (wake, wakes) = notifications();
    let mut lane = Lane::new(true, sequence);
    let owner = thread::current().id();
    assert_eq!(lane.acquire(&count, None, true).unwrap(), Poll::Ready((0, owner)));
    assert_eq!(lane.acquire(&count, Some(wake.clone()), false).unwrap(), Poll::Ready((1, owner)));
    assert!(lane.worker.is_none());
    lane.start(|| Err(io::ErrorKind::OutOfMemory.into()));
    lane.start(|| panic!("worker creation must not retry on every frame"));
    assert_eq!(lane.acquire(&count, Some(wake), true).unwrap(), Poll::Ready((2, owner)));
    assert!(wakes.try_recv().is_err());
}

#[test]
fn consecutive_driver_results_publish_once_and_in_order_without_prefetch() {
    let (wake, wakes) = notifications();
    let count = Arc::new(AtomicUsize::new(0));
    let mut lane = Lane::new(true, sequence);
    let mut driver = None;
    for i in 0..128 {
        assert!(lane.acquire(&count, Some(wake.clone()), true).unwrap().is_pending());
        let current = wakes.recv_timeout(LIMIT).unwrap();
        assert_eq!(*driver.get_or_insert(current), current);
        assert!(lane.ready());
        assert_eq!(lane.acquire(&count, Some(wake.clone()), true).unwrap(), Poll::Ready((i, current)));
        assert_eq!(count.load(Ordering::Relaxed), i + 1);
    }
    assert!(wakes.try_recv().is_err());
}

#[test]
fn surface_errors_reach_the_owner_unchanged_and_panics_wake_recovery() {
    use wgpu::SurfaceError::{Lost, Outdated, Timeout};
    let (wake, wakes) = notifications();
    let count = Arc::new(AtomicUsize::new(0));
    let mut lane = Lane::new(true, |n: &AtomicUsize| -> Result<(), wgpu::SurfaceError> {
        match n.fetch_add(1, Ordering::Relaxed) {
            0 => Err(Timeout),
            1 => Err(Outdated),
            2 => Err(Lost),
            _ => panic!("simulated driver failure"),
        }
    });
    for expected in [Timeout, Outdated, Lost] {
        assert!(lane.acquire(&count, Some(wake.clone()), true).unwrap().is_pending());
        wakes.recv_timeout(LIMIT).unwrap();
        assert_eq!(lane.acquire(&count, None, false).unwrap(), Poll::Ready(Err(expected)));
    }
    assert!(lane.acquire(&count, Some(wake), true).unwrap().is_pending());
    wakes.recv_timeout(LIMIT).unwrap();
    assert!(lane.acquire(&count, None, false).is_err());
    assert_eq!(count.load(Ordering::Relaxed), 4);
    assert!(!lane.ready() && lane.worker.is_none());
}
