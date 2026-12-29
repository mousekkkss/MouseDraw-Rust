use super::*;
use mousedraw_canvas::{Depth, Document, EDGE};
use mousedraw_workset::Context as Work;

fn desk(count: usize) -> Desk {
    let mut d = Desk::new(Default::default(), false, None);
    d.projects.recovering_scanned = true;
    d.keep_current();
    d.tick_tabs();
    for n in 1..count {
        d.open_generated(
            Document::new(320 + n as u32, 210, Depth::Sixteen).unwrap(),
            format!("合成工程 {n}"),
        );
        d.editor.saved_revision(d.editor.revision());
        d.tick_tabs();
    }
    d
}
fn ticks(d: &mut Desk, n: usize) {
    for _ in 0..n {
        d.tick_projects();
        d.tick_tabs();
    }
}
#[test]
fn visual_order_is_independent_of_parking_order() {
    let mut tabs = Tabs::default();
    tabs.sync_order(3, [1, 2].into_iter());
    tabs.sync_order(2, [1, 3].into_iter());
    assert_eq!(tabs.order, [1, 2, 3]);
    tabs.reorder(3, 1);
    assert_eq!(tabs.adjacent(3, false), Some(1));
    assert_eq!(tabs.adjacent(3, true), Some(2));
    tabs.sync_order(4, [2, 1].into_iter());
    assert_eq!(tabs.order, [1, 2, 4]);
}
#[test]
fn close_others_retains_current_then_close_all_never_exits() {
    let mut d = desk(3);
    let id = d.projects.current.key;
    assert!(d.tabs_command(15));
    ticks(&mut d, 12);
    assert_eq!(d.projects.current.key, id);
    assert!(d.projects.tabs.is_empty() && !d.gallery.open);
    assert!(d.tabs_command(16));
    ticks(&mut d, 4);
    assert!(d.projects.blank && d.projects.tabs.is_empty());
    assert!(!d.requests.iter().any(|r| matches!(r, Request::Exit)));
    assert!(!d.tabs_command(22));
}
#[test]
fn cancelling_close_of_a_parked_dirty_project_stops_the_batch() {
    let mut d = desk(3);
    let id = d.projects.tabs[0].file.key;
    d.project_editor(id)
        .unwrap()
        .edit("合成修改", |doc| {
            let w = doc.width;
            doc.active_mut().pixels.row_mut(0, 0, w)[0] = [9, 2, 111, 65535];
            Ok(())
        })
        .unwrap();
    assert!(d.tabs_command(15));
    ticks(&mut d, 5);
    assert_eq!(d.projects.current.key, id);
    assert!(d.close && d.projects.closing == Some(Closing::Tab));
    d.cancel_close();
    ticks(&mut d, 6);
    assert!(d.projects.tabs_ui.close.is_none());
    assert_eq!(d.projects.tabs.len(), 2);
    assert!(d.editor.unsaved());
    assert_eq!(
        d.editor.doc().active_layer().pixels.pixel(0, 0),
        [9, 2, 111, 65535]
    );
}
#[test]
fn two_cameras_share_one_history_without_a_second_project() {
    let mut d = desk(1);
    let key = d.projects.current.key;
    assert!(d.tabs_command(20));
    assert_eq!(d.projects.tabs_ui.visible_key(), Some(key));
    let view = d
        .projects
        .tabs_ui
        .split
        .as_mut()
        .unwrap()
        .twin
        .as_mut()
        .unwrap();
    view.zoom = 2.8;
    view.fitted = false;
    d.projects.tabs_ui.swap = true;
    d.tick_tabs();
    assert_eq!(d.view.zoom, 2.8);
    assert_eq!(d.projects.current.key, key);
    assert!(d.projects.tabs.is_empty());
    assert!(d.tabs_command(21));
    assert!(d.projects.tabs_ui.split.unwrap().sync);
    assert!(d.tabs_command(19));
    assert!(d.projects.tabs_ui.visible_key().is_none());
    assert!(!d.editor.unsaved());
}
#[test]
fn activating_the_peer_keeps_both_documents_on_their_original_sides() {
    let mut d = desk(2);
    let first = d.projects.current.key;
    assert!(d.tabs_command(17));
    let second = d.projects.tabs_ui.visible_key().unwrap();
    assert_ne!(first, second);
    d.choose_tab(second);
    ticks(&mut d, 2);
    assert_eq!(d.projects.current.key, second);
    let s = d.projects.tabs_ui.split.unwrap();
    assert!(s.second_active && s.key == first);
    assert!(d.tabs_command(18));
    assert_eq!(d.projects.tabs_ui.split.unwrap().axis, Axis::Rows);
    assert!(d.tabs_command(19));
    assert_eq!(d.projects.tabs.len(), 1);
}
#[test]
fn divider_keeps_headers_and_canvases_disjoint_in_both_orientations() {
    let bounds = Rect::from_min_size(pos2(37., 75.), vec2(680., 485.));
    for axis in [Axis::Columns, Axis::Rows] {
        for second_active in [false, true] {
            for portion in [0., 0.5, 1.] {
                let split = Split {
                    key: 1,
                    axis,
                    portion,
                    second_active,
                    sync: false,
                    twin: None,
                };
                let g = split.geometry(bounds, true).unwrap();
                assert!(bounds.contains_rect(g.main) && bounds.contains_rect(g.other));
                assert!(!g.main.intersects(g.other));
                assert!(g.main.height() > 42. && g.other.height() > 42.);
                assert!(g.main_title.bottom() <= g.main.top());
                assert!(g.other_title.bottom() <= g.other.top());
            }
        }
    }
}
#[test]
fn sync_aligns_relative_center_with_rotated_mirrored_paper() {
    let mut a = View::new([520, 320]);
    let mut b = View::new([260, 640]);
    a.layout(Rect::from_min_size(pos2(15., 21.), vec2(435., 340.)));
    b.layout(Rect::from_min_size(pos2(480., 21.), vec2(351., 340.)));
    a.gesture(pos2(127., 140.), pos2(253., 263.), 2.25, 0.39);
    b.mirror = true;
    pane::synchronize(&a, &mut b);
    let point = |v: &View| v.document(v.rect.center()).to_vec2() / v.size;
    assert!((point(&a) - point(&b)).length() < 1e-5);
    assert_eq!((b.radians, b.zoom), (a.radians, a.zoom));
    assert!(b.mirror);
}
#[test]
fn sparse_atlas_removes_gutters_and_retains_partial_edge_tiles() {
    let size = [EDGE + 5, EDGE + 7];
    let mut doc = Document::new(size[0], size[1], Depth::Sixteen).unwrap();
    doc.paper = None;
    for i in [EDGE - 1, EDGE, EDGE + 3] {
        doc.active_mut().pixels.row_mut(i, i, size[0])[0] = [65535, 0, 0, 65535];
    }
    let mut v = View::new(size);
    v.layout(Rect::from_min_size(Pos2::ZERO, vec2(800., 700.)));
    let patch = preview::Patch::plan(&v, 2, 9, 1., 16 << 20, 4096).unwrap();
    assert_eq!(patch.level, 0);
    let image = patch.build(&doc, &Work::standalone(),None).unwrap();
    assert_eq!(image.size, size.map(|v| v as usize));
    for i in [EDGE - 1, EDGE, EDGE + 3] {
        assert_eq!(image.pixels[(i * size[0] + i) as usize], Color32::RED);
    }
    assert_eq!(image.pixels[0], Color32::TRANSPARENT);
}

#[test]
fn pointer_cancel_and_two_finger_motion_do_not_switch_panes() {
    let mut d = desk(1);
    d.tabs_command(20);
    let rect = Rect::from_min_size(pos2(600., 0.), vec2(580., 540.));
    d.projects.tabs_ui.outside = Some(rect);
    let twin = |d: &Desk| d.projects.tabs_ui.split.unwrap().twin.unwrap();
    d.projects
        .tabs_ui
        .split
        .as_mut()
        .unwrap()
        .twin
        .as_mut()
        .unwrap()
        .layout(rect);
    let initial = twin(&d).zoom;
    let p = |id, phase| Pointer {
        id,
        source: Source::Finger,
        phase,
        x: 0.,
        y: 0.,
        pressure: 1.,
        tilt_x: 0.,
        tilt_y: 0.,
        azimuth: 0.,
        time_us: 1000,
        buttons: 0,
    };
    let a = pos2(720., 100.);
    let b = pos2(840., 160.);
    assert!(d.split_pointer(p(1, Phase::Down), a));
    assert!(d.split_pointer(p(2, Phase::Down), b));
    assert!(d.split_pointer(p(2, Phase::Move), b + vec2(62., 0.)));
    assert!(twin(&d).zoom > initial);
    assert!(d.split_pointer(p(2, Phase::Up), b));
    assert!(d.split_pointer(p(1, Phase::Cancel), a));
    assert!(!d.projects.tabs_ui.swap);
    assert!(d.split_pointer(p(3, Phase::Down), a));
    assert!(d.split_pointer(p(3, Phase::Up), a));
    assert!(d.projects.tabs_ui.swap);
    d.tick_tabs();
    assert!(d.projects.tabs_ui.split.unwrap().second_active);
    d.focus = true;
    assert!(!d.split_pointer(p(4, Phase::Down), a));
}

#[test]
fn all_four_tab_layouts_render_and_keep_painting_inside_its_pane() {
    use crate::shell::Mode;
    let mut d = desk(3);
    let ctx = d.context.clone();
    d.tabs_command(17);
    for (mode, w, h) in [
        (Mode::Desktop, 1420., 820.),
        (Mode::Tablet, 768., 1024.),
        (Mode::Float, 860., 540.),
        (Mode::Sketch, 390., 760.),
    ] {
        d.shell.active_layout = mode;
        let viewport = Rect::from_min_size(Pos2::ZERO, vec2(w, h));
        for _ in 0..2 {
            let raw = egui::RawInput {
                screen_rect: Some(viewport),
                ..Default::default()
            };
            let frame = ctx.run(raw, |ctx| {
                d.tab_bar(ctx);
                egui::CentralPanel::default().show(ctx, |ui| {
                    let active = d.split_ui(ui);
                    let other = d.projects.tabs_ui.outside.unwrap();
                    assert!(active.is_positive() && !active.intersects(other));
                    assert!(
                        ui.max_rect().contains_rect(active) && ui.max_rect().contains_rect(other)
                    );
                    if matches!(mode, Mode::Float | Mode::Sketch) {
                        assert!(active.top() > 93. && other.top() > 93.);
                    }
                    assert!(d.in_canvas(active.center()));
                    assert!(!d.in_canvas(other.center()));
                    assert!(!d.in_canvas(active.center_top() - vec2(0., 12.)));
                });
            });
            assert!(!frame.shapes.is_empty());
        }
    }
}
#[test]
fn dormant_close_checks_commit_without_loading_the_document() {
    use std::time::Instant;
    let dir = tempfile::tempdir().unwrap();
    let mut d = Desk::new(dir.path().to_owned(), false, None);
    d.gallery.open = false;
    d.projects.recovering_scanned = true;
    d.keep_current();
    d.editor.mark_dirty();
    d.save_project();
    let until = |d: &mut Desk, predicate: fn(&Desk) -> bool| {
        let start = Instant::now();
        loop {
            ticks(d, 1);
            if predicate(d) {
                return;
            }
            assert!(start.elapsed() < Duration::from_secs(12), "{}", d.message);
            std::thread::sleep(Duration::from_millis(3));
        }
    };
    until(&mut d, |d| {
        d.projects.current.base.is_some() && !d.projects.io_pending()
    });
    let path = d.projects.current.path.clone().unwrap();
    let sleeping = d.projects.current.key;
    d.open_generated(
        Document::new(63, 64, Depth::Sixteen).unwrap(),
        "活动".into(),
    );
    until(&mut d, |d| !d.projects.io_pending());
    let current = d.projects.current.key;
    d.projects.tabs[0].force = true;
    until(&mut d, |d| !d.projects.tabs[0].resident());
    let spare = dir.path().join("reserved.mds");
    std::fs::rename(&path, &spare).unwrap();
    d.close_projects(vec![sleeping]);
    until(&mut d, |d| d.projects.tabs_ui.close.is_none());
    assert_eq!(d.projects.current.key, current);
    assert!(!d.projects.tabs[0].resident());
    std::fs::rename(&spare, &path).unwrap();
    d.close_projects(vec![sleeping]);
    until(&mut d, |d| d.projects.tabs_ui.close.is_none());
    assert_eq!(d.projects.current.key, current);
    assert!(d.projects.tabs.is_empty());
    assert!(mousedraw_mds::stamp(path).is_ok());
}
