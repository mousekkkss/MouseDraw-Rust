//! One blocked save lane, two queued revisions and a third live revision.
//! Simulated desk time drives the real deadline. FIFO fences, not sleeps,
//! determine when the worker is allowed to publish each pair of commits.
use super::*;
use mousedraw_canvas::{Color, EDGE, InkPoint, PIXELS, SIDE, StrokeSpec, Tile, Tool};
use sha2::{Digest, Sha256};

#[cfg(target_os = "linux")]
mod crash;

const CENTER: usize = 64 * SIDE + 64;

// Independent full-depth originals. Keep a transparent centre for the
// live brush and a low-bit, zero-alpha revision marker in the same tile.
fn replace(editor: &mut Editor, pages: u32, marker: u16) -> u64 {
    editor.edit("synthetic", |doc| {
        let columns = doc.width / EDGE;
        for i in 0..pages {
            let mut state = i * 65536 + u32::from(marker);
            let mut word = || {
                state ^= state << 13;
                state ^= state >> 17;
                state ^= state << 5;
                state as u16
            };
            let mut data = (0..PIXELS).map(|_| [word(), word(), word(), word()]).collect::<Vec<_>>();
            data[0] = [marker, 1237, 65531, 0];
            data[CENTER] = [0; 4];
            doc.active_mut().pixels.set([i % columns, i / columns],
                Some(Arc::new(Tile::from_pixels(data).unwrap())));
        }
        Ok(())
    }).unwrap();
    editor.revision()
}

fn inspect(path: &Path, layer: u64, generation: u64, revision: u64, marker: u16, ink: Color) {
    let mut reader = mds::Reader::open(path).unwrap();
    let version = reader.summary().version;
    assert_eq!((version.generation, version.revision), (generation, revision));
    let page = reader.read_tile(layer, false, [0, 0], &Context::standalone()).unwrap().unwrap();
    assert_eq!(page.pixel(0), [marker, 1237, 65531, 0]);
    assert_eq!(page.pixel(CENTER), ink);
}

// Compare the complete sparse content, including every mask and hidden
// RGB channel. A single scanline suffices even for a compressed page.
fn fingerprint(doc: &Document) -> [u8; 32] {
    let mut digest = Sha256::new();
    let mut scratch = [[0u16; 4]; SIDE];
    digest.update(doc.active.to_le_bytes());
    for layer in &doc.layers {
        digest.update(layer.id.to_le_bytes());
        digest.update([layer.visible as u8, layer.mask.is_some() as u8, layer.mask_enabled as u8]);
        digest.update(layer.mask_default.to_le_bytes());
        for plane in std::iter::once(&layer.pixels).chain(&layer.mask) {
            digest.update(plane.len().to_le_bytes());
            for (xy, tile) in plane.iter() {
                digest.update(bytemuck::bytes_of(&xy));
                for y in 0..SIDE {
                    digest.update(bytemuck::cast_slice(tile.scan(y * SIDE, &mut scratch)));
                }
            }
        }
    }
    digest.finalize().into()
}

fn moment(_name: &str) {
    #[cfg(target_os = "linux")]
    if std::env::var_os("MD_JOURNAL_TRACE").is_some() {
        let status = fs::read_to_string("/proc/self/status").unwrap();
        let kib = |name: &str| status.lines().find_map(|line| {
            line.strip_prefix(name)?.split_whitespace().next()?.parse::<u64>().ok()
        }).unwrap();
        eprintln!("journal_step {_name} vm={} peak={} rss={} hwm={}",
            kib("VmSize:"), kib("VmPeak:"), kib("VmRSS:"), kib("VmHWM:"));
    }
}

fn exercise(scene: Document, pages: u32, changed: u32) {
    moment("fixture");
    let dir = tempfile::tempdir().unwrap();
    overlap(scene, pages, changed, dir.path(), None);
}

// A separate process can stop here without unwinding the desk. The regular
// overlap test always continues through the second main-file commit.
type AtJournal = fn(&Desk, u64, u64, Color) -> !;

fn overlap(scene: Document, pages: u32, changed: u32, dir: &Path, stop: Option<AtJournal>) {
    let mut d = Desk::new(dir.to_owned(), true, None);
    let pool = Scheduler::new(1, 16, d.resources.limits.bytes()).unwrap();
    pool.set_parallel_limits(Some((48 << 20, 1)));
    d.resources.pool = Ok(pool.clone());
    d.projects.recovering_scanned = true;
    d.projects.current.title = "overlap".into();
    let main = d.projects.current.directory.join("overlap.mds");
    let log = d.projects.current.io.log_path.clone();
    let layer = scene.active;
    let size = scene.dimensions();
    d.editor = Editor::new(scene);
    let n = replace(&mut d.editor, pages, 91);

    moment("original");
    let (started, wait) = mpsc::channel();
    let (release, gate) = mpsc::channel();
    let blocker = pool.submit(Priority::Interactive, 1, move |_| {
        started.send(()).unwrap();
        gate.recv_timeout(Duration::from_secs(60)).unwrap();
        Ok(())
    }).unwrap();
    wait.recv_timeout(Duration::from_secs(10)).unwrap();
    d.now = 1.;
    d.tick_writes(&pool);
    assert!(matches!(d.projects.current.io.log, Some(LogJob::Write(_))));
    assert_eq!(d.projects.current.io.journal_admission.revision, n);

    let next = replace(&mut d.editor, changed, 127);
    assert!(d.editor.begin(StrokeSpec {
        brush: Default::default(), tool: Tool::Brush, color: [302, 119, 449, 65535], seed: 7,
    }));
    d.editor.push(InkPoint::new(64.5, 64.5, 1., 1));
    assert_ne!(d.editor.doc().current_plane().pixel(64, 64), [0; 4]);

    // The quiet-period delay must not fire during the contact. At nine
    // seconds the main file must queue, even though the log is blocked.
    moment("journal");
    d.now = 9.99;
    d.tick_writes(&pool);
    assert!(d.projects.current.io.active.is_none());
    assert_eq!(d.projects.current.io.snapshots(), 1);
    d.now = 10.;
    d.tick_writes(&pool);
    let pending = d.projects.current.io.active.as_ref().unwrap();
    assert!(pending.automatic);
    assert_eq!(pending.revision, next);
    assert_eq!(d.projects.current.io.snapshots(), 2);
    assert!(d.editor.drawing());

    assert!(d.editor.end());
    let last = d.editor.revision();
    assert!(n < next && next < last);
    let ink = d.editor.doc().current_plane().pixel(64, 64);
    assert_ne!(ink, [0; 4]);
    for _ in 0..3 {
        d.tick_writes(&pool);
        assert_eq!(pool.stats().queued, 2);
        assert!(d.editor.committed_unsaved());
    }
    assert!(!log.exists() && !main.exists());
    moment("queue");
    release.send(()).unwrap();
    blocker.join().unwrap();
    barrier(&pool);
    moment("old_pair");
    inspect(&log, layer, 1, n, 91, [0; 4]);
    inspect(&main, layer, 1, next, 127, [0; 4]);

    // Accept the old pair. Neither receipt may clear the newer stroke.
    d.tick_writes(&pool);
    assert!(d.editor.committed_unsaved() && d.editor.can_undo());
    let project = &d.projects.current;
    assert_eq!(project.base.as_ref().unwrap().revision, next);
    assert_eq!(project.io.log_base.as_ref().unwrap().revision, n);
    assert_eq!(project.io.journal_admission.revision, last);
    // Scheduling the first main write restarted its nine-second deadline.
    // The newer log is already durable before that deadline, while the
    // main file still holds the preceding committed (pen-down) snapshot.
    assert!(project.io.active.is_none());
    barrier(&pool);
    inspect(&log, layer, 2, last, 127, ink);
    inspect(&main, layer, 1, next, 127, [0; 4]);
    assert!(d.editor.committed_unsaved());
    moment("new_log");
    if let Some(stop) = stop {
        stop(&d, next, last, ink);
    }
    d.now = 19.;
    d.tick_writes(&pool);
    let pending = d.projects.current.io.active.as_ref().unwrap();
    assert!(pending.automatic);
    assert_eq!(pending.revision, last);
    barrier(&pool);
    inspect(&log, layer, 2, last, 127, ink);
    inspect(&main, layer, 2, last, 127, ink);
    moment("new_main");
    let expected = fingerprint(d.editor.doc());
    // Model losing the render owner after durability but before its next
    // poll can accept the final write and retire the private journal.
    drop(d);

    moment("detached");
    let mut fresh = Desk::new(PathBuf::new(), true, None);
    fresh.resources.pool = Ok(pool);
    for (path, mode) in [(log, ReadMode::Resume), (main, ReadMode::Library)] {
        fresh.read_project(path, mode);
        let opened = fresh.projects.opening.take().unwrap().join().unwrap();
        moment(if mode == ReadMode::Library { "library" } else { "resume" });
        let binding = opened.base.as_ref().map(|s| s.revision);
        assert_eq!(binding, (mode == ReadMode::Library).then_some(last));
        assert!(!opened.doc.metadata.contains_key("mousedraw.recovery.title"));
        assert_eq!(opened.doc.dimensions(), size);
        assert_eq!(opened.doc.depth, Depth::Sixteen);
        assert_eq!(fingerprint(&opened.doc), expected);
    }
}

#[test]
fn forced_save_behind_a_journal_captures_only_committed_ink() {
    exercise(Document::new(EDGE, EDGE, Depth::Sixteen).unwrap(), 1, 1);
}

#[cfg(target_os = "linux")]
#[test]
#[ignore = "large layered MDS journal, two COW snapshots and two full editable reopens"]
fn layered_journal_overlap() {
    let value = |name: &str, default: u32| {
        std::env::var(name).map_or(default, |v| v.parse::<u32>().unwrap())
    };
    let edge = value("MD_JOURNAL_EDGE", 8192);
    let layers = match edge { 4096 => 48, 8192 => 128, 16384 => 256, _ => panic!("invalid edge") };
    let pages = value("MD_JOURNAL_PAGES", 1152.min((edge / EDGE).pow(2)));
    assert!((1..=1536.min((edge / EDGE).pow(2))).contains(&pages));
    let changed = value("MD_JOURNAL_CHANGED", 128.min(pages));
    assert!((1..=pages).contains(&changed));
    moment("start");
    let at = Instant::now();
    exercise(crate::paint::layered_fixture(edge, layers, Depth::Sixteen, false, 0), pages, changed);
    let status = fs::read_to_string("/proc/self/status").unwrap();
    let kib = |key: &str| status.lines().find_map(|line| {
        line.strip_prefix(key)?.split_whitespace().next()?.parse::<u64>().ok()
    }).unwrap();
    println!("journal_overlap edge={edge} layers={layers} pages={pages} changed={changed} \
        vm_peak_kib={} rss_peak_kib={} elapsed_ms={}",
        kib("VmPeak:"), kib("VmHWM:"), at.elapsed().as_millis());
}
