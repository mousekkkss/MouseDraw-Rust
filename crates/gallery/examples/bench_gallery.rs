//! Bounded, synthetic CI benchmark. No editor preferences or real libraries.
//! cargo run --release --locked -p mousedraw-gallery --example bench_gallery
use image::{ExtendedColorType, ImageEncoder, codecs::png::PngEncoder};
use mousedraw_gallery::{
    Bank, Card, Kind, Metrics, Mode, Page, Query, Sort, Stack, Stamp, State, scan, select,
    study_document, thumbnail,
};
use mousedraw_workset::Context;
use serde_json::{Value, json};
use std::{fs, hint::black_box, sync::Arc, time::Instant};

const BUDGET: usize = 128 << 20;
const GROUPS: usize = 32;
const PER_GROUP: usize = 64;
type Result<T> = std::result::Result<T, String>;

/// Nearest-rank percentiles. Time only the model operation, not assertions,
/// fixture generation or destruction of output from the previous iteration.
fn measure<T>(
    repeats: usize,
    mut op: impl FnMut() -> Result<T>,
    mut check: impl FnMut(&T),
) -> Result<Value> {
    let mut samples = Vec::with_capacity(repeats);
    for _ in 0..repeats {
        let start = Instant::now();
        let output = black_box(op()?);
        samples.push(start.elapsed().as_secs_f64() * 1000.);
        check(&output);
    }
    let first = samples[0];
    samples.sort_unstable_by(f64::total_cmp);
    let rank = |p: usize| samples[(p * repeats).div_ceil(100) - 1];
    Ok(json!({
        "samples": repeats, "first_ms": first,
        "p50_ms": rank(50), "p95_ms": rank(95), "p99_ms": rank(99), "max_ms": rank(100)
    }))
}

fn metadata(n: usize) -> (Bank, State) {
    let mut bank = Bank::default();
    let mut state = State::default();
    for i in 0..n {
        // Numeric suffixes and uneven groups exercise natural ordering and
        // path filtering. No disk object backs these metadata entries.
        let title = format!("分镜{}", (i * 7919) % n);
        let path = format!("组{:02}/{title}.mds", i % 100);
        if i % 50 == 0 {
            state.stars.insert(path.clone());
        }
        if i < 100 {
            state.recent(&path);
        }
        let item = Card {
            key: path.clone(),
            title,
            path: path.clone(),
            kind: Kind::Project,
            bytes: 8192 + (i as u64 * 773) % 30_000_000,
            time: 1_700_000_000_000 + ((i as u64 * 104729) % n as u64),
            stamp: Stamp::default(),
            members: vec![],
        };
        assert!(bank.entries.insert(path, Arc::new(item)).is_none());
    }
    (bank, state)
}

fn window(page: &Page, grid: bool) -> Result<Value> {
    let metrics = Metrics::new(1176., 1536., grid, false, 1.);
    let height = 720.;
    let n = page.items.len();
    let travel = (metrics.extent(n) - height).max(0.);
    let mut visited = 0;
    let mut furthest = 0;
    let mut largest = 0;
    // A batch provides enough clock resolution for index arithmetic.
    const BATCH: usize = 256;
    const BATCHES: usize = 32;
    let batches = measure(
        BATCHES,
        || {
            let mut checksum = 0u64;
            for _ in 0..BATCH {
                let top = travel * visited as f32 / (BATCH * BATCHES - 1) as f32;
                let range = metrics.visible(n, top, height);
                largest = largest.max(range.len());
                furthest = furthest.max(range.end);
                for item in &page.items[range] {
                    checksum = checksum.wrapping_add(item.bytes);
                }
                visited += 1;
            }
            Ok(checksum)
        },
        |&sum| assert_ne!(sum, 0),
    )?;
    assert_eq!(furthest, n);
    assert!(largest < 100);
    Ok(json!({
        "batch_timings": batches, "windows_per_batch": BATCH,
        "total_windows": visited, "columns": metrics.columns, "max_items_per_window": largest
    }))
}

fn library(n: usize, ctx: &Context) -> Result<Value> {
    let (bank, mut state) = metadata(n);
    let query = Query::default();
    let page = select(&bank, &state, &query, ctx)?;
    assert_eq!(page.items.len(), n);
    let grid = window(&page, true)?;
    let list = window(&page, false)?;
    let repeats = if n < 100_000 { 21 } else { 9 };
    let mut cases = serde_json::Map::new();
    for (name, order, mode, needle, expected) in [
        ("newest", Sort::Time, Mode::Projects, "", n),
        ("natural", Sort::Name, Mode::Projects, "", n),
        ("search", Sort::Time, Mode::Projects, "组07/分镜", n / 100),
        ("starred", Sort::Time, Mode::Star, "", n / 50),
        ("recent", Sort::Time, Mode::Recent, "", 100),
    ] {
        state.sort = order;
        let query = Query {
            mode,
            search: needle.into(),
            ..Default::default()
        };
        let t = measure(
            repeats,
            || select(&bank, &state, &query, ctx),
            |p| {
                assert_eq!(p.items.len(), expected);
                if !needle.is_empty() {
                    assert!(p.items.iter().all(|i| i.path.contains(needle)));
                }
            },
        )?;
        cases.insert(name.into(), t);
    }
    // 10% of projects are in ten-item stacks, with newest first in each.
    for (i, rows) in page.items[..n / 10].chunks_exact(10).enumerate() {
        state.layout.stacks.push(Stack {
            id: format!(":stack/{i}"),
            title: format!("场景 {i}"),
            paths: rows.iter().map(|c| c.key.clone()).collect(),
        });
    }
    let stacked = measure(
        repeats,
        || select(&bank, &state, &query, ctx),
        |p| {
            assert_eq!(p.items.len(), n - n / 10 + n / 100);
            assert_eq!(p.eligible, n - n / 10);
        },
    )?;
    Ok(json!({
        "synthetic_metadata_only": true, "entries": n, "select": cases,
        "stacked": stacked, "grid": grid, "list": list
    }))
}

fn disk(ctx: &Context) -> Result<Value> {
    let dir = tempfile::tempdir().map_err(|e| e.to_string())?;
    let root = dir.path();
    let mut png = Vec::new();
    PngEncoder::new(&mut png)
        .write_image(&[127; 32 * 24 * 4], 32, 24, ExtendedColorType::Rgba8)
        .map_err(|e| e.to_string())?;
    for i in 0..GROUPS {
        let folder = root.join(format!("group{i}"));
        fs::create_dir(&folder).map_err(|e| e.to_string())?;
        for j in 0..PER_GROUP {
            fs::write(folder.join(format!("tile{j}.png")), &png).map_err(|e| e.to_string())?;
        }
    }
    let study = Card::study(2);
    {
        let doc = study_document(2, BUDGET, ctx)?;
        mousedraw_mds::save(&root.join("scene.mds"), &doc, None, 1, ctx)?;
        let p = thumbnail(root, &study, 1536, BUDGET, ctx)?;
        image::save_buffer(
            root.join("scene.png"),
            &p.rgba,
            p.width,
            p.height,
            image::ColorType::Rgba8,
        )
        .map_err(|e| e.to_string())?;
    }
    let files = GROUPS * PER_GROUP + 2;
    let scan_time = measure(
        15,
        || scan(root, false, ctx),
        |b| {
            assert_eq!(b.entries.len(), GROUPS + files);
            assert_eq!(b.skipped, 0);
        },
    )?;
    let bank = scan(root, false, ctx)?;
    let mut previews = serde_json::Map::new();
    for (name, source, edge, repeat) in [
        ("cover", &bank.entries["scene.mds"], 320, 15),
        ("full_composite", &bank.entries["scene.mds"], 1152, 5),
        ("image", &bank.entries["scene.png"], 320, 9),
        ("practice", &study, 320, 9),
    ] {
        let cost = measure(
            repeat,
            || thumbnail(root, source, edge, BUDGET, ctx),
            |p| {
                assert_eq!((p.info.width, p.info.height), (1536, 1024));
                assert_eq!(p.rgba.len(), (p.width * p.height * 4) as usize);
                assert!(p.width > 0 && p.width <= edge);
                if edge > 384 {
                    assert_eq!((p.width, p.info.layers), (edge, 2));
                }
            },
        )?;
        previews.insert(
            name.into(),
            json!({"requested_edge_px": edge, "times": cost}),
        );
    }
    let bytes = (GROUPS * PER_GROUP * png.len()) as u64
        + bank.entries["scene.mds"].bytes
        + bank.entries["scene.png"].bytes;
    drop(bank);
    dir.close().map_err(|e| e.to_string())?;
    Ok(json!({
        "folders": GROUPS, "regular_files": files, "payload_bytes": bytes, "scan": scan_time,
        "thumbnail_budget_bytes": BUDGET, "thumbnail_no_app_cache": previews,
        "read_cache_policy": "OS caches retained after fixture creation"
    }))
}

fn peak_bytes() -> Option<u64> {
    if !cfg!(target_os = "linux") {
        return None;
    }
    fs::read_to_string("/proc/self/status")
        .ok()?
        .lines()
        .find_map(|line| line.strip_prefix("VmHWM:"))?
        .split_whitespace()
        .next()?
        .parse::<u64>()
        .ok()?
        .checked_mul(1024)
}

fn main() -> Result<()> {
    let now = Instant::now();
    let ctx = Context::standalone();
    let libraries = [library(10_000, &ctx)?, library(100_000, &ctx)?];
    let disk = disk(&ctx)?;
    let report = json!({
        "schema": 1, "synthetic": true, "wall_seconds": now.elapsed().as_secs_f64(),
        "peak_process_rss_bytes": peak_bytes(), "in_memory": libraries, "disk": disk,
        "timing_scope": "Synchronous model work only. Viewport batches locate and traverse visible items, excluding UI, textures and presentation."
    });
    let output = serde_json::to_vec_pretty(&report).map_err(|e| e.to_string())?;
    fs::write("gallery-report.json", output).map_err(|e| e.to_string())?;
    println!("Wrote gallery-report.json");
    Ok(())
}
