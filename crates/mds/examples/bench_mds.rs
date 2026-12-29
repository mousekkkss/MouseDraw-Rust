//! Synthetic MDS 2 benchmark. Run with cargo run --release --locked
//! -p mousedraw-mds --example bench_mds. No imported files or UI needed.
//! Timings use real workers and regular files. No system cache eviction.
#![forbid(unsafe_code)]
#![recursion_limit = "256"]

use mousedraw_canvas::{
    Blend, Brush, Change, Color, Coord, Depth, Document, EDGE, Editor, InkPoint, Layer, PIXELS,
    StrokeSpec, Tile, Tiles, Tool, sample, tiles,
};
use mousedraw_mds::{self as mds, Saved, Stamp};
use mousedraw_workset::{Context, Priority, Scheduler};
use serde_json::{Value, json};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs::{self, OpenOptions},
    io::Write,
    path::Path,
    sync::Arc,
    time::{Duration, Instant},
};

type Result<T> = std::result::Result<T, String>;
const CASES: [(&str, Coord); 4] = [
    ("4K", [3840, 2160]),
    ("6K", [5760, 3240]),
    ("8K", [7680, 4320]),
    ("16K", [16384, 16384]),
];
const STROKES: u32 = 100;
const STEP: u32 = 10;
const DECODE: usize = 384 << 20;
const SCRATCH_LIMIT: u64 = 1536 << 20;
const HOT_LAYER: u64 = 4;

fn io(e: std::io::Error) -> String {
    e.to_string()
}
fn ns(d: Duration) -> u64 {
    d.as_nanos() as u64
}
fn process_peak() -> Option<u64> {
    #[cfg(target_os = "linux")]
    {
        let status = fs::read_to_string("/proc/self/status").ok()?;
        let line = status.lines().find(|s| s.starts_with("VmHWM:"))?;
        let kib = line.split_whitespace().nth(1)?.parse::<u64>().ok()?;
        Some(kib * 1024)
    }
    #[cfg(not(target_os = "linux"))]
    {
        None
    }
}

#[derive(Default)]
struct Series(BTreeMap<String, Vec<u64>>);

impl Series {
    fn record(&mut self, key: impl Into<String>, value: u64) {
        self.0.entry(key.into()).or_default().push(value);
    }
    fn report(&self, scale: f64) -> Value {
        Value::Object(
            self.0
                .iter()
                .map(|(key, v)| {
                    let mut samples = v.clone();
                    samples.sort_unstable();
                    let n = samples.len();
                    let p = |rank: usize| samples[(rank * n).div_ceil(100) - 1] as f64 * scale;
                    (
                        key.clone(),
                        json!({
                            "samples":n,"p50":p(50),"p95":p(95),"p99":p(99),"max":p(100),
                            "min":samples[0] as f64*scale,
                        }),
                    )
                })
                .collect(),
        )
    }
}

struct Run {
    pool: Scheduler,
    main: Series,
    dispatch: Series,
    worker: Series,
    end_to_end: Series,
    bytes: Series,
    counts: Series,
}

impl Run {
    fn new() -> Result<Self> {
        Ok(Self {
            pool: Scheduler::new(1, 4, 512 << 20)?,
            main: Series::default(),
            dispatch: Series::default(),
            worker: Series::default(),
            end_to_end: Series::default(),
            bytes: Series::default(),
            counts: Series::default(),
        })
    }

    fn task<T, F>(
        &mut self,
        name: &str,
        priority: Priority,
        start: Option<Instant>,
        f: F,
    ) -> Result<T>
    where
        T: Send + 'static,
        F: FnOnce(&Context) -> Result<T> + Send + 'static,
    {
        let queued = Instant::now();
        let ticket = self.pool.submit(priority, DECODE, move |ctx| {
            let begin = Instant::now();
            let result = f(ctx)?;
            Ok((
                result,
                ns(begin.duration_since(queued)),
                ns(begin.elapsed()),
            ))
        })?;
        let started = start.unwrap_or(queued);
        let launch = ns(started.elapsed());
        // Synchronization is for the benchmark controller only. The dispatch
        // measurement above never includes waiting for a background result.
        let (result, delay, runtime) = ticket.join()?;
        self.end_to_end.record(name, ns(started.elapsed()));
        self.dispatch.record(name, delay);
        self.worker.record(name, runtime);
        if start.is_some() {
            self.main
                .record(format!("{name}_snapshot_and_submit"), launch);
        }
        Ok(result)
    }

    fn write(
        &mut self,
        name: &str,
        editor: &Editor,
        path: &Path,
        base: Option<&Stamp>,
        journal: bool,
    ) -> Result<Stamp> {
        let started = Instant::now();
        let (revision, doc) = editor.snapshot();
        let frozen = ns(started.elapsed());
        let path = path.to_owned();
        let old = base.cloned();
        let result = self.task(name, Priority::Save, Some(started), move |ctx| {
            if journal {
                mds::checkpoint(path, &doc, old.as_ref(), revision, ctx)
            } else {
                mds::save(path, &doc, old.as_ref(), revision, ctx)
            }
        })?;
        self.main.record("editor_snapshot", frozen);
        if name == "stroke_checkpoint" {
            self.main.record("stroke_editor_snapshot", frozen);
        }
        self.record_write(name, &result);
        assert_eq!(result.stamp.revision, revision);
        if let Some(previous) = base {
            assert_eq!(result.stamp.generation, previous.generation + 1);
            let stats = result.stats;
            let changed = u64::from(name != "metadata_only");
            assert_eq!(
                stats.encoded_tiles, changed,
                "unexpected encoded tile count in {name}"
            );
            assert_eq!(
                stats.shared_tiles + changed,
                editor.doc().stored_tiles() as u64
            );
            self.bytes.record(
                format!("{name}_file_growth"),
                result.stamp.len() - previous.len(),
            );
        } else {
            assert_eq!(result.stamp.generation, 1);
            assert!(result.stats.deduplicated_blocks > 0);
        }
        Ok(result.stamp)
    }

    fn record_write(&mut self, name: &str, result: &Saved) {
        let stats = result.stats;
        self.bytes
            .record(format!("{name}_destination"), stats.written_bytes);
        for (key, n) in [
            ("encoded_tiles", stats.encoded_tiles),
            ("untouched_tiles", stats.shared_tiles),
            ("unchanged_planes", stats.shared_planes),
            ("reused_blocks", stats.reused_blocks),
            ("deduplicated_blocks", stats.deduplicated_blocks),
        ] {
            self.counts.record(format!("{name}_{key}"), n);
        }
    }
}

// A deterministic brushed-metal relief, with ridges, broad highlights,
// and high-frequency RGB16 variation even within one 8-bit shade.
fn grain(x: u32, y: u32) -> f32 {
    let n = x.wrapping_mul(0x9e37_79b9) ^ y.wrapping_mul(0x85eb_ca6b);
    let n = (n ^ (n >> 16)).wrapping_mul(0xc2b2_ae35);
    ((n ^ (n >> 13)) & 65535) as f32 / 65535. - 0.5
}

fn relief(x: u32, y: u32) -> Color {
    let fx = x as f32;
    let fy = y as f32;
    let wave = (fx * 0.021 + (fy * 0.037).sin() * 3.).sin();
    let glint = (wave * wave).powi(4);
    let light = 30000. + 11000. * (fy * 0.013 + fx * 0.007).sin() + 11000. * glint;
    let fibers = 2700. * grain(x / 11, y) + 1300. * grain(x, y);
    let value = light + fibers;
    [
        (value + 5100. * wave) as u16,
        (value * 0.82 + 5800. + 700. * grain(x + 11, y)) as u16,
        (value * 0.62 + 14700. + 1200. * grain(x, y + 17)) as u16,
        65535,
    ]
}

fn tile(at: Coord, mut pixel: impl FnMut(u32, u32) -> Color) -> Arc<Tile> {
    let mut pixels = Vec::with_capacity(PIXELS);
    for y in 0..EDGE {
        for x in 0..EDGE {
            pixels.push(pixel(at[0] * EDGE + x, at[1] * EDGE + y));
        }
    }
    Arc::new(Tile::from_pixels(pixels).unwrap())
}

fn draw(editor: &mut Editor, focus: Coord, id: u32, small: bool) {
    let mut spec = StrokeSpec {
        brush: Brush {
            size: if small {
                9. + (id % 8) as f32
            } else if id.is_multiple_of(3) {
                126.
            } else {
                28.
            },
            spacing: 0.13,
            hardness: 0.64,
            minimum_size: 0.22,
            flow: 0.86,
            pressure_size: true,
            pressure_opacity: true,
            opacity: 0.89,
            ..Brush::default()
        },
        tool: Tool::Brush,
        seed: 137 + u64::from(id),
        color: [
            (id * 17077 + 117) as u16,
            (id * 8711 + 23) as u16,
            (id * 3829 + 35091) as u16,
            65535,
        ],
    };
    if !small {
        spec.brush.grain = 0.17;
    }
    assert!(editor.begin(spec));
    let (cx, cy) = ((focus[0] * EDGE) as f32, (focus[1] * EDGE) as f32);
    let count = if small { 17 } else { 73 };
    for i in 0..count {
        let t = i as f32 / (count - 1) as f32;
        let pulse = (t * std::f32::consts::PI).sin().max(0.);
        let phase = id as f32 * 1.7;
        let (x, y) = if small {
            (
                cx + 25. + 77. * t,
                cy + 45. + (id % 23) as f32 + 16. * (t * 4. + phase).sin(),
            )
        } else {
            (
                cx - 280. + 700. * t,
                cy - 220. + id as f32 * 37. + 98. * (t * 5. + phase).sin(),
            )
        };
        let _ = editor.push(InkPoint::new(x, y, 0.34 + 0.64 * pulse, i as u64 * 2200));
    }
    assert!(editor.end(), "empty stroke {id}");
    if small {
        let Change::Tiles(changed) = editor.take_change() else {
            panic!("unexpected dirty scope")
        };
        assert_eq!(changed, BTreeSet::from([focus]));
    }
}

fn canvas(size: Coord) -> Result<(Editor, Coord)> {
    let [w, h] = size;
    let grid = size.map(|n| n.div_ceil(EDGE));
    let focus = grid.map(|n| n / 2);
    let mut doc = Document::new(w, h, Depth::Sixteen)?;
    doc.metadata
        .insert("method".into(), Arc::from(r#"{"synthetic":true}"#));
    let mut coords = BTreeSet::new();
    if grid[0] * grid[1] <= 544 {
        for y in 0..grid[1] {
            for x in 0..grid[0] {
                coords.insert([x, y]);
            }
        }
    } else {
        for y in focus[1] - 10..focus[1] + 10 {
            for x in focus[0] - 13..focus[0] + 13 {
                coords.insert([x, y]);
            }
        }
        for x in [0, grid[0] - 1] {
            for y in [0, grid[1] - 1] {
                coords.insert([x, y]);
            }
        }
    }
    let weave = tile([0, 0], |x, y| {
        let thread = (x % 16 < 7) ^ (y % 16 < 7);
        if thread {
            [53123, 1289, 31445, 31792]
        } else {
            [1713, 44201, 62001, 27005]
        }
    });
    let mut motif = Layer::empty(2, "Weave");
    motif.blend = Blend::Overlay;
    motif.mask_default = 12871;
    motif.mask_density = 55853;
    let mut mask = Tiles::default();
    for (i, &pos) in coords.iter().enumerate() {
        doc.active_mut().pixels.set(pos, Some(tile(pos, relief)));
        if i % 6 == 0 || pos == focus {
            motif.pixels.set(pos, Some(weave.clone()));
            if i % 12 == 0 || pos == focus {
                mask.set(
                    pos,
                    Some(tile(pos, |x, y| {
                        let edge = 0.5
                            + 0.41 * (x as f32 * 0.032 + y as f32 * 0.026).sin()
                            + 0.1 * grain(x, y);
                        [0, 0, 0, (edge * 65535.) as u16]
                    })),
                );
            }
        }
    }
    motif.mask = Some(mask);
    let mut copy = motif.clone();
    copy.id = 3;
    copy.name = "Hidden pattern".into();
    copy.visible = false;
    // Preserve nonzero RGB under zero alpha on an invisible layer.
    copy.pixels.row_mut(1, 1, w)[0] = [0x0afe, 0x3501, 0xff11, 0];
    doc.layers
        .extend([motif, copy, Layer::empty(HOT_LAYER, "Paint")]);
    doc.active = HOT_LAYER;
    doc.validate()?;
    let mut editor = Editor::new(doc);
    editor.set_history_limit(32 << 20, 8);
    for i in 0..16 {
        draw(&mut editor, focus, i, false);
    }
    let _ = editor.take_change();
    draw(&mut editor, focus, 200, true);
    Ok((editor, focus))
}

// Compare every allocated pixel, including hidden color and mask channels.
// Run outside the timed I/O interval.
fn compare(expected: &Document, actual: &Document) {
    assert_eq!(expected.dimensions(), actual.dimensions());
    assert_eq!(actual.depth, Depth::Sixteen);
    assert_eq!(expected.dpi, actual.dpi);
    assert_eq!(expected.active, actual.active);
    assert_eq!(expected.paper, actual.paper);
    assert_eq!(expected.metadata, actual.metadata);
    assert_eq!(expected.layers.len(), actual.layers.len());
    let compare_plane = |a: &Tiles, b: &Tiles| {
        assert_eq!(a.len(), b.len());
        for (k, t) in a.iter() {
            assert!(
                t.pixels() == b.tile(k).unwrap().pixels(),
                "tile mismatch at {k:?}"
            );
        }
    };
    for (a, b) in expected.layers.iter().zip(&actual.layers) {
        assert_eq!(a.id, b.id);
        assert_eq!(a.name, b.name);
        assert_eq!(a.visible, b.visible);
        assert_eq!(a.opacity, b.opacity);
        assert_eq!(a.fill_opacity, b.fill_opacity);
        assert_eq!(a.blend, b.blend);
        assert_eq!(a.mask_default, b.mask_default);
        assert_eq!(a.mask_density, b.mask_density);
        assert_eq!(a.mask_enabled, b.mask_enabled);
        assert_eq!(a.mask.is_some(), b.mask.is_some());
        compare_plane(&a.pixels, &b.pixels);
        if let Some(mask) = &a.mask {
            compare_plane(mask, b.mask.as_ref().unwrap());
        }
    }
}

fn verify_reads(
    run: &mut Run,
    path: &Path,
    expected: &Document,
    stamp: &Stamp,
    focus: Coord,
) -> Result<()> {
    for _ in 0..3 {
        let p = path.to_owned();
        let (restored, token) =
            run.task("full_reopen", Priority::Background, None, move |ctx| {
                mds::load_with_limit(p, DECODE, ctx)
            })?;
        assert_eq!(&token, stamp);
        compare(expected, &restored);
    }
    let doc = expected.clone();
    let p = path.to_owned();
    let samples = run.task("local_read_batch", Priority::Background, None, move |ctx| {
        let mut times = Vec::new();
        let before = Instant::now();
        let mut r = mds::Reader::open(p)?;
        times.push(("directory_open", ns(before.elapsed())));
        let coords: Vec<_> = doc.layers[0].pixels.iter().map(|(c, _)| c).collect();
        for i in 0..101 {
            let c = coords[(i * 127) % coords.len()];
            let before = Instant::now();
            let got = r
                .read_tile(1, false, c, ctx)?
                .ok_or("backdrop page absent")?;
            times.push((
                if i == 0 {
                    "first_read_tile"
                } else {
                    "read_tile"
                },
                ns(before.elapsed()),
            ));
            assert!(got.pixels() == doc.layers[0].pixels.tile(c).unwrap().pixels());
        }
        for (id, mask, source) in [
            (HOT_LAYER, false, &doc.active_layer().pixels),
            (2, true, doc.layers[1].mask.as_ref().unwrap()),
        ] {
            let before = Instant::now();
            let tile = r
                .read_tile(id, mask, focus, ctx)?
                .ok_or("expected layer or mask page")?;
            times.push((
                if mask {
                    "read_mask_tile"
                } else {
                    "read_ink_tile"
                },
                ns(before.elapsed()),
            ));
            assert!(tile.pixels() == source.tile(focus).unwrap().pixels());
        }
        Ok(times)
    })?;
    for (key, value) in samples {
        run.worker.record(key, value);
    }
    for _ in 0..10 {
        let p = path.to_owned();
        let png = run.task("preview_read", Priority::Background, None, move |_| {
            mds::preview(p)
        })?;
        run.bytes.record("preview_png", png.len() as u64);
        let img = run.task("preview_decode", Priority::Background, None, move |_| {
            image::load_from_memory(&png)
                .map(|v| v.to_rgba8())
                .map_err(|e| e.to_string())
        })?;
        let (w, h) = img.dimensions();
        assert!(w > 0 && h > 0 && w.max(h) <= 384);
        for (x, y) in [(0, 0), (w / 2, h / 2), (w - 1, h - 1)] {
            let sx = (2 * x + 1) * expected.width / (2 * w);
            let sy = (2 * y + 1) * expected.height / (2 * h);
            let expected_color =
                sample(expected, sx, sy, true).map(|v| ((u32::from(v) + 128) / 257) as u8);
            assert_eq!(img.get_pixel(x, y).0, expected_color);
        }
    }
    Ok(())
}

fn one(label: &str, size: Coord) -> Result<Value> {
    let started = Instant::now();
    let dir = tempfile::tempdir().map_err(io)?;
    let main = dir.path().join("project.mds");
    let log = dir.path().join("checkpoint.mds");
    let mut run = Run::new()?;
    let (mut editor, focus) = canvas(size)?;
    let generated_ms = started.elapsed().as_secs_f64() * 1000.;
    let total = size[0].div_ceil(EDGE) * size[1].div_ceil(EDGE);
    let backdrop = editor.doc().layers[0].pixels.len();
    let coverage = editor.doc().content_coords().len();
    let stored = editor.doc().stored_tiles();
    let expanded = stored as u64 * tiles::BYTES as u64;
    assert!(expanded < 160 << 20);
    let mut main_stamp = run.write("initial_save", &editor, &main, None, false)?;
    let mut log_stamp = run.write("initial_checkpoint", &editor, &log, None, true)?;
    let mut versions = vec![(main_stamp.generation, editor.snapshot().1)];
    let mut penultimate = None;
    for i in 1..=STROKES {
        draw(&mut editor, focus, i, true);
        assert_eq!(editor.doc().stored_tiles(), stored);
        log_stamp = run.write("stroke_checkpoint", &editor, &log, Some(&log_stamp), true)?;
        if i + 1 == STROKES {
            penultimate = Some(editor.snapshot());
        }
        if i % STEP == 0 {
            main_stamp = run.write("incremental_save", &editor, &main, Some(&main_stamp), false)?;
            versions.push((main_stamp.generation, editor.snapshot().1));
        }
    }
    editor.edit("Rename", |doc| {
        doc.active_mut().name = "Edited paint".into();
        Ok(())
    })?;
    main_stamp = run.write("metadata_only", &editor, &main, Some(&main_stamp), false)?;
    verify_reads(&mut run, &main, editor.doc(), &main_stamp, focus)?;
    let p = main.clone();
    let history = run.task("list_versions", Priority::Background, None, move |ctx| {
        mds::history(p, ctx)
    })?;
    assert_eq!(history.len(), versions.len() + 1);
    for i in [0, versions.len() / 2, versions.len() - 1] {
        let (generation, expected) = &versions[i];
        let g = *generation;
        let p = main.clone();
        let restored = run.task(
            "old_version_reopen",
            Priority::Background,
            None,
            move |ctx| mds::load_version_with_limit(p, g, DECODE, ctx),
        )?;
        compare(expected, &restored);
    }
    let before = main_stamp.len();
    let log_bytes = log_stamp.len();
    let scratch_upper = before * 2 + log_bytes + (32 << 20);
    assert!(scratch_upper < SCRATCH_LIMIT);
    let p = main.clone();
    let token = main_stamp.clone();
    let packed = run.task("compact_keep_three", Priority::Idle, None, move |ctx| {
        mds::compact(p, &token, 3, ctx)
    })?;
    run.record_write("compact_keep_three", &packed);
    assert_eq!(packed.stamp.generation, main_stamp.generation);
    assert!(packed.stamp.len() < before);
    let ctx = Context::standalone();
    let retained = mds::history(&main, &ctx)?;
    assert_eq!(retained, history[..3]);
    let p = main.clone();
    let (updated, updated_token) =
        run.task("reopen_compacted", Priority::Background, None, move |ctx| {
            mds::load_with_limit(p, DECODE, ctx)
        })?;
    assert_eq!(updated_token, packed.stamp);
    compare(editor.doc(), &updated);
    drop(updated);

    // Simulated interrupted append: one missing final byte leaves the
    // earlier commit intact. The repair routine must not modify the source.
    OpenOptions::new()
        .write(true)
        .open(&log)
        .map_err(io)?
        .set_len(log_bytes - 1)
        .map_err(io)?;
    let p = log.clone();
    let recovery = run.task(
        "recover_truncated_checkpoint",
        Priority::Background,
        None,
        move |ctx| mds::recover_with_limit(p, DECODE, ctx),
    )?;
    let (recovered_revision, expected) = penultimate.unwrap();
    assert!(!recovery.warnings.is_empty());
    compare(&expected, &recovery.doc);
    assert_eq!(mds::stamp(&log)?.revision, recovered_revision);
    assert_eq!(fs::metadata(&log).map_err(io)?.len(), log_bytes - 1);
    let peak = process_peak();
    if let Some(value) = peak {
        assert!(value < 2u64 << 30);
    }
    let metrics = json!({
        "case":label,"width":size[0],"height":size[1],"depth_bits":16,
        "layers":editor.doc().layers.len(),"mask_planes":2,
        "tile_edge":EDGE,"canvas_grid_tiles":total,"backdrop_tiles":backdrop,
        "occupied_visible_coordinates":coverage,"sparse_canvas":coverage<total as usize,
        "sparse_layer_planes":true,"occupied_fraction":coverage as f64/total as f64,
        "tile_references_including_masks_and_hidden":stored,"tile_bytes_before_dedup":expanded,
        "synthetic_scene_setup_ms":generated_ms,"one_page_strokes":STROKES,
        "main_thread_ms":run.main.report(1e-6),"worker_service_ms":run.worker.report(1e-6),
        "submit_to_worker_start_ms":run.dispatch.report(1e-6),
        "end_to_end_including_join_ms":run.end_to_end.report(1e-6),
        "bytes":run.bytes.report(1.),"counts":run.counts.report(1.),
        "main_bytes_before_compaction":before,"main_bytes_after_compaction":packed.stamp.len(),
        "journal_bytes_before_truncation":log_bytes,"retained_versions":retained.len(),
        "process_peak_rss_bytes_through_case":peak,
        "conservative_temp_file_bytes":scratch_upper,
        "truncated_tail_bytes":1,"recovered_previous_revision":recovered_revision,
        "verified_rgba16_masks_and_history":true,"seconds":started.elapsed().as_secs_f64(),
    });
    dir.close().map_err(io)?;
    Ok(metrics)
}

fn main() -> Result<()> {
    if cfg!(debug_assertions) {
        return Err("run bench_mds in release mode".into());
    }
    let start = Instant::now();
    let mut cases = Vec::new();
    for (label, size) in CASES {
        let result = one(label, size)?;
        println!(
            "{label} verified, elapsed {:.2}s",
            start.elapsed().as_secs_f64()
        );
        cases.push(result);
    }
    let report = json!({
        "schema":"mousedraw-mds-bench/1","mode":"release","synthetic":true,
        "workload":"Procedural RGBA16 relief, repeated weave, masks, hidden pixels, pressure strokes. Dense 4K backdrop and sparse larger canvases.",
        "method":"One workset worker, one job at a time. Main thread launch ends after submit. Controller waits only to keep samples independent. Filesystem caches are not flushed between reads.",
        "limits":"No physical pen, UI rendering, power cut or hardware latency measurement. Truncation simulates an interrupted final append.",
        "percentile":"nearest rank; inspect sample count for small distributions",
        "memory_source":"Linux VmHWM, cumulative for this process; null if unavailable",
        "process_peak_rss_bytes":process_peak(),
        "byte_accounting":"MDS destination writes and logical file growth; excludes staging, filesystem overhead and write amplification",
        "elapsed_seconds":start.elapsed().as_secs_f64(),"cases":cases,
    });
    let bytes = serde_json::to_vec_pretty(&report).map_err(|e| e.to_string())?;
    let mut out = tempfile::NamedTempFile::new_in(".").map_err(io)?;
    out.write_all(&bytes).map_err(io)?;
    out.as_file().sync_all().map_err(io)?;
    out.persist("mds-report.json").map_err(|e| io(e.error))?;
    println!("Wrote mds-report.json");
    Ok(())
}
