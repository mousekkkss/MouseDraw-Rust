//! Fresh Linux child per case. The synthetic source lives outside the
//! pressure allowance, just as a user's existing document would.
use std::{env, fs, os::unix::process::ExitStatusExt, path::Path, process::{self, Command}};

pub(super) struct Case {
    pub test: &'static str,
    pub name: &'static str,
    pub headroom: usize,
    pub request: usize,
    pub file: Option<&'static str>,
    pub allow_refusal: bool,
    pub pixels: usize,
    pub icc: usize,
}

impl Case {
    pub(super) fn run<T>(
        self, prepare: impl FnOnce() -> T, attempt: impl FnOnce(T) -> bool,
        inspect: impl FnOnce(&Path),
    ) {
        const CHILD: &str = "MD_POSTFRAME_CHILD";
        let args = [self.test, "--exact", "--ignored", "--nocapture", "--test-threads=1"];
        if let Ok(name) = env::var(CHILD) {
            if name != self.name { return; }
            assert_eq!(env::args().skip(1).collect::<Vec<_>>(), args);
            let source = prepare();
            let status = fs::read_to_string("/proc/self/status").unwrap();
            let kib = status.lines().find_map(|s| {
                s.strip_prefix("VmSize:")?.split_whitespace().next()?.parse::<usize>().ok()
            }).unwrap();
            let limit = kib * 1024 + self.headroom;
            assert!(Command::new("prlimit").args([
                format!("--pid={}", process::id()), format!("--as={limit}:{limit}"),
                "--core=0:0".to_owned(),
            ]).status().unwrap().success());
            eprintln!("boundary-start");
            let ok = attempt(source);
            eprintln!("boundary-end {}", if ok { "ok" } else { "refused" });
            return;
        }

        let root = tempfile::tempdir().unwrap();
        let child = Command::new(env::current_exe().unwrap()).args(args)
            .env(CHILD, self.name).env("MALLOC_ARENA_MAX", "1")
            .env("MALLOC_MMAP_THRESHOLD_", "131072").current_dir(root.path()).output().unwrap();
        let log = String::from_utf8_lossy(&child.stderr);
        assert!(log.contains("boundary-start"), "{log}");
        let request = log.split_once("memory allocation of ").and_then(|(_, line)| {
            line.split_once(" bytes failed")?.0.parse::<usize>().ok()
        });
        let status = if child.status.signal() == Some(6) && request.is_some() {
            "abort"
        } else {
            assert!(child.status.success(), "{} {log}", child.status);
            log.lines().find_map(|s| s.strip_prefix("boundary-end ")).unwrap()
        };
        let ok = status == "ok";
        let published = self.file.is_some() && ok;
        if let Some(file) = self.file {
            let path = root.path().join(file);
            assert_eq!(path.exists(), published);
            if published { inspect(&path); }
        }
        let pending = fs::read_dir(root.path()).unwrap().count() - usize::from(published);
        println!("\noutput_boundary {}", serde_json::json!({
            "case": self.name, "status": status, "headroom": self.headroom,
            "request": request, "leftovers": pending, "published": published,
            "pixels": if ok { self.pixels } else { 0 },
            "icc_bytes": if ok { self.icc } else { 0 }, "arch": env::consts::ARCH,
        }));
        if status == "abort" {
            assert!(self.name.ends_with("_tight"), "{log}");
            assert_eq!(env::var("MD_EXPORT_BASELINE").as_deref(), Ok("1"), "{log}");
            assert_eq!(request, Some(self.request), "{log}");
        } else {
            assert_eq!(pending, 0);
            assert!(ok || (self.allow_refusal && status == "refused"), "{log}");
        }
    }
}
