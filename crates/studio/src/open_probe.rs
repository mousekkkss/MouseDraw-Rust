//! Single-use trace, enabled only by a synthetic Android instrumentation launch.
//! Capture fixed milestone names and monotonic time only, never paths or pixels.
use std::{
    fs::File,
    io::Write,
    path::Path,
    sync::{Mutex, OnceLock, atomic::{AtomicBool, Ordering}},
    time::Instant,
};

struct Trace {
    start: Instant,
    sink: Mutex<File>,
    ready: AtomicBool,
    installed: AtomicBool,
    shown: AtomicBool,
}

static TRACE: OnceLock<Trace> = OnceLock::new();

pub fn start(data: &Path, android: bool) {
    if !android || !cfg!(all(target_os = "android", target_arch = "x86_64")) ||
        !data.join("open.synthetic").is_file() { return; }
    if let Ok(file) = File::create_new(data.join("open.trace")) {
        let _ = TRACE.set(Trace {
            start: Instant::now(), sink: Mutex::new(file),
            ready: false.into(), installed: false.into(), shown: false.into(),
        });
        event("created");
    }
}

pub fn event(label: &'static str) {
    if let Some(t) = TRACE.get() {
        if label == "installed" { t.installed.store(true, Ordering::Release); }
        if let Ok(mut file) = t.sink.lock() {
            let _ = writeln!(file, "{label} {}", t.start.elapsed().as_micros());
        }
    }
}

pub fn presented(gallery: bool, ready: bool) {
    if let Some(t) = TRACE.get() {
        if gallery && ready && !t.ready.swap(true, Ordering::Relaxed) {
            event("card");
        }
        if !gallery && t.installed.load(Ordering::Acquire) && !t.shown.swap(true, Ordering::Relaxed) {
            event("presented");
        }
    }
}
