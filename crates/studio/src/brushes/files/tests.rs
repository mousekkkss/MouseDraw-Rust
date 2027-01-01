use super::*;
use crate::brushes::{Catalogue, Desk};
use std::{
    sync::atomic::{AtomicBool, Ordering},
    thread::{self, JoinHandle},
};

const WAIT: Duration = Duration::from_secs(5);
const LONG: Duration = Duration::from_secs(60);

struct Running(Receiver<()>, JoinHandle<()>);
impl Running {
    fn finished(self) {
        self.0.recv_timeout(WAIT).expect("file consumer did not retire");
        self.1.join().unwrap();
    }
}

fn run(shared: Arc<Shared>, idle: Duration) -> Running {
    let (done, finished) = mpsc::channel();
    let worker = thread::spawn(move || {
        shared.run(idle);
        let _ = done.send(());
    });
    Running(finished, worker)
}

fn start(queue: &Queue, job: Job, idle: Duration) -> Running {
    let mut worker = None;
    queue.submit(job, |shared| {
        worker = Some(run(shared, idle));
        Ok(())
    }).unwrap();
    worker.expect("expected a fresh file consumer")
}

fn parked(queue: &Queue) {
    let gate = queue.shared.lock();
    assert!(!gate.active);
    let ends = gate.parked.as_ref().expect("missing channel endpoints");
    assert!(matches!(ends.jobs.try_recv(), Err(mpsc::TryRecvError::Empty)));
}

fn reuse(_: Arc<Shared>) -> std::io::Result<()> {
    panic!("second file consumer")
}

#[test]
fn no_root_needs_no_thread_and_empty_startup_retires_without_waiting() {
    let cat = Catalogue::new(Path::new(""));
    assert!(!cat.busy());
    parked(&cat.tx);
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("brushes");
    let (queue, replies) = Queue::new(dir.path(), Wake::default());
    for exists in [false, true] {
        if exists { std::fs::create_dir(&path).unwrap(); }
        start(&queue, Job::Load(path.clone()), LONG).finished();
        parked(&queue);
        assert_eq!(path.exists(), exists);
        assert!(matches!(replies.try_recv(), Ok(Reply::Done)));
        assert!(matches!(replies.try_recv(), Err(mpsc::TryRecvError::Empty)));
    }
}

#[test]
fn failed_spawn_does_not_accept_or_replay_a_request() {
    let dir = tempfile::tempdir().unwrap();
    let (queue, replies) = Queue::new(dir.path(), Wake::default());
    let rejected = Job::Import(dir.path().join("rejected.mdbrush"));
    assert!(queue.submit(rejected, |_| Err(std::io::Error::other("refused"))).is_err());
    parked(&queue);
    start(&queue, Job::Load(dir.path().join("missing")), LONG).finished();
    assert!(matches!(replies.try_recv(), Ok(Reply::Done)));
    assert!(matches!(replies.try_recv(), Err(mpsc::TryRecvError::Empty)));
}

#[test]
fn delayed_thread_start_has_exactly_one_consumer() {
    let dir = tempfile::tempdir().unwrap();
    let (queue, replies) = Queue::new(dir.path(), Wake::default());
    let mut launch = None;
    queue.submit(Job::Load(dir.path().join("missing")), |shared| {
        launch = Some(shared);
        Ok(())
    }).unwrap();
    // Spawn succeeded, but the OS has not yet scheduled the thread.
    queue.submit(Job::Import(dir.path().join("missing.mdbrush")), reuse).unwrap();
    run(launch.unwrap(), Duration::ZERO).finished();
    parked(&queue);
    assert!(matches!(replies.try_recv(), Ok(Reply::Done)));
    assert!(matches!(replies.try_recv(), Ok(Reply::Error(_))));
    assert!(matches!(replies.try_recv(), Ok(Reply::Done)));
}

#[test]
fn idle_expiry_and_restart_preserve_three_reply_slots_and_old_order() {
    let dir = tempfile::tempdir().unwrap();
    let (queue, replies) = Queue::new(dir.path(), Wake::default());
    let scan = || Job::Load(dir.path().join("missing"));
    start(&queue, scan(), LONG).finished();
    start(&queue, Job::Import(dir.path().join("missing.mdbrush")), Duration::from_millis(2)).finished();
    parked(&queue);
    {
        let gate = queue.shared.lock();
        let prior = &gate.parked.as_ref().unwrap().replies;
        assert!(matches!(prior.try_send(Reply::Done), Err(mpsc::TrySendError::Full(_))));
    }
    // The next thread cannot bypass the old Done, Error, Done or obtain a
    // new reply budget. Draining the first packet permits exactly one send.
    let new = start(&queue, scan(), LONG);
    assert!(matches!(replies.recv_timeout(WAIT), Ok(Reply::Done)));
    new.finished();
    assert!(matches!(replies.try_recv(), Ok(Reply::Error(_))));
    for _ in 0..2 { assert!(matches!(replies.try_recv(), Ok(Reply::Done))); }
    assert!(matches!(replies.try_recv(), Err(mpsc::TryRecvError::Empty)));
    parked(&queue);
}

#[test]
fn burst_after_an_explicit_operation_uses_the_waiting_thread() {
    let dir = tempfile::tempdir().unwrap();
    let (queue, replies) = Queue::new(dir.path(), Wake::default());
    let worker = start(&queue, Job::Import(dir.path().join("absent.mdbrush")), LONG);
    assert!(matches!(replies.recv_timeout(WAIT), Ok(Reply::Error(_))));
    assert!(matches!(replies.recv_timeout(WAIT), Ok(Reply::Done)));
    queue.submit(Job::Load(dir.path().join("empty")), reuse).unwrap();
    worker.finished();
    parked(&queue);
    assert!(matches!(replies.try_recv(), Ok(Reply::Done)));
}

#[test]
fn thirty_two_waiting_jobs_cross_the_last_publication_before_retirement() {
    let dir = tempfile::tempdir().unwrap();
    let wake = Wake::default();
    let armed = Arc::new(AtomicBool::new(false));
    let block = armed.clone();
    let (arrived, waiting) = mpsc::channel();
    let (release, go) = mpsc::channel();
    let go = Mutex::new(go);
    wake.bind(Arc::new(move || {
        if block.swap(false, Ordering::SeqCst) {
            arrived.send(()).unwrap();
            go.lock().unwrap().recv_timeout(WAIT).unwrap();
        }
    }));
    wake.begin();
    armed.store(true, Ordering::SeqCst);
    let (queue, replies) = Queue::new(dir.path(), wake);
    let scan = || Job::Load(dir.path().join("missing"));
    let worker = start(&queue, scan(), LONG);
    // Pause after Done is visible but before the worker checks for retirement.
    waiting.recv_timeout(WAIT).unwrap();
    assert!(matches!(replies.try_recv(), Ok(Reply::Done)));
    for i in 0..32 {
        let job = if i % 2 == 0 { Job::Import(dir.path().join("missing.mdbrush")) } else { scan() };
        queue.submit(job, reuse).unwrap();
    }
    assert!(queue.submit(scan(), reuse).is_err());
    release.send(()).unwrap();
    for _ in 0..16 {
        assert!(matches!(replies.recv_timeout(WAIT), Ok(Reply::Error(_))));
        for _ in 0..2 { assert!(matches!(replies.recv_timeout(WAIT), Ok(Reply::Done))); }
    }
    worker.finished();
    parked(&queue);
    assert!(matches!(replies.try_recv(), Err(mpsc::TryRecvError::Empty)));
}

#[test]
#[cfg(panic = "unwind")]
fn interrupted_publication_disconnects_before_wake_and_recovery_does_not_replay() {
    let mut desk = Desk::new(PathBuf::new(), false, None);
    let dir = tempfile::tempdir().unwrap();
    let armed = Arc::new(AtomicBool::new(false));
    let fail = armed.clone();
    // Keep the injected failure confined to the file queue, independent of
    // any other background services a Desk may also be running.
    let wake = Arc::new(Wake::default());
    (desk.catalogue.tx, desk.catalogue.rx) = Queue::new(dir.path(), wake.as_ref().clone());
    let weak = Arc::downgrade(&wake);
    let (notify, events) = mpsc::channel();
    wake.bind(Arc::new(move || {
        weak.upgrade().unwrap().begin();
        if fail.swap(false, Ordering::SeqCst) {
            // Interrupt the consumer after its first packet, before Done.
            std::panic::resume_unwind(Box::new(()));
        }
        let _ = notify.send(());
    }));
    events.try_recv().unwrap(); // bind
    armed.store(true, Ordering::SeqCst);
    desk.catalogue.post(Job::Import(dir.path().join("absent.mdbrush")));
    events.recv_timeout(WAIT).unwrap(); // OnDisconnect
    assert_eq!(desk.catalogue.pending, 1);
    desk.receive_brushes();
    assert!(!desk.catalogue.busy());
    assert!(desk.catalogue.status.contains("中断"));
    parked(&desk.catalogue.tx);
    desk.catalogue.post(Job::Load(dir.path().join("empty")));
    events.recv_timeout(WAIT).unwrap();
    desk.receive_brushes();
    assert!(!desk.catalogue.busy());
    assert!(matches!(desk.catalogue.rx.try_recv(), Err(mpsc::TryRecvError::Empty)));
}
