//! Single-use trace, enabled only by a synthetic Android instrumentation launch.
//! Capture fixed milestone names and monotonic time only, never paths or pixels.
use std::{
    fs::File,
    io::Write,
    path::Path,
    sync::{Mutex, OnceLock, atomic::{AtomicBool, AtomicUsize, Ordering}},
    time::Instant,
};

struct Trace {
    start: Instant,
    sink: Mutex<File>,
    ready: AtomicBool,
    installed: AtomicBool,
    shown: AtomicBool,
    reported: AtomicBool,
    hold_thumbnail: bool,
    activated: AtomicBool,
    prior: AtomicUsize,
    phase: AtomicUsize,
}

static TRACE: OnceLock<Trace> = OnceLock::new();

pub fn start(data: &Path, android: bool) {
    if !android || !cfg!(all(target_os = "android", target_arch = "x86_64")) ||
        !data.join("open.synthetic").is_file() { return; }
    if let Ok(file) = File::create_new(data.join("open.trace")) {
        let _ = TRACE.set(Trace {
            start: Instant::now(), sink: Mutex::new(file),
            ready: false.into(), installed: false.into(), shown: false.into(),
            reported: false.into(),
            hold_thumbnail: data.join("open.cover").is_file(), activated: false.into(),
            prior: 0.into(), phase: 0.into(),
        });
        event("created");
    }
}

pub fn event(label: &'static str) {
    if let Some(t) = TRACE.get() {
        if label == "activate" { t.activated.store(true, Ordering::Release); }
        if label == "installed" { t.installed.store(true, Ordering::Release); }
        if let Ok(mut file) = t.sink.lock() {
            let _ = writeln!(file, "{label} {}", t.start.elapsed().as_micros());
        }
    }
}

/// A single synthetic worker can be held before decoding, so the emulator
/// can deliberately activate with a cover outstanding. Never block a UI
/// thread. The test fails on timeout even if a later frame would succeed.
pub(super) fn pending_thumbnail() {
    let Some(t) = TRACE.get() else { return; };
    if !t.hold_thumbnail || t.activated.load(Ordering::Acquire) { return; }
    let since = Instant::now();
    event("thumb_hold");
    while !t.activated.load(Ordering::Acquire) {
        if since.elapsed() >= std::time::Duration::from_secs(10) {
            event("thumb_timeout");
            return;
        }
        std::thread::sleep(std::time::Duration::from_millis(4));
    }
}

/// Only the instrumented x86_64 emulator can request smaller *app* tiers.
/// The guest's kernel still enforces its own memory limit. Preserve real
/// critical reports and clamp normal readings from that larger guest.
pub(super) fn app_limit(available: u32, total: u32) -> (u32, u32) {
    let Some(t) = TRACE.get() else { return (available, total); };
    let ceiling = match option_env!("MD_OPEN_TEST_TIER") {
        Some("512") => 512_u32,
        Some("1024") => 1024_u32,
        _ => return (available, total),
    };
    let tier = total.min(ceiling);
    let free = available.min(tier * 2 / 3);
    if !t.reported.swap(true, Ordering::Relaxed)
        && let Ok(mut out) = t.sink.lock()
    {
        let _ = writeln!(out, "app_mib {tier}\nfree_mib {free}");
    }
    (free, tier)
}

pub fn admission(stats: mousedraw_workset::Stats) {
    let Some(trace) = TRACE.get() else { return; };
    let [interactive, save, background, idle] = stats.active_by_priority;
    if let Ok(mut out) = trace.sink.lock() {
        for (key, n) in [
            ("active_read", interactive), ("active_save", save),
            ("active_background", background), ("active_idle", idle),
            ("queued", stats.queued), ("reserved_mib", stats.running_bytes >> 20),
            ("parallel_mib", stats.parallel_limit >> 20),
            ("max_mib", stats.memory_limit >> 20),
        ] {
            let _ = writeln!(out, "{key} {n}");
        }
    }
}

// Keep timings in memory until after the frame has been handed to the surface.
// No device wait or readback on the measured path.
static DRAW: OnceLock<([Instant; 7], Option<mousedraw_composite_gpu::Stats>)> = OnceLock::new();

pub(super) fn drawing(at: [Instant; 7], stats: Option<mousedraw_composite_gpu::Stats>) {
    if TRACE.get().is_some_and(|t| t.installed.load(Ordering::Acquire)
        && !t.shown.load(Ordering::Relaxed))
    {
        let _ = DRAW.set((at, stats));
    }
}

pub fn presented(desk: &crate::desk::Desk, rendered: Instant, submitted: Instant) {
    let Some(t) = TRACE.get() else { return };
    if desk.gallery.open {
        if desk.gallery.probe_ready() && !t.ready.swap(true, Ordering::Relaxed) {
            event("card");
        }
        return;
    }
    if !t.installed.load(Ordering::Acquire) { return; }
    if !t.shown.swap(true, Ordering::Relaxed) {
        let flipped = Instant::now();
        if let Ok(mut out) = t.sink.lock() {
            if let Some((times, stats)) = DRAW.get() {
                let names = ["view_ready", "textures", "tessellated", "refined", "buffers", "encoded", "enqueued"];
                for (name, stamp) in names.into_iter().zip(times) {
                    let _ = writeln!(out, "{name} {}", stamp.duration_since(t.start).as_micros());
                }
                if let Some(s) = stats {
                    for (name, value) in [
                        ("visible", u64::from(s.visible_tiles)),
                        ("composed", u64::from(s.composited_tiles)),
                        ("samples", s.composited_pixels),
                        ("reused", u64::from(s.reused_tiles)),
                        ("uploads", u64::from(s.uploaded_tiles)),
                        ("uploaded_kib", s.upload_bytes >> 10),
                        ("atlas_kib", s.atlas_bytes >> 10),
                        ("resident_kib", s.resident_bytes >> 10),
                        ("batches", u64::from(s.batches)),
                        ("level", u64::from(s.level)),
                    ] {
                        let _ = writeln!(out, "{name} {value}");
                    }
                }
            }
            for (label, at) in [("widgets", rendered), ("submitted", submitted), ("presented", flipped)] {
                let _ = writeln!(out, "{label} {}", at.duration_since(t.start).as_micros());
            }
        }
        verify(desk, false);
    }
    if desk.paint.busy() || desk.editor.drawing() { return; }
    let n = desk.editor.history_cursor();
    if t.prior.swap(n, Ordering::Relaxed) != n {
        if let Ok(mut file) = t.sink.lock() {
            let _ = writeln!(file, "cursor {n}");
        }
        match (t.phase.load(Ordering::Relaxed), n) {
            (0, 24) => { t.phase.store(1, Ordering::Relaxed); event("painted"); }
            (1, 23) => { t.phase.store(2, Ordering::Relaxed); event("undone"); }
            (2, 24) => { t.phase.store(3, Ordering::Relaxed); event("redone"); }
            _ => {}
        }
    }
    if t.phase.load(Ordering::Relaxed) == 3 && !desk.editor.committed_unsaved() {
        t.phase.store(4, Ordering::Relaxed);
        event("saved");
        verify(desk, true);
    }
}

// Re-read every layer and mask, not just a recognizable color on screen.
// Only the disposable AVD sees these temporary digests. The log receives
// fixed pass markers. Work begins after presentation and off the UI thread.
fn verify(desk: &crate::desk::Desk, saving: bool) {
    use sha2::{Digest, Sha256};
    let doc = desk.editor.doc().clone();
    let root = desk.data.clone();
    std::thread::spawn(move || {
        let outcome = || -> Option<&'static str> {
            let (count, masks) = match doc.width {
                2048 => (24, 5),
                4096 => (48, 9),
                8192 => (128, 25),
                _ => return None,
            };
            if doc.height != doc.width || doc.layers.len() != count ||
                doc.layers.iter().filter(|l| l.mask.is_some()).count() != masks { return None; }
            let (mut static_layers, mut active) = (Sha256::new(), Sha256::new());
            for layer in &doc.layers {
                let hash = if layer.id == doc.active { &mut active } else { &mut static_layers };
                hash.update(layer.id.to_le_bytes());
                hash.update([layer.mask_enabled as u8, layer.visible as u8]);
                hash.update(layer.opacity.to_le_bytes());
                hash.update(layer.mask_default.to_le_bytes());
                for plane in std::iter::once(&layer.pixels).chain(layer.mask.iter()) {
                    hash.update((plane.len() as u64).to_le_bytes());
                    for (xy, tile) in plane.iter() {
                        hash.update(bytemuck::bytes_of(&xy));
                        hash.update(bytemuck::cast_slice(tile.read_pixels().as_ref()));
                    }
                }
            }
            let layers = root.join("probe.layers");
            let drawn = root.join("probe.drawn");
            let background = static_layers.finalize().to_vec();
            let ink = active.finalize().to_vec();
            if !saving && !layers.exists() {
                if !doc.current_plane().is_empty() { return None; }
                File::create_new(layers).ok()?.write_all(&background).ok()?;
                return Some("original");
            }
            if std::fs::read(layers).ok()? != background || doc.current_plane().is_empty() { return None; }
            if saving {
                let mut f = File::create_new(drawn).ok()?;
                f.write_all(&ink).ok()?;
                f.sync_all().ok()?;
                return Some("verified_save");
            }
            (std::fs::read(drawn).ok()? == ink).then_some("verified_reopen")
        };
        event(outcome().unwrap_or("mismatch"));
    });
}
