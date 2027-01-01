use super::*;

fn choose(app: &mut App, path: &Path, change_path: bool) {
    app.desk.project_copy(false, change_path);
    app.event(Event::SavePath(Some(path.to_owned())));
}

#[test]
fn a_new_library_checkpoint_avoids_reserved_names_even_through_a_directory_alias() {
    let root = tempfile::tempdir().unwrap();
    let mut app = fixture(root.path(), false, true);
    let dir = app.desk.projects.current.directory.clone();
    app.desk.projects.current.title = "Épure".into();
    fs::create_dir_all(dir.join("sub")).unwrap();
    let selected = dir.join("Épure.mds");
    let second = dir.join("sub").join("..").join("épure 2.MDS");
    undo(&mut app.desk);
    choose(&mut app, &selected, true);
    choose(&mut app, &second, false);
    app.event(Event::Pause);
    let start = Instant::now();
    while app.service_paused_writes(start.elapsed()).is_some() {
        assert!(start.elapsed() < Duration::from_secs(12));
        std::thread::sleep(Duration::from_millis(2));
    }
    let protected = dir.join("Épure 3.mds");
    assert_eq!(app.desk.projects.current.path.as_ref(), Some(&protected));
    assert!(!selected.exists() && !second.exists());
    verify(&protected, 2);
    app.event(Event::Resume);
    settle(&mut app.desk, 1);
    verify(&selected, 1);
    verify(&second, 1);
    verify(&protected, 2);
    // The normal protection for a destination equal to the main file
    // must remain in force after the pending Save As is accepted.
    choose(&mut app, &selected, false);
    assert!(!app.desk.projects.current.io.writing());
    verify(&selected, 1);
}

#[test]
fn a_late_picker_reply_cannot_rebind_after_a_refused_undo() {
    let root = tempfile::tempdir().unwrap();
    let mut app = fixture(root.path(), false, true);
    let path = root.path().join("late.mds");
    undo(&mut app.desk);
    app.desk.project_copy(false, true);
    app.event(Event::MemoryBudget { total_mib: 512, available_mib: 0, low: true });
    settle(&mut app.desk, 2);
    app.event(Event::SavePath(Some(path.clone())));
    assert!(app.desk.message.contains("重新选择"));
    assert!(!app.desk.projects.current.io.writing() && !path.exists());
    app.event(Event::MemoryBudget { total_mib: 512, available_mib: 256, low: true });
    undo(&mut app.desk);
    choose(&mut app, &path, true);
    settle(&mut app.desk, 1);
    verify(&path, 1);
}

#[test]
fn moving_a_tab_to_the_background_cannot_export_its_unapplied_cursor() {
    let root = tempfile::tempdir().unwrap();
    let mut app = fixture(root.path(), false, false);
    let path = root.path().join("old-tab.mds");
    let old = app.desk.projects.current.key;
    undo(&mut app.desk);
    choose(&mut app, &path, false);
    let file = Project::blank(&app.desk.projects.root, &app.desk.projects.store);
    let editor = Editor::new(Document::new(32, 24, Depth::Sixteen).unwrap());
    app.desk.activate_editor(file, editor, ColdHistory::default(), None);
    let old = app.desk.projects.tabs.iter().find(|t| t.file.key == old).unwrap();
    assert!(!old.file.io.writing());
    app.desk.tick_projects();
    barrier(&app.desk.resources.queue().unwrap());
    assert!(!path.exists());
}
