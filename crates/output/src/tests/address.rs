//! Linux-only ignored test driver shared by output and Studio. Never
//! constrain the parent test runner. The child runs one exact test.
use std::{env, fs, os::unix::process::ExitStatusExt, process::{self, Command}};

pub(super) fn baseline() -> bool {
    env::var("MD_EXPORT_BASELINE").as_deref() == Ok("1")
}

pub(super) fn isolated(test: &str, case: &str, bytes: usize, run: impl FnOnce()) {
    const CHILD: &str = "MD_EXPORT_PRESSURE_CHILD";
    const SPARE: usize = 4 << 20;
    if let Ok(name) = env::var(CHILD) {
        if name != case { return; }
        assert_eq!(env::args().skip(1).collect::<Vec<_>>(),
            [test, "--exact", "--ignored", "--nocapture", "--test-threads=1"]);
        let status = fs::read_to_string("/proc/self/status").unwrap();
        let kib = status.lines().find_map(|s| {
            s.strip_prefix("VmSize:")?.split_whitespace().next()?.parse::<usize>().ok()
        }).unwrap();
        let limit = kib * 1024 + SPARE;
        assert!(Command::new("prlimit").args([
            format!("--pid={}", process::id()), format!("--as={limit}:{limit}"),
            "--core=0:0".to_owned(),
        ]).status().unwrap().success());
        eprintln!("limited {case}");
        run();
        eprintln!("recovered {case}");
        return;
    }

    let dir = tempfile::tempdir().unwrap();
    let out = Command::new(env::current_exe().unwrap())
        .args([test, "--exact", "--ignored", "--nocapture", "--test-threads=1"])
        .env(CHILD, case).env("MALLOC_ARENA_MAX", "1").env("MALLOC_MMAP_THRESHOLD_", "131072")
        .current_dir(dir.path()).output().unwrap();
    let log = String::from_utf8_lossy(&out.stderr);
    assert!(log.contains(&format!("limited {case}")), "{log}");
    let aborted = out.status.signal() == Some(6)
        && log.contains(&format!("memory allocation of {bytes} bytes failed"));
    let safe = out.status.success() && log.contains(&format!("recovered {case}"));
    let pending = fs::read_dir(dir.path()).unwrap().count();
    println!("\noutput_pressure {}", serde_json::json!({
        "case": case, "request": bytes, "headroom": SPARE,
        "abort": aborted, "recovered": safe, "leftovers": pending,
        "arch": env::consts::ARCH,
    }));
    // An old build may abort only at the exact large allocation under
    // study. An unrelated panic, failure to limit, or skipped test fails.
    assert!(safe || (baseline() && aborted), "{} {log}", out.status);
    if safe { assert_eq!(pending, 0); }
}
