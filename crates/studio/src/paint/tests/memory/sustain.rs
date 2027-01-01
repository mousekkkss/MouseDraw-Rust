//! Dedicated process, synthetic inputs only. The windowless driver never
//! treats OS pressure injection as a temperature or frame-rate measurement.
use super::*;
use crate::{Event, desk::Desk};
use mousedraw_delta::digest;
use std::{thread, time::Duration};

fn until(d: &mut Desk, what: &str, ready: impl Fn(&Desk) -> bool) -> u128 {
    let start = Instant::now();
    loop {
        d.paint.poll(&mut d.editor, &mut d.timing);
        d.poll_resources();
        d.tick_projects();
        assert!(d.resources.warning.is_empty(), "{what} {}", d.resources.warning);
        assert!(d.projects.current.io.warning().is_none(), "{what}");
        if ready(d) { return start.elapsed().as_micros(); }
        assert!(start.elapsed() < Duration::from_secs(120), "{what} timed out");
        thread::sleep(Duration::from_millis(1));
    }
}

fn ready(d: &Desk) -> bool {
    !d.projects.current.io.busy() && !d.editor.committed_unsaved()
        && d.projects.current.path.is_some()
}

fn recipe(group: usize, index: usize, size: u32) -> StrokeSpec {
    let mut brush = complex::preset(
        ["grain", "paper", "color", "multiply", "mono", "grain", "paper", "grain"][index],
        if index == 1 { size } else { [96, 0, 128, 96, 64, 45, 36, 67][index] });
    let tool = match index {
        4 => { brush.dual = Some(mousedraw_ink::DualTip::default()); Tool::Brush }
        5 => { brush.wetness = 0.65; brush.dilution = 0.24; Tool::Brush }
        6 if group % 2 == 0 => Tool::Eraser,
        6 => { brush.smudge_strength = 0.68; Tool::Smudge }
        _ => Tool::Brush,
    };
    let seed = (group * 8 + index) as u64 + 1801;
    let color = [1351, 3723, 2597, 0].map(|mul| (65535 + seed * mul) as u16);
    StrokeSpec { brush: brush.normalized(), tool, color, seed }
}

fn quantiles(v: &mut [u128]) -> [u128; 4] {
    v.sort_unstable();
    [50usize, 95, 99, 100].map(|q| v[(q * v.len()).div_ceil(100) - 1])
}

#[test]
#[ignore = "dedicated restricted process with repeated saves and hibernation"]
fn constrained_session() {
    let arg = |key| std::env::var(key).unwrap().parse::<u32>().unwrap();
    let mem = arg("MD_TEST_MEMORY_MIB");
    let size = arg("MD_TEST_BRUSH_SIZE");
    let groups = arg("MD_TEST_CYCLES") as usize;
    let hour = std::env::var_os("MD_TEST_HOUR").is_some();
    if hour { assert_eq!(groups, 16384); } else { assert!((2..=240).contains(&groups)); }
    assert!((64..=1024).contains(&size));
    let rounds = 8;
    let started = Instant::now();
    let root = tempfile::tempdir().unwrap();
    let mut d = Desk::new(root.path().to_path_buf(), true, None);
    d.size = [1280, 800];
    d.projects.delay_ms = 650;
    d.projects.dormant_after = 0;
    let room = |low| Event::MemoryBudget {
        total_mib: mem, available_mib: if low { 180 } else { mem * 2 / 3 }, low,
    };
    d.event(room(false));
    d.poll_resources();
    d.open_generated(Document::new(512, 256, Depth::Eight).unwrap(), "Spare".into());
    until(&mut d, "new", ready);
    let spare = d.projects.current.key;
    let cap = d.resources.limits.bytes();
    let pool = d.resources.queue().unwrap();
    let read = |file: std::path::PathBuf| pool.submit(Priority::Interactive, cap, move |ctx| {
        mds::load_for_editing(file, cap, ctx)
    }).unwrap().join().unwrap();
    let (doc, _) = read("generated.mds".into());
    let edge = doc.width;
    assert_eq!(edge, arg("MD_TEST_CANVAS_EDGE"));
    assert_eq!(fingerprint(&doc).0, std::env::var("MD_TEST_SEED_DIGEST").unwrap());
    d.open_generated(doc, "Generated".into());
    until(&mut d, "main", ready);
    let main = d.projects.current.key;
    assert_eq!(d.projects.tabs.len(), 1);
    let mut samples = 0;
    let mut down = Vec::new();
    let mut settle = Vec::new();
    let mut save = Vec::new();
    let mut reopen = Vec::new();
    let mut sleep = Vec::new();
    let mut wake = Vec::new();
    let mut undo = Vec::new();
    let mut memory = vec![];
    let mut peak_backlog = 0;
    let mut last = [0u8; 32];
    let mut first = None;
    let mut committed = 0u64;
    let mut peak_scratch = 0u64;
    let mut clocks = Vec::new();
    let mut completed = 0;
    let mut peak_history = 0usize;
    let painting_from = Instant::now();
    for group in 0..groups {
        d.event(room(group % 4 == 2));
        d.event(Event::ThermalLevel([0, 2, 3, 0][group % 4]));
        d.event(Event::PowerSaver(group % 4 == 1));
        d.event(Event::RefreshHz([60., 90., 120., 144.][group % 4]));
        d.poll_resources();
        let start_us = (d.now * 1e6).ceil() as u64 + 100_000;
        let before = d.editor.doc().clone();
        let prior = d.paint.committed;
        let mut lines = Vec::new();
        for index in 0..rounds {
            let count = [4, 29, 97, 18, 32, 52, 33, 161][index];
            let spec = recipe(group, index, size);
            let trail: Vec<_> = (0..count).map(|n| {
                let x = n as f32 / (count - 1) as f32;
                let a = (x * 6. - 3.).abs();
                let mut p = InkPoint::new(
                    edge as f32 * 0.5 + (x - 0.5) * if index == 0 { 12. } else { 406. },
                    edge as f32 * 0.5 + (a - 1.5) * 48. + (index * 6 + group % 13) as f32,
                    0.3 + 0.62 * (x * std::f32::consts::PI).sin(),
                    start_us + index as u64 * 750_000 + n as u64 * 4167,
                );
                p.tilt_x = 0.25 * (x * 9.).cos();
                p.tilt_y = 0.15;
                p
            }).collect();
            for (n, &p) in trail.iter().enumerate() {
                d.now = p.time_us as f64 / 1e6;
                let at = Instant::now();
                if n == 0 {
                    assert!(d.paint.start(&mut d.editor, spec.clone(), p));
                    down.push(at.elapsed().as_micros());
                } else if n + 1 == count {
                    d.paint.release_at(&mut d.editor, p, at);
                } else {
                    d.paint.point(&mut d.editor, p);
                }
                samples += 1;
                peak_backlog = peak_backlog.max(d.paint.backlog());
                if n % 8 == 0 || n + 1 == count {
                    d.paint.packet_complete(&mut d.editor, &mut d.timing, Instant::now());
                    d.poll_resources();
                }
            }
            lines.push((spec, trail));
        }
        let stop = Instant::now();
        d.paint.finish_all(&mut d.editor, &mut d.timing);
        settle.push(stop.elapsed().as_micros());
        assert_eq!(d.paint.committed - prior, rounds as u64);
        committed += d.paint.committed - prior;
        assert_eq!(d.paint.backlog(), 0);
        // Compare all committed pixels, masks and metadata against an
        // independent point-by-point editor before the saving phase.
        let mut serial = Editor::new(before);
        serial.set_history_limit(48 << 20, 2);
        for (spec, trail) in lines {
            assert!(serial.begin(spec));
            let (&up, moves) = trail.split_last().unwrap();
            for &p in moves { serial.push(p); }
            serial.end_at(up);
        }
        last = digest(serial.doc()).unwrap();
        assert_eq!(digest(d.editor.doc()).unwrap(), last, "queued input group {group}");
        assert!(serial.undo());
        let previous = digest(serial.doc()).unwrap();
        drop(serial);
        let rev = d.editor.revision();
        assert!(d.editor.committed_unsaved());
        until(&mut d, "recovery journal", |d| !d.projects.current.io.busy());
        let log = &d.projects.current.io.log_path;
        assert!(log.starts_with(root.path()));
        assert_eq!(mds::stamp(log).unwrap().revision, rev);
        d.now += 0.66;
        #[cfg(feature = "save-trace")]
        eprintln!("cycle_saving {group} {rev}");
        save.push(until(&mut d, "automatic save", ready));
        let path = d.projects.current.path.as_ref().unwrap();
        assert!(path.starts_with(root.path()));
        let clock = Instant::now();
        let (loaded, stamp) = read(path.clone());
        reopen.push(clock.elapsed().as_micros());
        assert_eq!(stamp.revision, rev);
        assert_eq!(digest(&loaded).unwrap(), last);
        drop(loaded);
        d.event(room(false));
        d.event(Event::ThermalLevel(0));
        d.event(Event::PowerSaver(false));
        d.now += 3.;
        // End only after a full cycle of the four load profiles. The final
        // group always exercises a real sleep, restore and history round-trip.
        let finished = group + 1 == groups
            || (hour && group % 4 == 3 && painting_from.elapsed() >= Duration::from_secs(3600));
        if group % 12 == 3 || finished {
            d.view.zoom = 0.23;
            d.view.fitted = false;
            d.view.mirror = true;
            d.view.radians = -0.27;
            d.view.pan = egui::vec2(-97., 22.);
            d.choose_tab(spare);
            until(&mut d, "park", |d| d.projects.current.key == spare);
            assert_eq!(d.projects.tabs[0].file.key, main);
            d.projects.tabs[0].force = true;
            sleep.push(until(&mut d, "suspend", |d| !d.projects.tabs[0].resident()));
            d.choose_tab(main);
            wake.push(until(&mut d, "thaw", |d| d.projects.current.key == main));
            assert!(d.view.mirror);
            assert_eq!((d.view.zoom, d.view.radians, d.view.pan),
                        (0.23, -0.27, egui::vec2(-97., 22.)));
            assert_eq!(digest(d.editor.doc()).unwrap(), last);
            d.step_history(false);
            undo.push(until(&mut d, "history after wake", |d| d.editor.revision() != rev));
            assert_eq!(digest(d.editor.doc()).unwrap(), previous);
            d.step_history(true);
            until(&mut d, "redo after wake", |d| d.editor.revision() == rev);
            assert_eq!(digest(d.editor.doc()).unwrap(), last);
        }
        first.get_or_insert(last);
        let current = complex::rss();
        completed = group + 1;
        let scratch = d.resources.spool.as_ref().map_or(0, |(_, disk)| disk.used_bytes() as u64);
        peak_scratch = peak_scratch.max(scratch);
        peak_history = peak_history.max(d.editor.history_cursor());
        #[cfg(all(feature = "save-trace", target_os = "linux", target_env = "gnu"))]
        {
            // SAFETY. Read-only allocator counters, no addresses or client data.
            let h = unsafe { libc::mallinfo2() };
            eprintln!("cycle_cost {group} {rev} {} {} {} {} {} {} {} {} {} {} {}",
                save[group], reopen[group], settle[group], current[0], current[1],
                d.editor.history_bytes() >> 10, scratch >> 10, h.uordblks >> 10,
                h.fordblks >> 10, h.hblkhd >> 10, h.ordblks);
        }
        if !hour || group % 8 == 0 || finished {
            memory.push(current[0]);
        }
        if (hour && group % 64 == 0) || finished {
            clocks.push([completed as u64, painting_from.elapsed().as_millis() as u64,
                current[0] as u64, scratch, d.editor.history_cursor() as u64]);
        }
        if group % 8 == 0 || finished {
            eprintln!("cycle_progress {} {group} {current:?} saves={} sleeps={} elapsed={:?}",
                mem, save.len(), wake.len(), started.elapsed());
        }
        if finished { break; }
    }
    let measured_ms = painting_from.elapsed().as_millis();
    if hour { assert!(measured_ms >= 3_600_000); }
    assert_ne!(first, Some(last));
    let ends = |all: &[u128], each: usize| {
        let n = (completed.min(128) * each).min(all.len());
        [quantiles(&mut all[..n].to_vec()), quantiles(&mut all[all.len()-n..].to_vec())]
    };
    let windows = [ends(&down, rounds), ends(&settle, 1), ends(&save, 1), ends(&reopen, 1)];
    eprintln!("cycle_pass {}", serde_json::json!({
        "memory":mem, "edge":edge, "layers":arg("MD_TEST_LAYERS"),
        "bits":arg("MD_TEST_BITS"), "size":size,
        "elapsed_ms":started.elapsed().as_millis(), "rss_kib":memory,
        "pens":committed, "samples":samples, "peak_backlog":peak_backlog,
        "groups":completed, "sleeps":wake.len(), "measured_ms":measured_ms,
        "scratch_max":peak_scratch, "history_max":peak_history, "samples_over_time":clocks,
        "windows":windows, "rss_every":(if hour {8} else {1}),
        "down_us":quantiles(&mut down), "after_burst_us":quantiles(&mut settle),
        "save_us":quantiles(&mut save), "reopen_us":quantiles(&mut reopen),
        "sleep_us":quantiles(&mut sleep), "wake_us":quantiles(&mut wake),
        "undo_us":quantiles(&mut undo), "final":last,
    }));
}
