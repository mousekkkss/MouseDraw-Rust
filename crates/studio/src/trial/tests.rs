use super::*;

#[cfg(target_os = "linux")]
mod scheduling;
mod stream;
use std::{fs, io::Cursor, thread};
use zip::{ZipWriter, write::SimpleFileOptions};

fn setup() -> (tempfile::TempDir, PathBuf) {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().join("studio.mousedraw.rust.preview.dev/files");
    fs::create_dir_all(root.join("bench")).unwrap();
    (temp, root)
}

#[test]
fn returned_frame_cost_is_split_once_with_no_rounding_gap() {
    let mut sample = SurfaceWait::default();
    let base = Instant::now();
    let at = |ns| base + Duration::from_nanos(ns);
    sample.observe(base, at(1900), at(5300), at(9100));
    sample.observe(base, at(2700), at(3000), at(4700));
    assert_eq!(sample.0, [2, 3, 5, 5, 2, 4, 4]);
}

fn sample() -> Vec<u8> {
    let mut zip = ZipWriter::new(Cursor::new(vec![]));
    zip.start_file("properties.json", SimpleFileOptions::default()).unwrap();
    let json = json!({
        "display-name":"sentinel-name",
        "head-properties":{"spacing":0.13,"softness":0.15,"flow":0.88},
        "stroke-properties":{"paint-size":32.5,"size-maximum":1},
        "source-properties":{},"dynamics-properties":{}
    });
    zip.write_all(json.to_string().as_bytes()).unwrap();
    zip.finish().unwrap().into_inner()
}

fn package(entries: &[(&str, &[u8])]) -> Vec<u8> {
    let mut zip = ZipWriter::new(Cursor::new(vec![]));
    for &(name, content) in entries {
        zip.start_file(name, SimpleFileOptions::default()).unwrap();
        zip.write_all(content).unwrap();
    }
    zip.finish().unwrap().into_inner()
}

#[test]
fn a_numbered_input_must_be_one_complete_candidate_even_inside_a_wrapper() {
    let (_temp, data) = setup();
    let root = data.join("bench");
    let single = sample();
    let partial = package(&[("entry.prbr", &single), ("other/PROPERTIES.JSON", b"{")]);
    let broken_child = package(&[("entry.prbr", &single), ("bad.PRBR", b"broken")]);
    let wrapped_partial = package(&[("entry", &package(&[
        ("one/properties.json", br#"{"head-properties":{},"stroke-properties":{},"source-properties":{},"dynamics-properties":{}}"#),
        ("two/properties.json", b"{"),
    ]))]);
    for damaged in [&partial, &broken_child, &wrapped_partial] {
        // Ordinary import intentionally salvages the usable member.
        assert_eq!(mousedraw_brushio::import("input.prbr", damaged).unwrap().len(), 1);
    }
    let inputs = [
        package(&[("entry.prbr", &single)]),
        partial, broken_child, wrapped_partial,
        package(&[("entry", &single), ("second.prbr", &single)]),
        package(&[("entry", &single), ("preview.prbr", b"ignored"), ("asset", b"bitmap")]),
    ];
    for (index, bytes) in inputs.iter().enumerate() {
        fs::write(root.join(format!("{index:03}.prbr")), bytes).unwrap();
    }
    let items = source::stream(root, inputs.len(), 1, false).unwrap();
    let accepted: Vec<_> = items.into_iter().filter_map(|item| match item {
        Item::Stroke { imported: true, .. } => Some(true),
        Item::Rejected => Some(false),
        _ => None,
    }).collect();
    assert_eq!(accepted, [true, false, false, false, false, true].repeat(2));
}

#[test]
fn only_a_complete_single_pen_move_suffix_and_lift_qualifies() {
    for last in [LAST, 70] {
        for first in 0..=last {
            for through in first..=last {
                let records = through - first + 1;
                let eligible = first != 0 && through == last && (13..=48).contains(&records);
                assert_eq!(playback::lift_eligible(first, through, last), eligible);
            }
        }
    }
    assert!(!playback::lift_eligible(0, LAST, LAST));
    assert!(!playback::lift_eligible(1, LAST - 1, LAST));
    assert!(!playback::lift_eligible(LAST - 11, LAST, LAST));
    assert!(playback::lift_eligible(LAST - 12, LAST, LAST));
    assert!(playback::lift_eligible(1, 48, 48));
    assert!(!playback::lift_eligible(1, 49, 49));
}

#[test]
fn frame_wait_and_in_packet_wait_cover_each_original_point_once() {
    let mut playback = playback::Playback::new(3);
    let origin = Instant::now();
    let at = |us| origin + Duration::from_micros(us);
    for strokes in [1, 3] {
        for _ in 0..strokes {
            playback.point(origin, origin, origin).unwrap();
            playback.packet(origin, at(4), 1, false, false).unwrap();
            let packet = LAST * STEP + 500;
            for index in 1..=LAST {
                playback.point(at(index * STEP), at(packet), at(packet + index)).unwrap();
            }
            playback.packet(at(packet), at(packet + 100), LAST as usize, true, true).unwrap();
            playback.settled(at(LAST * STEP), at(packet + 1400)).unwrap();
        }
        let report = playback.finish(json!({})).unwrap();
        let p = &report["playback"];
        assert_eq!(p["samples"], 41 * strokes);
        assert_eq!(p["packets"], 2 * strokes);
        assert_eq!(p["lift_eligible"], strokes);
        assert_eq!(p["lift_accepted"], strokes);
        assert_eq!(p["largest_packet"], LAST);
        assert_eq!(p["scheduled_to_packet"]["p95_us"], 37 * STEP + 500);
        assert_eq!(p["scheduled_to_packet"]["max_us"], 39 * STEP + 500);
        assert_eq!(p["scheduled_to_pointer"]["max_us"], 39 * STEP + 501);
        assert_eq!(p["packet_to_pointer"]["max_us"], LAST);
        assert_eq!(p["scheduled_to_pointer"]["p99_us"].is_null(), strokes == 1);
        assert_eq!(p["pointer_batch"]["n"], strokes * 2);
        assert_eq!(p["pointer_batch"]["p95_us"], Value::Null);
        assert_eq!(p["scheduled_lift_to_settle"]["max_us"], 1900);
        assert_eq!(p["scheduled_lift_to_settle"]["n"], strokes);
    }
    assert_eq!(playback.point(at(1), origin, origin), Err("clock"));
    playback.point(origin, origin, origin).unwrap();
    assert_eq!(playback.finish(json!({})), Err("samples"));
}

#[test]
fn generated_paths_cover_the_sensor_payload_not_only_coordinates() {
    let point = Pointer {
        source: Source::Pen, phase: Phase::Move, id: 37, x: 1., y: 2.,
        pressure: 0.25, tilt_x: -0.25, tilt_y: 0.5, azimuth: 1., buttons: 1, time_us: STEP,
    };
    let original = playback::generated_path(0, point);
    for changed in [
        Pointer { pressure: 0.5, ..point }, Pointer { tilt_x: 0.25, ..point },
        Pointer { tilt_y: -0.5, ..point }, Pointer { azimuth: 1.1, ..point },
        Pointer { buttons: 0, ..point }, Pointer { phase: Phase::Up, ..point },
        Pointer { time_us: STEP + 1, ..point }, Pointer { x: 1.1, ..point },
        Pointer { y: 2.1, ..point }, Pointer { id: 38, ..point },
        Pointer { source: Source::Eraser, ..point },
    ] {
        assert_ne!(playback::generated_path(0, changed), original);
    }
}

#[test]
fn compatibility_counts_distinguish_presets_from_multiple_notices_without_labels() {
    let mut notices = source::Notices::default();
    assert_eq!(notices.include(source::Notices::from_messages(&[])), 0);
    assert_eq!(notices.include(source::Notices::from_messages(&[
        "来源内置笔尖由本机形状参数近似".into(),
        "未找到内嵌纸纹，已停用该纹理".into(),
        "sentinel private importer message".into(),
    ])), 3);
    assert_eq!(notices.include(source::Notices::from_messages(&[
        "缺少来源内置笔尖，按圆头参数近似".into(),
        "颜料扩散以本机湿混色近似".into(),
    ])), 2);
    assert_eq!(json!(notices), json!({
        "affected":2, "generated_tip":1, "fallback_round":1,
        "disabled_paper":1, "wet_mix":1, "other":1
    }));
}

#[test]
fn bounded_replays_reuse_the_numbered_inbox_and_verify_each_sheet_once() {
    let (_tmp, data) = setup();
    let root = data.join("bench");
    fs::write(root.join("000.prbr"), sample()).unwrap();
    let marker = root.join("passes");
    assert_eq!(source::passes(&root, 64), Some(1));
    for invalid in ["0", "9", "1/2", "x"] {
        fs::write(&marker, invalid).unwrap();
        assert!(source::passes(&root, 1).is_none());
    }
    fs::write(&marker, "8").unwrap();
    assert_eq!(source::passes(&root, 32), Some(8));
    assert_eq!(source::passes(&root, 64), None);
    let mut hits = 0;
    let mut saved = 0;
    for item in source::stream(root, 1, 3, false).unwrap() {
        match item {
            Item::Stroke { imported: true, .. } => hits += 1,
            Item::Save => { saved += 1; assert_eq!(hits, saved * 3); }
            Item::Rejected => panic!("generated source was lost"),
            _ => {}
        }
    }
    assert_eq!((hits, saved), (6, 2));
}

#[test]
fn layered_sources_never_read_the_numbered_inbox() {
    let (_temp, data) = setup();
    let root = data.join("bench");
    fs::write(root.join("000.prbr"), b"invalid").unwrap();
    fs::write(root.join("scenario"), b"unknown").unwrap();
    assert!(source::scenario(&root).is_none());
    fs::write(root.join("scenario"), b"layers\n").unwrap();
    assert_eq!(source::scenario(&root), Some(true));
    let mut imported = 0;
    let mut sheets = 0;
    for item in source::stream(root, 8, 1, true).unwrap() {
        match item {
            Item::Sheet(doc) => {
                let (size, count) = layered::spec(doc.depth);
                assert_eq!(doc.dimensions(), size);
                assert_eq!(doc.layers.len(), count);
                assert_eq!(doc.active, 2);
                assert!(doc.layers.iter().filter(|l| l.mask.is_some()).count() >= 9);
                sheets += 1;
            }
            Item::Stroke { imported: true, brush, .. } => {
                if imported % 8 & 2 != 0 { assert!(brush.tip.is_some()); }
                if imported % 8 & 4 != 0 { assert!(brush.texture.is_some()); }
                imported += 1;
            }
            Item::Rejected => panic!("generated import rejected"),
            _ => {}
        }
    }
    assert_eq!((sheets, imported), (2, 16));
}

#[test]
fn sandbox_requires_explicit_arming_and_never_overwrites_a_previous_run() {
    let (tmp, data) = setup();
    let ready = data.join("bench/ready");
    assert!(source::open(&data, true).is_none());
    for count in ["", "0", "65", "00001", "-1", "../1"] {
        fs::write(&ready, count).unwrap();
        assert!(source::open(&data, true).is_none());
    }
    fs::write(&ready, "1").unwrap();
    for pkg in ["studio.mousedraw", "studio.mousedraw.rust.preview", "other.dev"] {
        let path = tmp.path().join(pkg).join("files");
        fs::create_dir_all(path.join("bench")).unwrap();
        fs::write(path.join("bench/ready"), "1").unwrap();
        assert!(source::open(&path, true).is_none());
        assert!(!path.join("bench/workspace").exists());
    }
    assert!(source::open(&data, false).is_none());
    assert_eq!(source::open(&data, true), Some((data.join("bench"), 1)));
    assert!(source::open(&data, true).is_none());
}

#[cfg(unix)]
#[test]
fn staging_cannot_redirect_to_another_folder_or_follow_symlinked_inputs() {
    use std::os::unix::fs::symlink;
    let (tmp, data) = setup();
    let path = data.join("bench");
    let folder = tmp.path().join("other");
    fs::create_dir(&folder).unwrap();
    fs::write(folder.join("ready"), "1").unwrap();
    fs::remove_dir(&path).unwrap();
    symlink(&folder, &path).unwrap();
    assert!(source::open(&data, true).is_none());
    assert!(!folder.join("workspace").exists());
    fs::remove_file(&path).unwrap();
    fs::create_dir(&path).unwrap();
    symlink(folder.join("ready"), path.join("ready")).unwrap();
    assert!(source::open(&data, true).is_none());
    fs::write(folder.join("sample"), sample()).unwrap();
    symlink(folder.join("sample"), path.join("000.prbr")).unwrap();
    let items = source::stream(path, 1, 1, false).unwrap();
    assert_eq!(items.iter().filter(|i| matches!(i, Item::Rejected)).count(), 2);
}

#[test]
fn an_interruption_cancels_the_isolated_trial() {
    let (_temp, data) = setup();
    fs::write(data.join("bench/ready"), "1").unwrap();
    let mut app = App::new(data.clone(), true, None);
    assert!(app.trial.is_some());
    app.event(crate::Event::Pause);
    assert!(app.trial.is_none());
    let report: Value = serde_json::from_slice(&fs::read(data.join("bench/result.json")).unwrap()).unwrap();
    assert_eq!(report["status"], "interrupted");
    assert_eq!(report["counts"]["commits"], 0);
    assert!(App::new(data, true, None).trial.is_none());
}

fn run_numbered_trial(data: PathBuf) -> Value {
    let root = data.join("bench");
    let mut app = App::new(data, true, None);
    app.resize(1280, 800, 1.);
    app.event(crate::Event::Focus(true));
    while app.trial.is_some() {
        assert!(app.start.elapsed() < Duration::from_secs(70), "sheet {} line {} (busy={}, unsaved={}, file={}, gallery={}, focused={})",
            app.trial.as_ref().unwrap().sheet, app.trial.as_ref().unwrap().line,
            app.desk.projects.current.io.busy(), app.desk.editor.committed_unsaved(),
            app.desk.projects.current.path.is_some(), app.desk.gallery.open, app.desk.raw.focused);
        app.step_trial();
        let _ = app.desk.run(app.start.elapsed());
        app.publish_layout();
        thread::sleep(Duration::from_millis(8));
    }
    let raw = fs::read_to_string(root.join("result.json")).unwrap();
    assert!(!raw.contains("sentinel-name") && !raw.contains("prbr"));
    assert!(!raw.contains("generated_paths") && !raw.contains("\"generated\""));
    serde_json::from_str(&raw).unwrap()
}

#[test]
fn rejected_and_invisible_inputs_keep_distinct_coverage_slots_in_both_depths() {
    let (_temp, data) = setup();
    let root = data.join("bench");
    let single = sample();
    let damaged = package(&[("entry.prbr", &single), ("broken.prbr", b"broken")]);
    let invisible = package(&[("properties.json", br#"{
        "head-properties":{},"source-properties":{},"dynamics-properties":{},
        "stroke-properties":{"paint-size":4,"paint-opacity":0}
    }"#)]);
    fs::write(root.join("000.prbr"), damaged).unwrap();
    fs::write(root.join("001.prbr"), invisible).unwrap();
    fs::write(root.join("002.prbr"), single).unwrap();
    fs::write(root.join("ready"), b"3\n").unwrap();
    let report = run_numbered_trial(data);
    assert_eq!(report["status"], "import");
    assert_eq!(report["all_imports_changed"], false);
    assert_eq!(report["counts"]["rejected"], 2);
    assert_eq!(report["counts"]["changed_imported"], 2);
    assert_eq!(report["counts"]["unchanged_imported"], 2);
    let coverage = &report["coverage"];
    assert_eq!(coverage[0]["rejected"], json!([1, 1]));
    assert_eq!(coverage[0]["attempts"], json!([0, 0]));
    assert_eq!(coverage[1]["attempts"], json!([1, 1]));
    assert_eq!(coverage[1]["unchanged"], json!([1, 1]));
    assert_eq!(coverage[1]["changed"], json!([0, 0]));
    assert_eq!(coverage[2]["attempts"], json!([1, 1]));
    assert_eq!(coverage[2]["changed"], json!([1, 1]));
}

#[test]
fn synthetic_import_uses_native_contacts_and_reopens_both_sheets() {
    let (_temp, data) = setup();
    let root = data.join("bench");
    fs::write(root.join("000.prbr"), sample()).unwrap();
    fs::write(root.join("ready"), b"1\n").unwrap();
    let report = run_numbered_trial(data);
    let counts = &report["counts"];
    assert_eq!(report["status"], "ok", "{counts}");
    assert_eq!(report["all_imports_changed"], true);
    assert_eq!(counts["unchanged_imported"], 0);
    assert_eq!(report["playback_version"], 1);
    for (phase, strokes) in [("controls", 8), ("imports", 1)] {
        for sheet in report[phase].as_array().unwrap() {
            let p = &sheet["playback"];
            assert_eq!(p["samples"], strokes * 41);
            assert_eq!(p["scheduled_to_packet"]["n"], strokes * 41);
            assert_eq!(p["packet_to_pointer"]["n"], strokes * 41);
            assert_eq!(p["scheduled_to_pointer"]["n"], strokes * 41);
            assert_eq!(p["scheduled_lift_to_settle"]["n"], strokes);
            assert_eq!(p["pointer_batch"]["n"], p["packets"]);
            assert_eq!(p["history_eligible"], p["history_accepted"]);
            assert_eq!(p["lift_eligible"], p["lift_accepted"]);
        }
    }
    for phase in ["navigation", "interface"] {
        assert!(report[phase].as_array().unwrap().iter().all(|s| s.get("playback").is_none()));
    }
    for section in ["imports", "controls", "navigation", "interface"] {
        assert_eq!(report[section].as_array().unwrap().len(), 2);
    }
    assert_eq!(counts["gesture_pairs"], 2 * (navigation::END + 1));
    assert_eq!(counts["imported"], 2);
    assert_eq!(counts["rejected"], 0);
    assert_eq!(counts["changed_imported"], 2);
    assert_eq!(report["coverage"].as_array().unwrap().len(), 1);
    assert_eq!(report["coverage"][0]["attempts"], json!([1, 1]));
    assert_eq!(report["coverage"][0]["changed"], json!([1, 1]));
    assert_eq!(report["checkpoints_ms"].as_array().unwrap().len(), 2);
    assert_eq!(counts["undo_redo"], 2);
    assert_eq!(counts["layer_taps"], 24);
    assert_eq!(counts["dial_frames"], 38);
    assert_eq!(counts["pick_frames"], 38);
    assert_eq!(counts["commits"], 18);
    assert_eq!(counts["samples"], 738);
    assert!(counts["pages"].as_u64().unwrap() > 0);
}

// Compare swatches under otherwise identical inputs. The reference deliberately
// reuses a layer's colour and measures how many strokes become indistinguishable.
#[test]
#[ignore = "reads 64 generated fixtures from offline_trial.py on the hosted runner"]
fn generated_full_playback() {
    use std::io::Read;
    let (reference, presets, passes): (bool, usize, usize) = match std::env::var("MD_CHECK").as_deref() {
        Ok("trial-reference") => (true, 64, 1),
        Ok("trial") => (false, 64, 1),
        Ok("trial-six") => (false, 32, 6),
        Ok("trial-limit") => (false, 34, 8),
        _ => panic!("expected the generated playback partition"),
    };
    let (_temp, data) = setup();
    let root = data.join("bench");
    {
        let mut input = std::io::stdin().lock();
        let mut word = [0; 4];
        for index in 0..64 {
            input.read_exact(&mut word).unwrap();
            let len = u32::from_le_bytes(word) as usize;
            assert!((1..=16384).contains(&len));
            let mut bytes = vec![0; len];
            input.read_exact(&mut bytes).unwrap();
            fs::write(root.join(format!("{index:03}.prbr")), bytes).unwrap();
        }
        assert_eq!(input.read(&mut word).unwrap(), 0);
    }
    if passes > 1 {
        fs::write(root.join("passes"), passes.to_string()).unwrap();
    }
    fs::write(root.join("ready"), format!("{presets}\n")).unwrap();
    let mut app = App::new(data, true, None);
    app.resize(1280, 800, 1.);
    app.event(crate::Event::Focus(true));
    while let Some(t) = app.trial.as_ref() {
        if reference && t.imported && matches!(t.step, Step::Start) {
            app.desk.color = if t.line % 2 == 0 { [26, 42, 80] } else { [178, 39, 16] };
        }
        app.step_trial();
        let _ = app.desk.run(app.start.elapsed());
        app.publish_layout();
        thread::sleep(Duration::from_millis(8));
    }
    let report: Value = serde_json::from_slice(&fs::read(root.join("result.json")).unwrap()).unwrap();
    let counts = &report["counts"];
    println!("generated playback reference={reference} counters={counts}");
    assert_eq!(report["status"], "ok");
    let imports = 2 * presets * passes;
    assert_eq!(counts["imported"], imports);
    assert_eq!(counts["rejected"], 0);
    assert_eq!(counts["samples"], (imports + 16) * 41);
    assert_eq!(counts["commits"], imports + 16);
    assert_eq!(report["passes_per_depth"], passes);
    let checkpoints = report["checkpoints_ms"].as_array().unwrap();
    assert_eq!(checkpoints.len(), 2 * passes);
    assert!(checkpoints.windows(2).all(|v| v[0].as_u64().unwrap() < v[1].as_u64().unwrap()));
    let coverage = report["coverage"].as_array().unwrap();
    assert_eq!(coverage.len(), presets);
    for record in coverage {
        assert_eq!(record["attempts"], json!([passes, passes]));
        if !reference {
            assert_eq!(record["changed"], json!([passes, passes]));
        }
    }
    assert_eq!(counts["controls"], 16);
    assert_eq!(counts["undo_redo"], 2);
    assert_eq!(counts["layer_taps"], 24);
    assert_eq!(counts["dial_frames"], 38);
    assert_eq!(counts["pick_frames"], 38);
    assert_eq!(counts["gesture_pairs"], 100);
    assert!(counts["pages"].as_u64().unwrap() > 0);
    if !reference {
        assert_eq!(counts["changed_imported"], imports);
    }
}

#[test]
#[ignore = "two generated sheets at two different frame cadences"]
fn generated_motion_is_independent_of_frame_delivery() {
    let mut paths = None;
    let mut digests = None;
    for period in [5, 31] {
        let (_temp, data) = setup();
        let root = data.join("bench");
        fs::write(root.join("scenario"), b"layers\n").unwrap();
        fs::write(root.join("ready"), b"8\n").unwrap();
        let mut app = App::new(data, true, None);
        app.resize(1280, 800, 1.);
        app.event(crate::Event::Focus(true));
        while app.trial.is_some() {
            assert!(app.start.elapsed() < Duration::from_secs(180));
            app.step_trial();
            let _ = app.desk.run(app.start.elapsed());
            app.publish_layout();
            thread::sleep(Duration::from_millis(period));
        }
        let report: Value = serde_json::from_slice(&fs::read(root.join("result.json")).unwrap()).unwrap();
        assert_eq!(report["status"], "ok");
        let counts = &report["counts"];
        assert_eq!(counts["samples"], 41 * 32);
        assert_eq!(counts["generated_paths"].as_array().unwrap().len(), 32);
        assert_eq!(counts["generated"].as_array().unwrap().len(), 2);
        assert_eq!(&*paths.get_or_insert_with(|| counts["generated_paths"].clone()), &counts["generated_paths"]);
        assert_eq!(&*digests.get_or_insert_with(|| counts["generated"].clone()), &counts["generated"]);
    }
}
