//! Observe the layered trial at a controlled frame clock without a GPU.
//! The final hash covers every saved plane. No filesystem inputs.
use super::super::*;
use std::{fs, thread};

#[test]
#[ignore = "isolated comparison of generated contacts on the real editor"]
fn layered_frame_budget() {
    let hz: u32 = std::env::var("MD_TRIAL_CLOCK").unwrap().parse().unwrap();
    let (total_mib, available_mib) = match hz {
        60 => (1024, 377),
        120 => (4096, 1825),
        _ => panic!("invalid software clock"),
    };
    let temp = tempfile::tempdir().unwrap();
    let data = temp.path().join("studio.mousedraw.rust.preview.dev/files");
    let root = data.join("bench");
    fs::create_dir_all(&root).unwrap();
    fs::write(root.join("scenario"), b"layers\n").unwrap();
    fs::write(root.join("ready"), b"8\n").unwrap();
    let mut app = App::new(data, true, None);
    app.resize(1280, 800, 1.);
    app.event(crate::Event::Focus(true));
    app.event(crate::Event::MemoryBudget { total_mib, available_mib, low: false });
    app.event(crate::Event::RefreshHz(hz as f32));
    let period = Duration::from_nanos(1_000_000_000 / u64::from(hz));
    let mut start = None;
    let mut strokes = Vec::new();
    let mut frames = Vec::new();
    let mut run = Vec::new();
    let mut prior = Instant::now();
    while let Some(trial) = app.trial.as_ref() {
        let stamp = Instant::now();
        assert!(app.start.elapsed() < Duration::from_secs(180));
        if matches!(trial.step, Step::Start) {
            assert!(start.replace((stamp, trial.sheet, trial.line)).is_none());
        }
        let elapsed = stamp.duration_since(prior).as_micros();
        prior = stamp;
        app.step_trial();
        let work = Instant::now();
        let _ = app.desk.run(app.start.elapsed());
        app.publish_layout();
        let done = Instant::now();
        if let Some((down, sheet, ordinal)) = start {
            frames.push(elapsed);
            run.push((work.duration_since(stamp).as_micros(), done.duration_since(work).as_micros()));
            if app.trial.as_ref().is_some_and(|v| v.counts.commits as usize > strokes.len()) {
                strokes.push((sheet, ordinal, work.duration_since(down).as_micros(), frames.len()));
                start = None;
            }
        }
        thread::sleep(period.saturating_sub(stamp.elapsed()));
    }
    let report: Value = serde_json::from_slice(&fs::read(root.join("result.json")).unwrap()).unwrap();
    assert_eq!(report["status"], "ok");
    let counts = &report["counts"];
    assert_eq!(strokes.len(), 32);
    assert_eq!(counts["samples"], 32 * 41);
    assert_eq!(counts["commits"], 32);
    assert_eq!(counts["undo_redo"], 2);
    assert_eq!(counts["generated_paths"].as_array().unwrap().len(), 32);
    assert_eq!(counts["generated"].as_array().unwrap().len(), 2);
    println!("layer_schedule {}", json!({
        "paths": counts["generated_paths"], "planes": counts["generated"],
        "clock": hz, "ram": total_mib, "backlog": counts["peak_backlog"],
        "strokes": strokes, "intervals": frames, "run": run,
        "timings": (["controls", "imports"].map(|phase| {
            [0usize, 1].map(|depth| {
                let lane = &report[phase][depth]["aggregate"]["lanes"][0];
                ["point_worker", "point_adoption", "lift_worker", "batch_compute", "batch_delivery"]
                    .map(|key| [lane[key]["p95_us"].clone(), lane[key]["p99_us"].clone()])
            })
        })),
    }));
}
