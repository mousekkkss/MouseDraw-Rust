//! For generated tests only. Never start wireless debugging or discover
//! devices. A physical peer must be selected by the local harness first.
use std::{path::PathBuf, process::Command};

pub(super) struct Reverse {
    tool: PathBuf,
    target: [String; 2],
    socket: String,
}

impl Reverse {
    fn adb(&self) -> Command {
        let mut c = Command::new(&self.tool);
        c.args(&self.target);
        c
    }

    fn connect(mut self, port: u16) -> Self {
        let socket = format!("tcp:{port}");
        let ok = self.adb().args(["reverse", "--no-rebind", &socket, &socket])
            .status().is_ok_and(|r| r.success());
        assert!(ok, "cannot establish a new test-only reverse socket");
        self.socket = socket;
        self
    }
}

impl Drop for Reverse {
    fn drop(&mut self) {
        if self.socket.is_empty() { return; }
        let removed = self.adb().args(["reverse", "--remove", &self.socket])
            .status().is_ok_and(|r| r.success());
        if !removed { eprintln!("test reverse socket cleanup failed"); }
    }
}

pub(super) fn guest(avd: bool, port: u16) -> (Command, Option<Reverse>) {
    let (bridge, dir) = if avd {
        assert_eq!(std::env::var("RUNNER_ENVIRONMENT").as_deref(), Ok("github-hosted"));
        assert_eq!(std::env::var("GITHUB_ACTIONS").as_deref(), Ok("true"));
        (Reverse {
            tool: PathBuf::from(std::env::var_os("ANDROID_HOME").unwrap()).join("platform-tools/adb"),
            target: ["-s".into(), "emulator-5578".into()],
            socket: String::new(),
        }, None)
    } else if std::env::var("MD_PEER_BRIDGE").as_deref() == Ok("isolated") {
        assert!(cfg!(windows) && std::env::var_os("GITHUB_ACTIONS").is_none());
        let tool = PathBuf::from(std::env::var_os("MD_PEER_ADB").unwrap());
        assert!(tool.is_absolute() && tool.is_file()
            && tool.file_name().unwrap() == "adb.exe");
        let transport: u32 = std::env::var("MD_PEER_TRANSPORT").unwrap().parse().unwrap();
        let key = std::env::var("MD_PEER_SESSION").unwrap();
        assert!(transport > 0 && key.len() == 32 && key.bytes().all(|b| b.is_ascii_hexdigit()));
        (Reverse {
            tool, target: ["-t".into(), transport.to_string()], socket: String::new()
        }, Some(format!("/data/local/tmp/md-peer-{key}")))
    } else {
        return (Command::new(std::env::current_exe().unwrap()), None);
    };
    let tunnel = bridge.connect(port);
    let mut c = tunnel.adb();
    c.args(["shell", "-T"]);
    if let Some(dir) = dir {
        // Only a fixed command and validated hex selector reach the shell.
        // The short-lived invitation travels via the child's stdin.
        c.arg(format!("cd {dir} && exec env TMPDIR={dir} HOME={dir} ./peer"));
    } else {
        c.args(["env", "TMPDIR=/data/local/tmp", "/data/local/tmp/md-lan-checks"]);
    }
    (c, Some(tunnel))
}
