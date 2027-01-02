//! Worker, editor and MDS measurements in one memory-constrained process.
//! No private presets, no real-time assertions on a shared runner.
use super::*;
use mousedraw_ink::{PaintMode, Paper, Texture, blend::Blend};

mod paced;

fn texture(w: u32, h: u32, color: bool) -> Texture {
    let mut n = 1983u32;
    let values = (0..w * h).map(move |_| {
        n = n.wrapping_mul(1664525).wrapping_add(1013904223);
        [
            (n >> 2) as u16,
            (n >> 10) as u16,
            n as u16,
            (n >> 16) as u16,
        ]
    });
    if color {
        Texture::colored(w, h, values.collect()).unwrap()
    } else {
        Texture::new(w, h, values.map(|p| p[3]).collect()).unwrap()
    }
}

pub(super) fn preset(kind: &str, size: u32) -> Brush {
    let mut b = Brush {
        size: size as f32,
        spacing: 0.085,
        opacity: 0.76,
        flow: 0.52,
        hardness: 0.63,
        stabilization: 0.,
        minimum_size: 0.41,
        texture: Some(texture(67, 59, false)),
        texture_angle: 0.39,
        texture_strength: 0.81,
        texture_scale: 1.31,
        ..Brush::studio_default(Tool::Brush)
    };
    match kind {
        "grain" => (),
        "paper" => {
            b.paper = Some(Paper {
                depth: 0.62,
                stretch: 1.17,
            })
        }
        "mono" | "color" | "multiply" => {
            b.tip = Some(texture(97, 89, kind == "color"));
            b.angle = 0.43;
            b.ratio = 0.82;
            if kind == "multiply" {
                b.paint_mode = PaintMode::Color(Blend::Multiply);
            } else {
                b.paper = Some(Paper {
                    depth: 0.71,
                    stretch: 1.25,
                });
            }
        }
        _ => panic!("unknown brush"),
    }
    b
}

fn contact(name: &str, size: u32, edge: u32, i: usize) -> (StrokeSpec, impl Fn(u64) -> InkPoint + use<>) {
    let spec = StrokeSpec {
        brush: preset(name, size),
        seed: 4001 + i as u64,
        color: [1751, 32133, (12345 + 3913 * i) as u16, 65535],
        tool: Tool::Brush,
    };
    let point = move |t: u64| {
        let mid = edge as f32 * 0.5;
        InkPoint::new(
            mid - 768. + 48. * t as f32,
            mid + ((t as i32 % 16 - 8).abs() - 4) as f32 * 28. + (i % 6) as f32 * 33.,
            0.6 + (t % 7) as f32 * 0.063,
            i as u64 * 200_000 + t * 4167,
        )
    };
    (spec, point)
}

fn record_plane(hash: &mut Sha256, doc: &Document) {
    for (xy, p) in doc.current_plane().iter() {
        hash.update(bytemuck::bytes_of(&xy));
        hash_page(hash, p);
    }
}

fn plane_digest(doc: &Document) -> [u8; 32] {
    let mut hash = Sha256::new();
    record_plane(&mut hash, doc);
    hash.finalize().into()
}

// Runs only in the unmeasured fixture process. Deliver the same 33
// hardware events individually, with no worker packets, split tiles,
// compact prefix, pressure hint, archive or automatic replay.
fn reference(doc: Document, names: &str, size: u32, edge: u32) {
    let mut states = vec![plane_digest(&doc)];
    let mut editor = Editor::new(doc);
    let mut progress = Sha256::new();
    for (i, name) in names.split(',').enumerate() {
        let (spec, point) = contact(name, size, edge, i);
        assert!(editor.begin(spec));
        for t in 0..32 { let _ = editor.push(point(t)); }
        assert!(editor.end_at(point(32)) && !editor.stroke_refused());
        record_plane(&mut progress, editor.doc());
        states.push(plane_digest(editor.doc()));
    }
    let mut history = Sha256::new();
    for state in states[..states.len()-1].iter().rev().chain(&states[1..]) {
        history.update(state);
    }
    eprintln!("serial_truth {} {:x} {:x}", fingerprint(editor.doc()).0, progress.finalize(), history.finalize());
}

// Let the real history spool complete between large contacts. Waiting for
// disk is outside the measured contact, and is timed separately.
fn settle_history(desk: &mut crate::desk::Desk) -> u128 {
    let start = Instant::now();
    desk.now += 1.;
    desk.poll_resources();
    while desk.resources.cold.busy() {
        assert!(start.elapsed().as_secs() < 90, "spool stalled");
        std::thread::sleep(std::time::Duration::from_millis(1));
        desk.poll_resources();
    }
    assert!(desk.resources.warning.is_empty(), "{} scratch={:?}", desk.resources.warning,
        desk.resources.spool.as_ref().and_then(|(_, disk)| disk.last_scratch_failure()));
    start.elapsed().as_micros()
}

fn recovered_mib(total: u32) -> u32 {
    (total.saturating_mul(2) / 3).min(2048)
}

// Count submissions even when an already running job finishes during the
// check. A refusal before the scheduler must not admit *or* reject a job.
fn submissions(desk: &crate::desk::Desk) -> (u64, u64) {
    let stats = desk.resources.queue().unwrap().stats();
    (stats.completed + stats.cancelled + (stats.queued + stats.running) as u64, stats.rejected)
}

// The OS signal run keeps zero headroom through every contact and resident
// undo. Exercise the first genuine cold read before reporting more free RAM.
fn refuse_cold_undo(desk: &mut crate::desk::Desk, target: usize, total: u32) -> u128 {
    const LOW: &str = "系统可用内存过低，暂时无法恢复较早的历史记录";
    assert_eq!(desk.memory, Some((0, total, true)));
    assert!(!desk.resources.cold.busy());
    assert_ne!(desk.message, LOW);
    let id = desk.editor.waiting_for(false).expect("cold undo required");
    let cursor = desk.editor.history_cursor();
    assert_eq!(cursor, target + 1);
    let timeline = |editor: &Editor| {
        let points = (0..editor.history_len()).map(|i| {
            let p = editor.history_point(i).unwrap();
            (p.revision, p.label.to_owned(), p.parked)
        }).collect::<Vec<_>>();
        (editor.revision(), editor.history_bytes(), points, editor.parked().collect::<Vec<_>>())
    };
    let history = timeline(&desk.editor);
    let picture = fingerprint(desk.editor.doc()).0;
    let jobs = submissions(desk);
    let start = Instant::now();
    desk.step_history(false);
    let refused_us = start.elapsed().as_micros();
    assert_eq!(desk.message, LOW);
    assert_eq!(desk.editor.history_cursor(), cursor);
    assert_eq!(desk.editor.waiting_for(false), Some(id));
    assert!(!desk.resources.cold.busy());
    assert_eq!(submissions(desk), jobs);
    assert_eq!(timeline(&desk.editor), history);
    assert_eq!(fingerprint(desk.editor.doc()).0, picture);
    // Only the platform report changes. Do not expire trim, reconfigure a
    // quota, pump a resource frame or move the history cursor ourselves.
    desk.event(crate::Event::MemoryBudget {
        total_mib: total, available_mib: recovered_mib(total), low: false,
    });
    assert_eq!(desk.memory, Some((recovered_mib(total), total, false)));
    assert_eq!(desk.editor.waiting_for(false), Some(id));
    assert_eq!(desk.editor.history_cursor(), cursor);
    assert_eq!(submissions(desk), jobs);
    assert!(!desk.resources.cold.busy());
    refused_us
}

// Address-space pressure can come from executable mappings and reserved
// heap arenas even when the pixel payload would easily fit. These are
// Linux diagnostics only. Never emit file names or address mappings.
fn counters<const N: usize>(keys: [&str; N]) -> [usize; N] {
    // Avoid growing a String just as an allocation reaches the process cap.
    use std::io::Read;
    let mut bytes = [0; 4096];
    let len = std::fs::File::open("/proc/self/status")
        .and_then(|mut file| file.read(&mut bytes)).unwrap_or(0);
    let status = std::str::from_utf8(&bytes[..len]).unwrap_or_default();
    keys.map(|key| status.lines().find_map(|line| line.strip_prefix(key)?
        .split_whitespace().next()?.parse::<usize>().ok()).unwrap_or(0))
}

// The test thread may be using the main heap or an anonymous arena.
// Report only aggregate KiB. An unavailable main mapping returns zero.
fn heap_kib() -> usize {
    use std::io::Read;
    let mut bytes = [0; 8192];
    let Ok(mut file) = std::fs::File::open("/proc/self/maps") else { return 0; };
    let mut pos = 0;
    while pos < bytes.len() {
        let Ok(n) = file.read(&mut bytes[pos..]) else { break; };
        if n == 0 { break; }
        pos += n;
    }
    bytes[..pos].split(|b| *b == b'\n').find_map(|line| {
        if !line.ends_with(b"[heap]") { return None; }
        let range = std::str::from_utf8(line).ok()?.split_ascii_whitespace().next()?;
        let (start, end) = range.split_once('-')?;
        let length = usize::from_str_radix(end, 16).ok()?.checked_sub(usize::from_str_radix(start, 16).ok()?)?;
        Some(length >> 10)
    }).unwrap_or(0)
}

// Only built in the opt-in Linux diagnostic harness. Inspect counts
// already maintained by the allocator. Do not walk or retain a second
// copy of the application graph, record addresses or change any settings.
pub(in crate::paint) fn trace_heap(stage: &str) {
    #[cfg(all(target_os = "linux", target_env = "gnu", feature = "heap-trace"))]
    {
        // SAFETY. glibc mallinfo2 has no pointer arguments. Its counters
        // are returned by value on the synthetic Linux runner.
        let info = unsafe { libc::mallinfo2() };
        let [vm, data, workers] = counters(["VmSize:", "VmData:", "Threads:"]);
        eprintln!("lean_step arena {stage} vm={vm} data={data} workers={workers} arena={} used={} free={} maps={} holes={} main_tail={} mappings={}",
            info.arena >> 10, info.uordblks >> 10, info.fordblks >> 10, info.hblkhd >> 10,
            info.ordblks, info.keepcost >> 10, info.hblks);
    }
    let _ = stage;
}

fn trace_space(doc: &Document, stage: &str) {
    trace_heap(stage);
    let counters = counters(["VmSize:", "VmData:", "VmExe:", "VmLib:", "VmStk:", "VmPeak:", "Threads:"]);
    let payload = doc.layers.iter()
        .flat_map(|l| std::iter::once(&l.pixels).chain(l.mask.iter()))
        .flat_map(|plane| plane.iter()).map(|(_, p)| p.buffer_bytes()).sum::<usize>();
    let active = doc.current_plane().iter().map(|(_, p)| p.buffer_bytes()).sum::<usize>();
    eprintln!("lean_step virtual {stage} {counters:?} doc={} active={} heap={}", payload >> 10, active >> 10, heap_kib());
}

// Linux only. The seed runs in a separate process.
pub(super) fn rss() -> [u64; 2] {
    counters(["VmRSS:", "VmHWM:"]).map(|v| v as u64)
}

#[test]
#[ignore = "run in a dedicated process for comparable peak resident memory"]
fn synthetic_layered_brush() {
    let arg = |name, default| std::env::var(name).map_or(default, |v| v.parse::<u32>().unwrap());
    let total_mib = arg("MD_TEST_MEMORY_MIB", 2048);
    let edge = arg("MD_TEST_CANVAS_EDGE", 4096);
    let full = arg("MD_TEST_COVER_BACKGROUNDS", 0);
    let burst = arg("MD_TEST_BURST", 0) != 0;
    let inject = burst && arg("MD_TEST_SYNTHETIC_TRIM", 1) != 0;
    let size = arg("MD_TEST_BRUSH_SIZE", 512);
    let layers = arg("MD_TEST_LAYERS", if edge > 4096 { 128 } else { 48 });
    let depth = match arg("MD_TEST_BITS", 8) {
        8 => Depth::Eight,
        16 => Depth::Sixteen,
        _ => panic!("use 8 or 16 bit"),
    };
    let dense = arg("MD_TEST_TEXTURED", 1) != 0;
    let names = std::env::var("MD_TEST_BRUSHES")
        .unwrap_or_else(|_| "grain,paper,mono,color,multiply".to_string());
    assert!((1..=4096).contains(&size) && (2..=256).contains(&layers));
    assert!((2048..=16384).contains(&edge) && edge % EDGE == 0);
    let verify = std::env::var_os("MD_TEST_SERIAL_TRUTH").is_some();
    let root = tempfile::tempdir().unwrap();
    let path = root.path().join("ink.mds");
    let ctx = Context::standalone();
    let initial = if let Ok(expected) = std::env::var("MD_TEST_SEED_DIGEST") {
        // The harness prepares a fresh directory. Always save into this
        // test's own temporary copy, never mutate the reference fixture.
        assert_eq!(expected.len(), 64);
        std::fs::copy("generated.mds", &path).unwrap();
        expected
    } else {
        let doc = layered_fixture(edge, layers, depth, dense, full);
        mds::checkpoint(&path, &doc, None, 1, &ctx).unwrap();
        let digest = fingerprint(&doc).0;
        if std::env::var_os("MD_TEST_SEED_ONLY").is_some() {
            let mut file = std::fs::File::create_new("generated.mds").unwrap();
            std::io::copy(&mut std::fs::File::open(path).unwrap(), &mut file).unwrap();
            eprintln!("seed_digest {digest}");
            if verify { reference(doc, &names, size, edge); }
            return;
        }
        digest
    };
    let trace_shallow = arg("MD_TEST_SHALLOW_TRACE", 0) != 0;
    #[cfg(feature = "heap-trace")]
    mousedraw_workset::Spool::trace_writer(trace_shallow);
    if trace_shallow { trace_heap("initial"); }
    let mut memory = vec![rss()];
    let mut desk = crate::desk::Desk::new(root.path().to_owned(), true, None);
    if trace_shallow { trace_heap("desk"); }
    desk.event(crate::Event::MemoryBudget {
        total_mib,
        available_mib: arg("MD_TEST_FREE", total_mib * 2 / 3),
        low: arg("MD_TEST_OS_LOW", 0) != 0,
    });
    let trace = arg("MD_TEST_SCRATCH_TRACE", 0) == 1;
    let channels = arg("MD_TEST_CENSUS", 0) == 1;
    // The isolated diagnostic measures how many bytes would be needed
    // beyond the production cap. The acceptance run never changes this.
    if trace { desk.resources.limits.scratch = 2048; }
    desk.poll_resources();
    let pool = desk.resources.queue().unwrap();
    let cap = desk.resources.limits.bytes();
    let open = || {
        let file = path.clone();
        pool.submit(Priority::Interactive, cap, move |ctx| {
            mds::load_for_editing(file, cap, ctx)
        })
        .unwrap()
        .join()
        .unwrap()
    };
    if trace_shallow { trace_heap("before_read"); }
    let start = Instant::now();
    let (doc, base) = open();
    let open_us = start.elapsed().as_micros();
    if trace_shallow { trace_heap("loaded"); }
    memory.push(rss());
    assert_eq!(doc.layers.len(), layers as usize);
    let (before, loaded_bytes) = fingerprint(&doc);
    if trace_shallow { trace_heap("checked"); }
    let audit = |doc: &Document| {
        if full == 0 {return [0; 5];}
        let mut unique = std::collections::HashSet::new();
        let mut references = 0usize;
        let mut links = 0usize;
        let mut resident = 0usize;
        for layer in &doc.layers {
            for t in std::iter::once(&layer.pixels).chain(layer.mask.iter()) {
                for (_, page) in t.iter() {
                    links += 1;
                    references += (page.buffer_bytes()+512).min(BYTES);
                    if unique.insert(Arc::as_ptr(page)) { resident += page.buffer_bytes(); }
                }
            }
        }
        [links, unique.len(), resident, references, cap]
    };
    let pages_open = audit(&doc);
    if full>0 {eprintln!("dense_open {pages_open:?}");}
    assert_eq!(before, initial);
    desk.editor = Editor::new(doc);
    // Reattach the configured budget after replacing the empty editor.
    desk.poll_resources();
    let mut idle_us = 0;
    let mut parked = 0;
    let mut history = Vec::new();
    let mut original = Vec::new();
    // Keep only weak handles. A probe must never force a COW detach.
    let mut watched = std::env::var_os("MD_TEST_EDIT_BASE").map(|_| {
        desk.editor.doc().current_plane().iter().map(|(_, tile)|
            (Arc::downgrade(tile), tile.buffer_bytes())).collect::<Vec<_>>()
    });
    let mut samples = Vec::new();
    let mut peak_backlog = 0;
    let mut dispatch = Vec::new();
    let mut progress = Sha256::new();
    let check_idle = arg("MD_TEST_PACK", 0) == 1;
    let mut storage = Vec::new();
    let mut reclaim = Vec::new();
    // Keep no pixels alive for the probe. Report the part of the live
    // working set that is explained by pages seen since opening the file.
    let profiling = arg("MD_TEST_HISTORY_TRACE", 0) != 0;
    let mut pages = std::collections::HashMap::new();
    let mut checkpoints = Vec::new();
    let mut sample = |d: &crate::desk::Desk| {
        if !profiling { return; }
        let mut active = std::collections::HashSet::new();
        let mut bytes = 0;
        for layer in &d.editor.doc().layers {
            for plane in std::iter::once(&layer.pixels).chain(layer.mask.iter()) {
                for (_, page) in plane.iter() {
                    let id = Arc::as_ptr(page);
                    if active.insert(id) {
                        bytes += page.buffer_bytes();
                        pages.entry(id).or_insert_with(|| Arc::downgrade(page));
                    }
                }
            }
        }
        let mut other = 0;
        pages.retain(|key, page| {
            let Some(live) = page.upgrade() else { return false; };
            if !active.contains(key) { other += live.buffer_bytes(); }
            true
        });
        let on_disk = d.resources.spool.as_ref().map_or(0, |(_, disk)| disk.used_bytes());
        checkpoints.push([bytes as u64 / 1024, other as u64 / 1024, on_disk / 1024, rss()[0]]);
    };
    sample(&desk);
    if trace_shallow { trace_space(desk.editor.doc(), "open"); eprintln!("lean_step open {:?} {loaded_bytes} cap={cap}", rss()); }
    let mut paced = std::env::var("MD_TEST_PACED_PAINT").is_ok_and(|v| v == "1").then(|| {
        desk.event(crate::Event::RefreshHz(120.));
        Vec::with_capacity(names.split(',').count())
    });
    for (i, name) in names.split(',').enumerate() {
        #[cfg(feature = "heap-trace")]
        if trace_shallow && name == "multiply" { mousedraw_canvas::Tiles::trace_multiply(); }
        let (spec, point) = contact(name, size, edge, i);
        let first_mark = paced.as_ref().map(|_| paced::prepare(&mut desk, &spec, &point));
        #[cfg(feature = "heap-trace")]
        if trace_shallow {
            eprintln!("lean_step pen_clock id={} clock_us={}", i + 1,
                mousedraw_workset::Spool::writer_clock_us());
        }
        let start = Instant::now();
        assert!(desk.paint.start(&mut desk.editor, spec, point(0)));
        dispatch.push(start.elapsed().as_micros());
        if burst {
            desk.now += 0.2;
            if inject && i == 1 { desk.event(crate::Event::MemoryPressure); }
            desk.poll_resources();
        }
        if let (Some(rows), Some(first_mark)) = (&mut paced, first_mark) {
            let row = paced::drive(&mut desk, &point, i, start, first_mark, inject && i == 1);
            peak_backlog = peak_backlog.max(row.peak_backlog);
            samples.push((name, u128::from(row.total_us), u128::from(row.lift_us)));
            rows.push(row);
        } else {
            for t in 1..32 {
                desk.paint.point(&mut desk.editor, point(t));
                peak_backlog = peak_backlog.max(desk.paint.backlog());
                if t % 8 == 0 {
                    desk.paint
                        .packet_complete(&mut desk.editor, &mut desk.timing, Instant::now());
                }
            }
            let release = Instant::now();
            desk.paint.release_at(&mut desk.editor, point(32), release);
            desk.paint.finish_all(&mut desk.editor, &mut desk.timing);
            samples.push((
                name,
                start.elapsed().as_micros(),
                release.elapsed().as_micros(),
            ));
        }
        memory.push(rss());
        assert!(desk.paint.worker_available());
        history.push(desk.editor.history_bytes());
        if trace_shallow {
            #[cfg(feature = "heap-trace")]
            if name == "multiply" { mousedraw_canvas::Tiles::trace_multiply(); }
            trace_space(desk.editor.doc(), name);
            eprintln!("lean_step {i} {name} {:?} used={} park={} done={}", memory.last().unwrap(),
                desk.editor.history_bytes(), desk.editor.parked().count(), desk.paint.committed);
        }
        if let Some(watched) = watched.take() {
            let mut bytes = [0usize; 4];
            for (page, size) in watched {
                let live = page.upgrade().expect("first undo snapshot must still be live");
                let now = live.buffer_bytes();
                bytes[0] += 1;
                bytes[1] += size;
                bytes[2] += now;
                bytes[3] += usize::from(now > size);
            }
            original.push(bytes);
        }
        assert_eq!(desk.editor.history_cursor(), i + 1,
            "after {name}, committed={}, resident={history:?}, parked={parked}, limit={cap}",
            desk.paint.committed);
        if burst {
            // No idle barrier or forced IO completion between contacts.
            desk.poll_resources();
            parked = parked.max(desk.editor.parked().count());
        } else if size == 4096 {
            idle_us += settle_history(&mut desk);
            parked = parked.max(desk.editor.parked().count());
        }
        sample(&desk);
        if check_idle {
            // Advance the simulated idle clock separately from the timed input.
            // Never artificially trigger an operating-system trim.
            let measure = |d: &crate::desk::Desk| {
                let mut data = [0usize; 6];
                for (_, tile) in d.editor.doc().current_plane().iter() {
                    data[0] += 1;
                    data[1] += tile.buffer_bytes();
                    let p = tile.read_pixels();
                    let Some(ink) = p.iter().find(|v| **v != [0; 4]) else { continue; };
                    let single = p.iter().all(|v| v[..3] == ink[..3]);
                    let edge = !single && p.iter().all(|v| *v == [0; 4] || v[..3] == ink[..3]);
                    data[2] += single as usize;
                    data[3] += edge as usize;
                    data[4] += p.iter().all(|v| v.iter().all(|c| *c % 257 == 0)) as usize;
                    data[5] += p.iter().all(|v| v[3] == u16::MAX) as usize;
                }
                data
            };
            let rev = desk.editor.revision();
            let before = measure(&desk);
            desk.raw.focused = true;
            desk.gallery.open = false;
            let started = Instant::now();
            let ready = rss();
            let rounds = arg("MD_TEST_STANDBY", 140);
            for _ in 0..rounds {
                desk.now += 0.25;
                desk.poll_resources();
                std::thread::sleep(std::time::Duration::from_millis(2));
            }
            reclaim.push((started.elapsed().as_micros(), ready[0], rss()[0]));
            let after = measure(&desk);
            assert_eq!(desk.editor.revision(), rev);
            assert_eq!(before[2..], after[2..]);
            storage.push([before, after]);
        }
        if channels { profile::channels(&desk, i + 1); }
        if trace {
            idle_us += settle_history(&mut desk);
            profile::layers(&desk, i + 1);
        }
        record_plane(&mut progress, desk.editor.doc());
    }
    assert_eq!(desk.paint.backlog(), 0);
    assert_eq!(desk.paint.committed as usize, samples.len());
    if trace_shallow { eprintln!("lean_step after_paint {:?}", rss()); }
    let (painted, painted_bytes) = fingerprint(desk.editor.doc());
    assert_ne!(painted, initial);
    let pages_finish = audit(desk.editor.doc());
    if full>0 {eprintln!("dense_finish {pages_finish:?}");}
    // Advancing the idle clock can spill smaller pens too. Never
    // inspect the cursor while a cold step still has a live ticket.
    let cold = burst || check_idle || size == 4096;
    if burst || check_idle {
        idle_us += settle_history(&mut desk);
        parked = parked.max(desk.editor.parked().count());
    }
    if trace_shallow { trace_space(desk.editor.doc(), "ready"); }
    let restore = Instant::now();
    let mut steps = Vec::new();
    let mut switched = Sha256::new();
    let mut verify_us = 0u128;
    let signals = std::env::var("MD_TEST_PRESSURE_SIGNALS").is_ok_and(|v| v == "1");
    let initial_budget = desk.memory.unwrap();
    let expect_delay = signals && initial_budget == (0, total_mib, true);
    let mut delayed = None;
    let mut jump = |desk: &mut crate::desk::Desk, redo: bool, i: usize| {
        let mut start = Instant::now();
        let parked = desk.editor.waiting_for(redo).is_some();
        if trace_shallow {
            trace_space(desk.editor.doc(), if redo { "redo" } else { "undo" });
            eprintln!("lean_step history redo={redo} to={i} parked={parked} used={} resident={:?}",
                      desk.editor.history_bytes(), rss());
        }
        let retry = expect_delay && delayed.is_none() && !redo && parked;
        let previous = if retry {
            let refused_us = refuse_cold_undo(desk, i, total_mib);
            delayed = Some((steps.len(), i, refused_us, start.elapsed().as_micros()));
            let previous = submissions(desk);
            start = Instant::now();
            Some(previous)
        } else { None };
        desk.step_history(redo);
        if let Some((accepted, rejected)) = previous {
            assert!(desk.resources.cold.busy(), "retry did not schedule the cold read");
            assert_eq!(submissions(desk), (accepted + 1, rejected));
        }
        // Measure the visible editor switch separately from any consecutive
        // write-back. Do not send the next command before the prior read.
        if cold && desk.editor.history_cursor() != i {
            desk.now += 1.;
            while desk.resources.cold.busy() && desk.editor.history_cursor() != i {
                assert!(start.elapsed().as_secs() < 90, "restore stalled");
                desk.poll_resources();
                if desk.editor.history_cursor() != i {
                    std::thread::sleep(std::time::Duration::from_millis(1));
                }
            }
        }
        let switched_us = start.elapsed().as_micros();
        if trace_shallow { trace_space(desk.editor.doc(), "switched"); }
        assert_eq!(desk.editor.history_cursor(), i, "{}", desk.message);
        sample(desk);
        let drained_us = if cold { settle_history(desk) } else { 0 };
        sample(desk);
        steps.push((parked, switched_us, drained_us));
        if verify {
            let at = Instant::now();
            switched.update(plane_digest(desk.editor.doc()));
            verify_us += at.elapsed().as_micros();
        }
    };
    for i in (0..samples.len()).rev() {
        jump(&mut desk, false, i);
    }
    assert_eq!(fingerprint(desk.editor.doc()).0, initial);
    for i in 1..=samples.len() {
        jump(&mut desk, true, i);
    }
    let restore_us = restore.elapsed().as_micros();
    assert_eq!(delayed.is_some(), expect_delay, "zero headroom must exercise a refused cold undo");
    let history_signal = signals.then(|| {
        let retry = delayed.map(|(index, target, refused_us, delay_us)| {
            let (parked, switch_us, drain_us) = steps[index];
            assert!(parked && index < samples.len());
            serde_json::json!({
                "undo":index + 1, "target":target, "refused_us":refused_us,
                "check_and_recover_us":delay_us - refused_us, "recovered_free_mib":recovered_mib(total_mib),
                "switch_us":switch_us, "drain_us":drain_us,
            })
        });
        serde_json::json!({
            "free_mib":initial_budget.0, "low":initial_budget.2, "delayed":retry.is_some(),
            "direct_steps":steps.len() - usize::from(retry.is_some()), "retry":retry,
        })
    });
    if verify { eprintln!("history_check {:x} {verify_us}", switched.finalize()); }
    let scratch = desk.resources.spool.as_ref().map_or(0, |(_, disk)| disk.used_bytes());
    if trace { eprintln!("trace_final {scratch}"); }
    if verify {
        eprintln!("writer_scans {}", desk.resources.spool.as_ref().map_or(0, |(_, disk)| disk.index_fallbacks()));
        eprintln!("writer_restarts {}", desk.resources.spool.as_ref().map_or(0, |(_, disk)| disk.scratch_restarts()));
    }
    let mut after_idle = None;
    if arg("MD_TEST_RELEASE_IDLE", 0) != 0 {
        let count = desk.editor.parked().count();
        let pool = desk.resources.queue().unwrap();
        // Wait out the actual four-second eligibility window without
        // spinning a fake display loop or advancing the system clock.
        std::thread::sleep(std::time::Duration::from_millis(4100));
        desk.now += 4.1;
        let at = Instant::now();
        desk.poll_resources();
        let notify = at.elapsed().as_micros();
        loop {
            let stats = pool.stats();
            if stats.queued == 0 && stats.running == 0 { break; }
            assert!(at.elapsed().as_secs() < 12, "expiry did not drain");
            std::thread::sleep(std::time::Duration::from_millis(1));
        }
        let released = at.elapsed().as_micros();
        let bytes = desk.resources.spool.as_ref().map_or(0, |(_, disk)| disk.used_bytes());
        assert_eq!(desk.editor.history_cursor(), samples.len());
        assert_eq!(desk.editor.parked().count(), count);
        assert!(bytes <= scratch, "idle scratch grew {scratch}->{bytes}");
        after_idle = Some((bytes, notify, released, count, rss()));
    }
    memory.push(rss());
    assert_eq!(fingerprint(desk.editor.doc()).0, painted);
    let start = Instant::now();
    if trace_shallow { trace_space(desk.editor.doc(), "save"); eprintln!("lean_step save {:?}", rss()); }
    let saved = mds::save_with_limit(&path, desk.editor.doc(), Some(&base), 2, cap, &ctx).unwrap();
    let save_us = start.elapsed().as_micros();
    memory.push(rss());
    let rounds = arg("MD_TEST_REOPEN", 1);
    let tracked = (rounds > 1).then(|| desk.editor.doc().layers.iter()
        .flat_map(|layer| layer.pixels.iter().map(|(_, t)| Arc::downgrade(t)))
        .collect::<Vec<_>>());
    drop(desk);
    if trace_shallow { trace_heap("dropped"); }
    let mut churn = Vec::new();
    let mut retaining = [0; 2];
    if let Some(tracked) = tracked {
        retaining = [tracked.iter().filter(|p| p.strong_count() > 0).count(), tracked.len()];
        drop(tracked);
        churn.push((0, rss()));
    }
    let start = Instant::now();
    if trace_shallow { eprintln!("lean_step reopen {:?}", rss()); }
    let (fresh, stamp) = open();
    let reopen_us = start.elapsed().as_micros();
    memory.push(rss());
    assert_eq!(stamp.generation, saved.stamp.generation);
    assert_eq!(fingerprint(&fresh).0, painted);
    if rounds > 1 {
        churn.push((reopen_us, rss()));
        let expected_generation = saved.stamp.generation;
        drop((fresh, stamp, saved.stamp, base));
        churn.push((0, rss()));
        for _ in 1..rounds {
            let start = Instant::now();
            let (next, generation) = open();
            let us = start.elapsed().as_micros();
            assert_eq!(generation.generation, expected_generation);
            assert_eq!(fingerprint(&next).0, painted);
            churn.push((us, rss()));
            drop((next, generation));
            churn.push((0, rss()));
        }
    }
    if let Some(rows) = paced {
        paced::report(&rows);
    }
    eprintln!(
        "layered_brush {}",
        serde_json::json!({
            "after_idle":after_idle,"scratch":scratch,"edge": edge,"layers": layers, "total_mib":total_mib,"dense":dense,"size":size,
            "bits":if depth==Depth::Eight{8}else{16},"loaded_bytes":loaded_bytes,
            "rss_hwm_kib":memory,"churn":churn,"retaining":retaining,"pages_open":pages_open,"pages_finish":pages_finish,
            "painted_bytes":painted_bytes,"open_us":open_us,"save_us":save_us,
            "checkpoints":checkpoints,"switch_us":steps,"history_signal":history_signal,"reclaim":reclaim,"original":original,
            "written_bytes":saved.stats.written_bytes,"encoded_tiles":saved.stats.encoded_tiles,
            "shared_planes":saved.stats.shared_planes,"shared_tiles":saved.stats.shared_tiles,
            "storage":storage,"idle_us":idle_us,"parked":parked,"history":history,"restore_us":restore_us,
            "full":full,"burst":burst,"down_dispatch_us":dispatch,"peak_backlog":peak_backlog,
            "reopen_us":reopen_us,"samples":samples,"initial":initial,"painted":painted,
            "progress":format!("{:x}",progress.finalize())
        })
    );
}
