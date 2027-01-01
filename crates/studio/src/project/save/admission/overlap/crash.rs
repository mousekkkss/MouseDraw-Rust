//! Paired Linux test processes launched only by tools/journal-crash.py.
//! The second receives a bounded receipt, never a user-selected path,
//! a document object or a surviving worker from the interrupted process.
use super::*;
use std::io::{Read, Write};
use std::os::unix::fs::MetadataExt;

const MAIN: &str = "overlap.mds";

#[derive(serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct Receipt {
    edge: u32,
    active: u64,
    previous: u64,
    latest: u64,
    ink: Color,
    image: [u8; 32],
    original: [u8; 32],
    journal: [u8; 32],
}

fn sandbox(stage: &str) -> (PathBuf, u32, u32) {
    let setting = |name| std::env::var(name).expect("use tools/journal-crash.py");
    assert_eq!(setting("GITHUB_ACTIONS"), "true");
    assert_eq!(setting("RUNNER_OS"), "Linux");
    assert_eq!(setting("RUNNER_ENVIRONMENT"), "github-hosted");
    assert_eq!(setting("GITHUB_REPOSITORY"), "mousekkkss/MouseDraw-Rust");
    assert_eq!(setting("MD_JOURNAL_STAGE"), stage);
    assert_eq!(setting("MD_JOURNAL_TRACE"), "1");
    let case = std::env::current_dir().unwrap();
    let root = case.parent().unwrap();
    assert_eq!(root.parent(), Some(Path::new("/tmp")));
    assert!(root.file_name().unwrap().to_str().unwrap().starts_with("md-journal-"));
    let id = case.file_name().unwrap().to_str().unwrap().strip_prefix("case-").unwrap();
    assert!((8..=64).contains(&id.len()));
    assert!(id.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'_'));
    assert_eq!(std::env::temp_dir(), case);
    assert_eq!(std::env::current_exe().unwrap(), root.join("journal"));
    let owner = fs::metadata("/proc/self").unwrap().uid();
    for dir in [root, case.as_path()] {
        let m = dir.symlink_metadata().unwrap();
        assert!(m.is_dir() && m.uid() == owner && m.mode() & 0o077 == 0);
        assert_eq!(dir.canonicalize().unwrap(), dir);
    }
    let (edge, layers) = match setting("MD_JOURNAL_EDGE").as_str() {
        "4096" => (4096, 48),
        "8192" => (8192, 128),
        "16384" => (16384, 256),
        _ => panic!("unsupported fixture"),
    };
    (case, edge, layers)
}

// Stream the files before and after recovery. This also covers old commits,
// internal checksums, empty extents and the inactive commit slot.
fn file_hash(path: &Path) -> [u8; 32] {
    let meta = path.symlink_metadata().unwrap();
    assert!(meta.is_file() && meta.nlink() == 1);
    assert!((1..=(2_u64 << 30)).contains(&meta.len()));
    let mut file = fs::File::open(path).unwrap();
    let mut buf = [0; 32 << 10];
    let mut digest = Sha256::new();
    loop {
        let n = file.read(&mut buf).unwrap();
        if n == 0 { break; }
        digest.update(&buf[..n]);
    }
    digest.finalize().into()
}

fn cut(d: &Desk, previous: u64, latest: u64, ink: Color) -> ! {
    let file = &d.projects.current;
    assert_eq!(file.base.as_ref().unwrap().revision, previous);
    assert_eq!(d.editor.revision(), latest);
    assert_eq!(file.path.as_deref(), Some(file.directory.join(MAIN).as_path()));
    assert!(file.io.active.is_none() && file.io.queued.is_empty());
    assert!(matches!(file.io.log, Some(LogJob::Write(_))));
    assert!(file.io.journal_admission.spent.is_none() && file.io.warning().is_none());
    let doc = d.editor.doc();
    let receipt = Receipt {
        edge: doc.width,
        active: doc.active,
        previous,
        latest,
        ink,
        image: fingerprint(doc),
        original: file_hash(file.path.as_deref().unwrap()),
        journal: file_hash(&file.io.log_path),
    };
    moment("interrupt");
    println!("\njournal_receipt {}", serde_json::to_string(&receipt).unwrap());
    std::io::stdout().flush().unwrap();
    // The worker already synced both files. Do not run the normal desk,
    // editor, ticket or scheduler destructors, or poll the newest receipt.
    std::process::exit(86);
}

#[test]
#[ignore = "interrupted writer, only via tools/journal-crash.py"]
fn interrupt_after_journal() {
    let (dir, edge, layers) = sandbox("writer");
    assert!(fs::read_dir(&dir).unwrap().next().is_none());
    assert!(std::env::var_os("MD_JOURNAL_RECEIPT").is_none());
    moment("start");
    let scene = crate::paint::layered_fixture(edge, layers, Depth::Sixteen, false, 0);
    moment("fixture");
    let pages = 1152.min((edge / EDGE).pow(2));
    overlap(scene, pages, 128, &dir, Some(cut));
    panic!("writer continued past the journal barrier");
}

fn sole_file(directory: &Path) -> PathBuf {
    assert!(directory.symlink_metadata().unwrap().is_dir());
    let mut items = fs::read_dir(directory).unwrap();
    let file = items.next().unwrap().unwrap().path();
    assert!(items.next().is_none());
    assert_eq!(file.extension().unwrap(), "mds");
    file
}

fn verify(d: &Desk, r: &Receipt, layers: u32) {
    let doc = d.editor.doc();
    assert_eq!(doc.dimensions(), [r.edge; 2]);
    assert_eq!(doc.depth, Depth::Sixteen);
    assert_eq!(doc.layers.len(), layers as usize);
    assert_eq!(doc.active, r.active);
    assert!(!doc.metadata.contains_key("mousedraw.recovery.title"));
    assert_eq!(doc.current_plane().pixel(0, 0), [127, 1237, 65531, 0]);
    assert_eq!(doc.current_plane().pixel(64, 64), r.ink);
    assert_eq!(fingerprint(doc), r.image);
}

// A save fence could overtake a queued background scan or editor disposal.
fn background_fence(pool: &Scheduler) {
    pool.submit(Priority::Background, 1, |_| Ok(())).unwrap().join().unwrap();
}

#[test]
#[ignore = "fresh recovery process, only via tools/journal-crash.py"]
fn recover_newer_journal() {
    let (dir, edge, layers) = sandbox("reader");
    let input = std::env::var("MD_JOURNAL_RECEIPT").unwrap();
    assert!(input.len() <= 1024);
    let r: Receipt = serde_json::from_str(&input).unwrap();
    assert_eq!(r.edge, edge);
    assert_eq!(r.previous.checked_add(1), Some(r.latest));
    assert_ne!(r.ink, [0; 4]);
    moment("restart");

    // Admit only the two fresh synthetic stores. Validate the entire pair
    // before the desk can scan preferences, recovery entries or the library.
    assert_eq!(fs::read_dir(&dir).unwrap().count(), 2);
    let main = sole_file(&dir.join("Projects"));
    let log = sole_file(&dir.join("Recovery"));
    assert_eq!(main.file_name().unwrap(), MAIN);
    assert_eq!(file_hash(&main), r.original);
    assert_eq!(file_hash(&log), r.journal);
    inspect(&main, r.active, 1, r.previous, 127, [0; 4]);
    inspect(&log, r.active, 2, r.latest, 127, r.ink);

    let mut d = Desk::new(dir, true, None);
    let pool = Scheduler::new(1, 16, d.resources.limits.bytes()).unwrap();
    pool.set_parallel_limits(Some((48 << 20, 1)));
    d.resources.pool = Ok(pool.clone());
    d.now = 1.;
    d.poll_loads(&pool);
    background_fence(&pool);
    d.poll_loads(&pool);
    assert!(d.projects.restore_open && d.projects.rescan.is_none());
    assert_eq!(d.projects.recovery.len(), 1);
    let entry = &d.projects.recovery[0];
    assert_eq!(entry.title, "overlap");
    assert_eq!(entry.path, log);
    let selected = entry.path.clone();
    moment("scan");

    // Same choice and install path as the recovery window. The new editor
    // starts dirty and unbound, with its own log and one library request.
    d.projects.restore_open = false;
    d.read_project(selected, ReadMode::Resume);
    assert!(d.projects.opening.is_some());
    barrier(&pool);
    d.poll_loads(&pool);
    let current = &d.projects.current;
    assert_eq!(current.source.as_ref(), Some(&log));
    assert!(current.base.is_none() && current.path.is_none());
    assert_ne!(current.io.log_path, log);
    assert_eq!(current.io.queued.len(), 1);
    assert!(matches!(current.io.queued.front(), Some(Destination::Library)));
    assert!(d.editor.committed_unsaved());
    verify(&d, &r, layers);
    moment("installed");

    // Wait for exactly one main-file publication, then the retirement of
    // the restored editor's own journal. Do not advance time into a retry.
    d.tick_writes(&pool);
    let io = &d.projects.current.io;
    assert!(matches!(io.log, Some(LogJob::Write(_))));
    let job = io.active.as_ref().unwrap();
    assert!(!job.automatic && matches!(job.kind, Destination::Library));
    assert_eq!(job.revision, d.editor.revision());
    barrier(&pool);
    d.tick_writes(&pool);
    assert!(!d.editor.committed_unsaved());
    assert_eq!(d.projects.current.io.generation_count, 1);
    let saved = d.projects.current.path.clone().unwrap();
    assert_eq!(saved.parent(), main.parent());
    assert_ne!(saved, main);
    assert_ne!(saved, log);
    let stamp = d.projects.current.base.as_ref().unwrap();
    assert_eq!(stamp.revision, d.editor.revision());
    inspect(&saved, r.active, 1, stamp.revision, 127, r.ink);
    barrier(&pool);
    d.tick_writes(&pool);
    let io = &d.projects.current.io;
    assert!(!io.busy() && io.warning().is_none() && io.journal_admission.spent.is_none());
    assert!(!io.log_path.exists());
    assert!(d.projects.tabs.is_empty());
    moment("saved_copy");

    // Release the loaded editor before opening the on-disk copy. This is
    // an actual library read, not the already-open tab activation shortcut.
    d.remove_active();
    background_fence(&pool);
    assert!(d.projects.contains(&saved).is_none());
    moment("closed_copy");
    d.read_project(saved.clone(), ReadMode::Library);
    assert!(d.projects.opening.is_some());
    barrier(&pool);
    d.poll_loads(&pool);
    assert_eq!(d.projects.current.path.as_ref(), Some(&saved));
    assert_eq!(d.projects.current.base.as_ref().unwrap().generation, 1);
    assert!(!d.editor.unsaved());
    verify(&d, &r, layers);
    assert_eq!(file_hash(&main), r.original);
    assert_eq!(file_hash(&log), r.journal);
    moment("reopened_copy");
    println!("journal_crash_ok edge={edge} layers={layers} main=1 journal=2 copy=1");
}
