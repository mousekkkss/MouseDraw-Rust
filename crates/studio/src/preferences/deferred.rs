use super::*;
use std::{fs, time::Instant};

fn waiting(d: &Desk) -> bool {
    matches!(&d.preferences.sink, Some(Sink::Deferred { .. }))
}

fn stored(root: &Path) -> State {
    serde_json::from_slice(&fs::read(root.join("preferences.json")).unwrap()).unwrap()
}

fn await_error(d: &mut Desk) {
    let start = Instant::now();
    while !d.preferences.failed {
        d.save_preferences(false);
        assert!(start.elapsed() < Duration::from_secs(5), "missing write failure");
        if !d.preferences.failed {
            std::thread::sleep(Duration::from_millis(1));
        }
    }
    assert!(d.message.starts_with("无法保存本机设置"));
    assert_eq!(d.preferences.recovery_notice(), Some(d.message.as_str()));
}

#[test]
fn absolute_directory_starts_only_after_debounce_and_joins_the_last_update() {
    for android in [true, false] {
        let root = tempfile::tempdir().unwrap();
        let mut d = Desk::new(root.path().to_owned(), android, None);
        assert!(waiting(&d));
        d.color = [13, 14, 15];
        for time in [0., 0.249] {
            d.now = time;
            d.save_preferences(false);
            assert!(waiting(&d));
            assert!(!root.path().join("preferences.json").exists());
        }
        d.now = 0.25;
        d.save_preferences(false);
        assert!(matches!(&d.preferences.sink, Some(Sink::Running(_))));
        // The one-slot queue may still be full. An explicit flush and the
        // final snapshot must reach the same writer in submission order.
        d.color = [22, 23, 24];
        d.save_preferences(true);
        d.color = [34, 35, 36];
        d.brushes[0].size = 19.;
        drop(d);
        let state = stored(root.path());
        assert_eq!(state.color, [34, 35, 36]);
        assert_eq!(state.choices.tuning[0][&state.choices.active[0]].size, 19.);
    }
}

#[test]
fn exit_before_first_deadline_commits_without_a_background_writer() {
    let root = tempfile::tempdir().unwrap();
    let mut d = Desk::new(root.path().to_owned(), true, None);
    d.save_preferences(false);
    assert!(waiting(&d));
    d.color = [54, 12, 89];
    drop(d);
    assert_eq!(stored(root.path()).color, [54, 12, 89]);
    assert!(root.path().join("preferences.previous.json").is_file());
}

#[test]
fn matching_snapshot_does_not_start_the_writer_or_skip_changed_brush_tuning() {
    let root = tempfile::tempdir().unwrap();
    let mut d = Desk::new(root.path().to_owned(), true, None);
    for t in [Tool::Brush, Tool::Eraser, Tool::Smudge] {
        d.catalogue.remember(t, &d.brushes[slot(t)]);
    }
    let state = d.preference_state(d.tool, d.color, d.background);
    let path = root.path().join("preferences.json");
    fs::write(&path, serde_json::to_vec(&state).unwrap()).unwrap();
    d.preferences = Preferences::new(root.path());
    d.save_preferences(true);
    assert!(waiting(&d));
    assert!(!path.with_extension("previous.json").exists());
    d.brushes[0].size = 31.;
    d.save_preferences(true);
    assert!(matches!(&d.preferences.sink, Some(Sink::Running(_))));
    drop(d);
    let state = stored(root.path());
    assert_eq!(state.choices.tuning[0][&state.choices.active[0]].size, 31.);
}

#[test]
fn failed_first_write_is_reported_and_unchanged_settings_retry_on_exit() {
    let root = tempfile::tempdir().unwrap();
    let mut d = Desk::new(root.path().to_owned(), true, None);
    let obstacle = root.path().join("preferences.lock");
    // A directory in the lock slot fails even on privileged CI workers.
    fs::create_dir(&obstacle).unwrap();
    d.color = [19, 91, 84];
    d.save_preferences(true);
    await_error(&mut d);
    assert!(!root.path().join("preferences.json").exists());
    fs::remove_dir(obstacle).unwrap();
    drop(d);
    assert_eq!(stored(root.path()).color, [19, 91, 84]);
}

#[test]
fn first_write_cannot_adopt_another_windows_newer_file_as_its_baseline() {
    let root = tempfile::tempdir().unwrap();
    let path = root.path().join("preferences.json");
    let mut d = Desk::new(root.path().to_owned(), false, None);
    let newer = serde_json::to_vec(&d.preference_state(d.tool, [78, 91, 5], d.background)).unwrap();
    fs::write(&path, &newer).unwrap();
    d.color = [6, 16, 26];
    d.save_preferences(true);
    await_error(&mut d);
    assert!(d.message.contains("其他窗口"));
    drop(d);
    assert_eq!(fs::read(&path).unwrap(), newer);
    assert!(!path.with_extension("previous.json").exists());
}

#[test]
fn a_legacy_dock_is_migrated_even_if_no_controls_were_changed() {
    let root = tempfile::tempdir().unwrap();
    let path = root.path().join("preferences.json");
    let mut d = Desk::new(root.path().to_owned(), false, None);
    for t in [Tool::Brush, Tool::Eraser, Tool::Smudge] {
        d.catalogue.remember(t, &d.brushes[slot(t)]);
    }
    let mut state = d.preference_state(d.tool, d.color, d.background);
    let layout = state.dock.take().unwrap();
    let old = serde_json::to_vec(&state).unwrap();
    fs::write(&path, &old).unwrap();
    fs::write(root.path().join("desktop-dock.json"), serde_json::to_vec(&layout).unwrap()).unwrap();
    d.preferences = Preferences::new(root.path());
    assert!(waiting(&d));
    d.save_preferences(true);
    assert!(matches!(&d.preferences.sink, Some(Sink::Running(_))));
    drop(d);
    assert_eq!(stored(root.path()).dock, Some(layout));
    assert_eq!(fs::read(path.with_extension("previous.json")).unwrap(), old);
}

#[test]
fn a_blocked_store_cannot_be_enabled_by_a_late_flush() {
    assert!(Preferences::new(Path::new("")).sink.is_none());
    let root = tempfile::tempdir().unwrap();
    let path = root.path().join("preferences.json");
    fs::create_dir(&path).unwrap();
    let mut d = Desk::new(root.path().to_owned(), true, None);
    assert!(d.preferences.recovery_notice().is_some());
    assert!(d.preferences.sink.is_none());
    d.save_preferences(true);
    drop(d);
    assert!(path.is_dir());
    assert!(!path.with_extension("previous.json").exists());
}
