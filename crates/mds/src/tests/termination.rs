//! The launcher kills its own child at a real save barrier. Only this
//! test binary has the pause hook. Neither process touches a user path.
use super::*;
use std::{cell::Cell, process::Command, thread, time::{Duration, Instant}};

thread_local! { static PAUSE: Cell<u8> = const { Cell::new(0) }; }

pub(crate) fn barrier(point: u8) {
    if PAUSE.get() == point {
        std::fs::File::create_new("reached").unwrap();
        // Even a failed launcher cannot leave the child alive indefinitely.
        thread::sleep(Duration::from_secs(30));
        panic!("launcher failed to terminate writer");
    }
}

fn changes() -> Document {
    let mut d = scene();
    let mut seed = 321u32;
    let data: Vec<u8> = (0..(3 << 20)).map(|_| {
        seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
        (seed >> 24) as u8
    }).collect();
    d.assets.insert("generated".to_owned(), data.into());
    d.layers[0].mask_default = 7109;
    d.dpi = 221.;
    d
}

fn write(path: &Path, d: &Document, prior: Option<&Stamp>, revision: u64, journal: bool) -> Saved {
    let ctx = Context::standalone();
    if journal { checkpoint_log(path, d, prior, revision, &ctx) }
    else { save(path, d, prior, revision, &ctx) }.unwrap()
}

#[test]
#[ignore = "run only by interrupted_save_is_transactional"]
fn isolated_writer() {
    let Ok(stage) = std::env::var("MD_TERMINATE_AT") else { return };
    let stage: u8 = stage.parse().unwrap();
    assert!((1..=4).contains(&stage));
    let path = Path::new("generated.mds");
    // Creating the base is exclusive. Never open an existing document.
    assert!(!path.exists());
    let journal = std::env::var("MD_JOURNAL_CHILD").unwrap() == "1";
    let base = write(path, &scene(), None, 1, journal);
    let changed = changes();
    PAUSE.set(stage);
    write(path, &changed, Some(&base.stamp), 2, journal);
    panic!("barrier missed");
}

#[test]
fn interrupted_save_is_transactional() {
    let ctx = Context::standalone();
    for journal in [false, true] {
        for stage in 1..=4 {
            let tmp = tempdir().unwrap();
            let mut child = Command::new(std::env::current_exe().unwrap())
                .current_dir(tmp.path())
                .args(["--ignored", "--exact", "tests::termination::isolated_writer", "--nocapture"])
                .env("MD_TERMINATE_AT", stage.to_string())
                .env("MD_JOURNAL_CHILD", if journal { "1" } else { "0" })
                .spawn().unwrap();
            let reached = tmp.path().join("reached");
            let start = Instant::now();
            while !reached.exists() && start.elapsed() < Duration::from_secs(18) {
                assert!(child.try_wait().unwrap().is_none(), "writer exited before point {stage}");
                thread::sleep(Duration::from_millis(4));
            }
            child.kill().unwrap();
            assert!(!child.wait().unwrap().success());
            assert!(reached.exists(), "writer never reached point {stage}");
            let path = tmp.path().join("generated.mds");
            let (doc, base) = load_for_editing(&path, 96 << 20, &ctx).unwrap();
            assert_eq!(base.revision, if stage == 4 { 2 } else { 1 });
            assert_same(&if stage == 4 { changes() } else { scene() }, &doc);
            // A verified earlier slot with a stray tail must be writable.
            // Resuming creates a new, complete head and preserves revision 1.
            let mut next = changes();
            next.dpi = 162.;
            let saved = write(&path, &next, Some(&base), 3, journal);
            let (fresh, stamp) = load(&path, &ctx).unwrap();
            assert_eq!(saved.stamp, stamp);
            assert_same(&next, &fresh);
            assert_same(&scene(), &load_version(&path, 1, &ctx).unwrap());
            eprintln!("verified_interruption journal={journal} stage={stage} recovered={} next={}",
                base.revision, stamp.revision);
        }
    }
}
