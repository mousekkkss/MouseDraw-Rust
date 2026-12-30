use super::*;

#[test]
fn gallery_keyboard_navigation_yields_to_search_and_overlays_on_both_platforms() {
    fn press(d: &mut Desk, key: Key) {
        d.event(crate::Event::Ui(egui::Event::Key {
            key, physical_key: Some(key), pressed: true, repeat: false,
            modifiers: Modifiers::default(),
        }));
    }
    for android in [true, false] {
        let mut d = Desk::new(PathBuf::new(), android, None);
        d.gallery.open = true;
        d.gallery.query.mode = Mode::Samples;
        d.gallery.page = Arc::new(Page {
            items: (0..3).map(Card::study).collect(),
            counts: [0, 0, 0, 0, 0, 3],
            eligible: 0,
        });
        press(&mut d, Key::ArrowRight);
        assert_eq!(d.gallery.choose.focus, 1);
        d.shell.settings = true;
        press(&mut d, Key::ArrowRight);
        press(&mut d, Key::Enter);
        assert_eq!(d.gallery.choose.focus, 1);
        assert!(d.gallery.work.study.is_none());
        d.shell.settings = false;
        let search = egui::Id::new("synthetic gallery search");
        d.context.memory_mut(|m| m.request_focus(search));
        d.raw.events.clear();
        press(&mut d, Key::Home);
        press(&mut d, Key::Enter);
        assert!(d.raw.events.iter().any(|e| matches!(e, egui::Event::Key { key: Key::Enter, .. })));
        assert_eq!(d.gallery.choose.focus, 1);
        assert!(d.gallery.work.study.is_none());
        d.context.memory_mut(|m| m.surrender_focus(search));
        press(&mut d, Key::Enter);
        assert_eq!(d.gallery.work.study, Some(1));
    }
}

fn point(id: u64, phase: Phase, x: f32, y: f32, source: Source) -> Pointer {
    Pointer {
        id,
        phase,
        x,
        y,
        source,
        pressure: 1.,
        time_us: 1000 + id,
        buttons: 1,
        tilt_x: 0.,
        tilt_y: 0.,
        azimuth: 0.,
    }
}

#[test]
fn pinch_changes_shelf_size_without_tapping_the_card() {
    let mut g = Gallery::default();
    g.view(View::Grid);
    g.gesture.area = cell(0., 0., 600., 440.);
    g.pointer(point(5, Phase::Down, 100., 80., Source::Finger), 1.);
    g.pointer(point(6, Phase::Down, 200., 80., Source::Finger), 1.);
    g.pointer(point(6, Phase::Move, 260., 80., Source::Finger), 1.);
    assert!((g.state.zoom - 1.6).abs() < 0.001);
    g.pointer(point(6, Phase::Move, 530., 80., Source::Finger), 1.);
    g.pointer(point(6, Phase::Up, 530., 80., Source::Finger), 1.);
    assert_eq!(g.state.zoom, 2.);
    assert!(!g.gesture.allow());
    assert!(g.launch.is_none());
}

#[test]
fn thumbnail_zoom_recovers_the_original_gap_after_both_clamps_and_uses_the_last_lift() {
    for scale in [1., 2.125] {
        let mut gallery = Gallery::default();
        gallery.view(View::Grid);
        gallery.gesture.area = cell(0., 0., 600., 440.);
        let finger = |id, phase, x: f32| point(id, phase, x * scale, 80. * scale, Source::Finger);
        gallery.pointer(finger(5, Phase::Down, 100.), scale);
        gallery.pointer(finger(6, Phase::Down, 200.), scale);
        for (x, expected) in [(400., 2.), (200., 1.), (120., 0.62), (200., 1.)] {
            gallery.pointer(finger(6, Phase::Move, x), scale);
            assert!((gallery.state.zoom - expected).abs() < 1e-5);
        }
        gallery.pointer(finger(6, Phase::Up, 250.), scale);
        gallery.pointer(finger(5, Phase::Up, 100.), scale);
        assert!((gallery.state.zoom - 1.5).abs() < 1e-5);
        assert!(!gallery.gesture.allow());
        assert!(gallery.launch.is_none());
    }
}

#[test]
fn extra_fingers_never_reorder_the_active_pair_or_jump_the_gallery_scale() {
    let mut gallery = Gallery::default();
    gallery.view(View::Grid);
    gallery.gesture.area = cell(0., 0., 600., 440.);
    let finger = |id, phase, x| point(id, phase, x, 80., Source::Finger);
    gallery.pointer(finger(7, Phase::Down, 100.), 1.);
    gallery.pointer(finger(9, Phase::Down, 200.), 1.);
    gallery.pointer(finger(1, Phase::Down, 500.), 1.);
    gallery.pointer(finger(1, Phase::Move, 110.), 1.);
    gallery.pointer(finger(9, Phase::Move, 250.), 1.);
    assert_eq!(gallery.state.zoom, 1.);
    gallery.pointer(finger(1, Phase::Cancel, 0.), 1.);
    assert_eq!(gallery.state.zoom, 1.);
    gallery.pointer(finger(9, Phase::Move, 280.), 1.);
    assert!((gallery.state.zoom - 1.2).abs() < 1e-5);
    gallery.pointer(finger(9, Phase::Cancel, 500.), 1.);
    gallery.pointer(finger(7, Phase::Up, 100.), 1.);
    assert!((gallery.state.zoom - 1.2).abs() < 1e-5);
    assert!(!gallery.gesture.allow());
    assert!(gallery.gesture.released.is_none());
}

#[test]
fn a_two_contact_lift_zooms_the_full_preview_without_mutating_shelf_settings() {
    let mut gallery = Gallery::default();
    gallery.view(View::Grid);
    gallery.gesture.area = cell(0., 0., 600., 440.);
    gallery.preview = Some(input::Look::default());
    for (id, phase, x) in [(1, Phase::Down, 200.), (2, Phase::Down, 300.),
                           (2, Phase::Up, 400.), (1, Phase::Up, 200.)] {
        gallery.pointer(point(id, phase, x, 220., Source::Finger), 1.);
    }
    assert_eq!(gallery.preview.as_ref().unwrap().zoom, 2.);
    assert_eq!(gallery.state.zoom, 1.);
    assert!(gallery.gesture.released.is_none());
}

#[test]
fn a_stationary_pinch_origin_cannot_toggle_or_open_card_controls() {
    fn paint(ctx: &Context, gallery: &mut Gallery, button: Option<(Pos2, bool)>) {
        let bounds = cell(0., 0., 840., 520.);
        let mut raw = egui::RawInput { screen_rect: Some(bounds), ..Default::default() };
        if let Some((pos, pressed)) = button {
            raw.events.push(egui::Event::PointerMoved(pos));
            raw.events.push(egui::Event::PointerButton {
                pos, pressed, button: egui::PointerButton::Primary, modifiers: Modifiers::default(),
            });
        }
        let _ = ctx.run(raw, |ctx| {
            gallery.cache.begin(ctx, true, false);
            gallery.gesture.controls.clear();
            gallery.gesture.hits.clear();
            egui::CentralPanel::default().frame(egui::Frame::NONE)
                .show(ctx, |ui| gallery.shelf(ui, bounds, true));
        });
    }
    for control in 0..4 {
        let desk = Desk::new(PathBuf::new(), true, None);
        let ctx = &desk.context;
        let mut gallery = Gallery::default();
        gallery.view(View::Grid);
        gallery.choose.multi = control == 3;
        gallery.page = Arc::new(Page {
            items: vec![Arc::new(Card {
                key: "synthetic.mds".into(), title: "合成".into(), path: "synthetic.mds".into(),
                kind: Kind::Project, stamp: Default::default(), time: 0, bytes: 0, members: vec![],
            })],
            ..Default::default()
        });
        paint(ctx, &mut gallery, None);
        let actions = gallery.gesture.controls[0];
        let pos = match control {
            1 => actions.center() + vec2(20., 0.),
            2 => gallery.gesture.controls[1].center(),
            _ => actions.center() - vec2(20., 0.),
        };
        // The toolkit sees the first finger as a primary pointer. The other
        // contact is handled by the gallery and never moves that pointer.
        let first = |phase| point(11, phase, pos.x, pos.y, Source::Finger);
        let second = |phase| point(12, phase, pos.x + 80., pos.y, Source::Finger);
        gallery.pointer(first(Phase::Down), 1.);
        paint(ctx, &mut gallery, Some((pos, true)));
        gallery.pointer(second(Phase::Down), 1.);
        gallery.pointer(second(Phase::Up), 1.);
        gallery.pointer(first(Phase::Up), 1.);
        paint(ctx, &mut gallery, Some((pos, false)));
        assert!(gallery.state.stars.is_empty() && gallery.choose.keys.is_empty());
        assert!(gallery.dialog.is_none() && gallery.preview.is_none() && gallery.launch.is_none());
        // The next deliberate touch must remain immediately actionable.
        gallery.pointer(first(Phase::Down), 1.);
        paint(ctx, &mut gallery, Some((pos, true)));
        gallery.pointer(first(Phase::Up), 1.);
        paint(ctx, &mut gallery, Some((pos, false)));
        match control {
            0 => assert!(gallery.state.stars.contains("synthetic.mds")),
            1 => assert!(gallery.dialog.is_some()),
            2 => assert!(gallery.preview.is_some()),
            _ => assert!(gallery.choose.keys.contains("synthetic.mds")),
        }
    }
}

#[test]
fn carousel_wraps_and_preview_pan_stays_bounded() {
    let mut g = Gallery::default();
    Arc::make_mut(&mut g.state).view = View::Gallery;
    g.page = Arc::new(Page {
        items: (0..3).map(Card::study).collect(),
        ..Default::default()
    });
    g.gesture.area = cell(0., 0., 700., 440.);
    g.pointer(point(1, Phase::Down, 115., 100., Source::Pen), 1.);
    g.pointer(point(1, Phase::Move, 189., 100., Source::Pen), 1.);
    g.pointer(point(1, Phase::Up, 189., 100., Source::Pen), 1.);
    assert_eq!(g.choose.focus, 2);
    g.preview = Some(input::Look::default());
    let view = g.gesture.area;
    let pose = g.preview.as_mut().unwrap();
    pose.adjust(view, view.center(), 30., vec2(99_999., -99_999.));
    assert_eq!(pose.zoom, 12.);
    assert_eq!(pose.shift.x, view.width() * 5.5);
    pose.adjust(view, view.center(), 0.001, Vec2::ZERO);
    assert_eq!(pose.shift, Vec2::ZERO);
    assert!(g.back());
    assert!(g.preview.is_none());
}

#[test]
fn inaccessible_layout_keeps_scan_results_and_avoids_overwriting_settings() {
    let mut g = Gallery::default();
    let mut bank = Bank::default();
    for (title, kind) in [("page.mds", Kind::Project), ("scenes", Kind::Folder)] {
        let card = Card {
            key: title.into(),
            path: title.into(),
            title: title.into(),
            kind,
            stamp: Default::default(),
            time: 0,
            bytes: 0,
            members: vec![],
        };
        bank.entries.insert(card.key.clone(), Arc::new(card));
    }
    let ctx = mousedraw_workset::Context::standalone();
    g.bank_ready(Scan::new(bank, Some(Err("配置不可写".into())), &ctx).unwrap());
    assert_eq!(g.query.mode, Mode::Projects);
    assert!(g.work.read_only);
    assert_eq!(g.folders.len(), 1);
    assert_eq!(g.bank.entries.len(), 2);
    g.view(View::List);
    assert!(!g.work.dirty);
    g.refresh();
    assert!(g.work.load);
    g.bank_ready(Scan::new(Bank::default(), Some(Ok((State::default(), None))), &ctx).unwrap());
    assert!(!g.work.read_only);
    g.view(View::List);
    assert!(g.work.dirty);
}

#[test]
fn preview_pan_respects_the_letterboxed_image() {
    let bounds = cell(0., 0., 400., 700.);
    let mut look = input::Look::default();
    look.fit(bounds, vec2(400., 100.));
    look.adjust(bounds, bounds.center(), 2., vec2(350., 450.));
    assert_eq!(look.shift, vec2(200., 0.));
    look.adjust(bounds, bounds.center(), 5., vec2(-5000., 5000.));
    assert_eq!(look.shift, vec2(-1800., 150.));
}

#[test]
fn scrolling_a_preview_cannot_advance_the_gallery_behind_it() {
    let mut desk = Desk::new(PathBuf::new(), false, None);
    let ctx = desk.context.clone();
    let mut g = Gallery::default();
    g.ready = true;
    g.page = Arc::new(Page {
        items: (0..3).map(Card::study).collect(),
        ..Default::default()
    });
    g.preview = Some(input::Look::default());
    for i in 0..4 {
        let mut raw = egui::RawInput {
            screen_rect: Some(cell(0., 0., 1280., 800.)),
            ..Default::default()
        };
        raw.events.push(egui::Event::PointerMoved(pos2(720., 370.)));
        if i == 3 {
            raw.events.push(egui::Event::MouseWheel {
                unit: egui::MouseWheelUnit::Point,
                delta: vec2(0., 90.),
                modifiers: Modifiers::default(),
            });
        }
        let _ = ctx.run(raw, |ctx| {
            g.cache.begin(ctx, false, false);
            egui::CentralPanel::default()
                .frame(egui::Frame::NONE)
                .show(ctx, |ui| g.ui(ui, &mut desk));
            g.dialogs(ctx, &mut desk);
        });
    }
    assert_eq!(g.choose.focus, 0);
    assert!(g.preview.as_ref().unwrap().zoom > 1.);
}

#[test]
fn sorted_results_follow_the_same_file_and_a_new_query_cannot_launch_an_old_row() {
    let mut g = Gallery::default();
    let original = (0..3).map(Card::study).collect::<Vec<_>>();
    g.page = Arc::new(Page {
        items: original.clone(),
        ..Default::default()
    });
    g.choose.anchor = Some(2);
    g.preview = Some(input::Look::default());
    g.sort(Sort::Name);
    let reverse = Page {
        items: original.iter().rev().cloned().collect(),
        ..Default::default()
    };
    g.page_ready(Filtered::new(
        reverse,
        Some(original[0].key.clone()),
        Some(original[2].key.clone()),
    ));
    assert_eq!(g.choose.focus, 2);
    assert_eq!(g.choose.anchor, Some(0));
    assert!(g.choose.reveal);
    assert!(g.preview.is_some());
    g.query.search = "another".into();
    g.search_changed();
    assert!(g.preview.is_none());
    assert!(g.work.filter);
    assert!(g.current().is_none());
}

#[test]
fn pointer_tracks_new_rows_during_drag_and_ignores_button_origins() {
    let mut g = Gallery::default();
    g.view(View::Grid);
    g.page = Arc::new(Page {
        items: (0..4)
            .map(|i| {
                let path = format!("{i}.mds");
                Arc::new(Card {
                    key: path.clone(),
                    title: path.clone(),
                    path,
                    kind: Kind::Project,
                    stamp: Default::default(),
                    time: 0,
                    bytes: 0,
                    members: vec![],
                })
            })
            .collect(),
        ..Default::default()
    });
    let a = cell(10., 10., 180., 90.);
    let b = cell(10., 110., 180., 90.);
    g.gesture.area = cell(0., 0., 250., 210.);
    g.gesture.hits = vec![(0, a), (1, b)];
    g.gesture.controls.push(cell(11., 11., 32., 32.));
    g.pointer(point(8, Phase::Down, 25., 25., Source::Mouse), 1.);
    g.pointer(point(8, Phase::Move, 95., 165., Source::Mouse), 1.);
    assert!(g.gesture.feedback.is_none());
    g.pointer(point(8, Phase::Up, 95., 165., Source::Mouse), 1.);
    g.pointer(point(9, Phase::Down, 70., 45., Source::Mouse), 1.);
    g.pointer(point(9, Phase::Move, 95., 165., Source::Mouse), 1.);
    assert_eq!(g.gesture.feedback.unwrap().how, Place::Stack);
    g.gesture.hits = vec![(2, a), (3, b)];
    g.drag_target();
    assert_eq!(g.gesture.feedback.unwrap().at, 3);
    g.pointer(point(9, Phase::Up, 95., 165., Source::Mouse), 1.);
    assert!(g.dialog.is_some());
    assert!(!g.gesture.allow());
}

#[test]
fn inactive_gallery_never_blocks_shutdown_and_only_owns_its_picker() {
    let mut g = Gallery::default();
    g.update().zoom = 1.2;
    assert!(!g.busy());
    assert!(!g.export_path(Some(PathBuf::from("elsewhere"))));
    g.work.pick = Some((vec![], true));
    assert!(g.export_path(None));
    assert!(g.work.pick.is_none());
    assert!(g.work.save_as.is_none());
}

/// Generate only the synthetic practice shelf for CI. The caller supplies
/// a fresh desk with no data directory. No filesystem or network access.
impl Gallery {
    pub(crate) fn fixture(&mut self, ctx: &Context, mode: u8, focus: usize) {
        *self = Self::default();
        self.ready = true;
        self.initial = false;
        self.query.mode = Mode::Samples;
        self.page = Arc::new(Page {
            items: (0..3).map(Card::study).collect(),
            counts: [0, 0, 0, 0, 0, 3],
            eligible: 0,
        });
        self.choose.focus = focus.min(2);
        Arc::make_mut(&mut self.state).view = match mode {
            1 => View::Grid,
            2 => View::List,
            _ => View::Gallery,
        };
        for (i, card) in self.page.items.iter().enumerate() {
            self.cache.prefill(ctx, card, 160);
            self.cache.prefill(ctx, card, 256);
            self.cache.prefill(ctx, card, 320);
            if i == self.choose.focus && mode == 0 {
                self.cache.prefill(ctx, card, 1024);
            }
        }
    }
}

#[test]
fn gallery_layout_paints_small_large_and_portrait_without_external_files() {
    for (w, h, android) in [
        (1280., 800., false),
        (800., 1280., true),
        (1024., 640., true),
        (390., 720., true),
    ] {
        let mut desk = Desk::new(PathBuf::new(), android, None);
        let ctx = desk.context.clone();
        let mut gallery = Gallery::default();
        gallery.ready = true;
        gallery.query.mode = Mode::Samples;
        gallery.page = Arc::new(Page {
            items: (0..3).map(Card::study).collect(),
            counts: [0, 0, 0, 0, 0, 3],
            eligible: 0,
        });
        for view in [View::Gallery, View::Grid, View::List] {
            gallery.view(view);
            let raw = egui::RawInput {
                screen_rect: Some(cell(0., 0., w, h)),
                ..Default::default()
            };
            let output = ctx.run(raw, |ctx| {
                gallery.cache.begin(ctx, android, false);
                egui::CentralPanel::default()
                    .frame(egui::Frame::NONE)
                    .show(ctx, |ui| gallery.ui(ui, &mut desk));
            });
            assert!(!output.shapes.is_empty());
            assert!(gallery.gesture.area.is_positive());
            assert_eq!(gallery.choose.focus, 0);
        }
    }
}
