//! Admit the application's whole input frame, then constrain the actual
//! encoder. Run each write in isolation. The parent checks the output and
//! releases the entire synthetic staging directory even on a child abort.
use super::*;
use mousedraw_canvas::{EDGE, PIXELS, Tile, rgba16};
use std::{
    env, fs,
    hash::{DefaultHasher, Hash, Hasher},
    os::unix::process::ExitStatusExt,
    process::{self, Command},
    sync::Arc,
};

const TEST: &str = "tests::codec::downstream_profile";
const CHILD: &str = "MD_OUTPUT_CODEC_CHILD";
const SIZE: Coord = [4096, 3072];
const GENEROUS: usize = 384;

fn sample(i: u32) -> [u8; 4] {
    let word = i.wrapping_mul(1664525).wrapping_add(1013904223);
    let [a, b, c, d] = word.to_le_bytes();
    [b, a ^ d, c, d.max(1)]
}

fn scene() -> Document {
    let [w, h] = SIZE;
    let mut doc = Document::new(w, h, Depth::Sixteen).unwrap();
    doc.paper = None;
    let pixels = (0..PIXELS).map(|i| rgba16(sample(i as u32))).collect();
    let tile = Arc::new(Tile::from_pixels(pixels).unwrap());
    for y in 0..h.div_ceil(EDGE) {
        for x in 0..w.div_ceil(EDGE) {
            doc.active_mut().pixels.set([x, y], Some(tile.clone()));
        }
    }
    doc.validate().unwrap();
    doc
}

fn memory(key: &str) -> usize {
    let status = fs::read_to_string("/proc/self/status").unwrap();
    status.lines().find_map(|s| {
        s.strip_prefix(key)?.split_whitespace().next()?.parse().ok()
    }).unwrap()
}

fn frame_bytes(format: Format) -> usize {
    SIZE[0] as usize * SIZE[1] as usize * if format == Format::Jpeg { 3 } else { 4 }
}

fn run(format: Format, spare_mib: usize) {
    assert_eq!(env::args().skip(1).collect::<Vec<_>>(),
        [TEST, "--exact", "--ignored", "--nocapture", "--test-threads=1"]);
    let doc = scene();
    let options = Settings { format, ..Default::default() };
    let path = env::current_dir().unwrap().join(format!("image.{}", format.extension()));
    let ctx = Context::standalone();
    let bound = memory("VmSize:") * 1024 + frame_bytes(format) + (spare_mib << 20);
    assert!(Command::new("prlimit").args([
        format!("--pid={}", process::id()), format!("--as={bound}:{bound}"),
        "--core=0:0".to_owned(),
    ]).status().unwrap().success());
    eprintln!("codec-start");
    let state = match write_file(&path, &doc, &options, 512 << 20, &ctx) {
        Ok(report) => {
            assert_eq!(report.count, 1);
            assert_eq!(report.bytes, fs::metadata(path).unwrap().len());
            "written"
        }
        Err(e) if e == LIMIT => "budget",
        Err(e) => { eprintln!("codec-error {e}"); "error" }
    };
    eprintln!("codec-end {state} {}", memory("VmHWM:"));
}

fn verify(path: &Path, format: Format) -> Vec<u8> {
    let img = image::open(path).unwrap();
    assert_eq!([img.width(), img.height()], SIZE);
    if format == Format::Jpeg { return img.into_rgb8().into_raw(); }
    let data = img.into_rgba8().into_raw();
    for (y, row) in data.chunks_exact(4 * SIZE[0] as usize).enumerate() {
        for (x, pixel) in row.chunks_exact(4).enumerate() {
            assert_eq!(pixel, sample((y as u32 % EDGE) * EDGE + x as u32 % EDGE));
        }
    }
    data
}

fn observe(format: Format, spare_mib: usize) -> Option<Vec<u8>> {
    let dir = tempfile::tempdir().unwrap();
    let name = format.extension();
    let path = dir.path().join(format!("image.{name}"));
    let child = Command::new(env::current_exe().unwrap())
        .args([TEST, "--exact", "--ignored", "--nocapture", "--test-threads=1"])
        .env(CHILD, format!("{name}-{spare_mib}"))
        .env("MALLOC_ARENA_MAX", "1").env("MALLOC_MMAP_THRESHOLD_", "131072")
        .current_dir(dir.path()).output().unwrap();
    let log = String::from_utf8_lossy(&child.stderr);
    assert!(log.contains("codec-start"), "{log}");
    let request = log.split_once("memory allocation of ").and_then(|(_, s)| {
        s.split_once(" bytes failed")?.0.parse::<usize>().ok()
    });
    let (status, peak) = if child.status.signal() == Some(6) && request.is_some() {
        ("abort", None)
    } else {
        assert!(child.status.success(), "{} {log}", child.status);
        let end = log.lines().find_map(|line| line.strip_prefix("codec-end ")).unwrap();
        let (status, kib) = end.split_once(' ').unwrap();
        (status, Some(kib.parse::<usize>().unwrap()))
    };
    let written = status == "written";
    assert_eq!(path.exists(), written);
    let pending = fs::read_dir(dir.path()).unwrap().count() - usize::from(written);
    let image = written.then(|| verify(&path, format));
    let pixels = image.as_ref().map(|bytes| {
        let mut hash = DefaultHasher::new();
        bytes.hash(&mut hash);
        format!("{:016x}", hash.finish())
    });
    println!("\noutput_codec {}", serde_json::json!({
        "format": name, "size": SIZE, "frame_bytes": frame_bytes(format),
        "spare_mib": spare_mib, "status": status, "request": request,
        "peak_kib": peak, "leftovers": pending, "pixels": pixels,
        "bytes": fs::metadata(path).ok().map(|m| m.len()), "arch": env::consts::ARCH,
    }));
    if spare_mib == GENEROUS { assert!(written, "{log}"); }
    if status == "abort" {
        assert_eq!(env::var("MD_EXPORT_BASELINE").as_deref(), Ok("1"), "{log}");
    } else {
        assert_eq!(pending, 0);
        assert!(written || status == "budget", "{log}");
    }
    image
}

#[test]
#[ignore = "fresh Linux subprocesses with one full frame plus a measured allowance"]
fn downstream_profile() {
    let child = env::var(CHILD).ok();
    let spare: usize = env::var("MD_CODEC_SPARE_MIB").map_or(4, |s| s.parse().unwrap());
    assert!((1..GENEROUS).contains(&spare));
    for format in [Format::Jpeg, Format::WebP] {
        if let Some(name) = &child {
            for mib in [GENEROUS, spare] {
                if *name == format!("{}-{mib}", format.extension()) { return run(format, mib); }
            }
            continue;
        }
        let expected = observe(format, GENEROUS).unwrap();
        if let Some(actual) = observe(format, spare) {
            assert!(actual == expected, "decoded pixels changed under pressure");
        }
    }
    assert!(child.is_none(), "unknown pressure child");
}
