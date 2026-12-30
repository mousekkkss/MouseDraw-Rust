use super::*;

impl Shelf {
    pub(crate) fn fixture_docked(&mut self,ctx:&egui::Context){
        self.fixture(ctx);
        // Start directly in the dock. Closing a full browser triggers a real
        // preferences commit and discards its preview textures.
        self.was_open=false;
        self.open=false;
    }
    /// Only deterministic procedural recipes, immediately available to a
    /// headless render. Never enumerate the local library or brush directory.
    pub(crate) fn fixture(&mut self, ctx: &egui::Context) {
        self.open = true;
        self.was_open = true;
        self.initialized = true;
        self.loaded = true;
        self.picker = None;
        self.destination = None;
        self.pending = None;
        self.saving = None;
        self.task = None;
        self.dirty = false;
        self.sources = Default::default();
        self.book = Book::default();
        self.prefs = Preferences::default();
        self.query = Query::default();
        self.cache = Default::default();
        self.cards = Library::samples(&self.book);
        let folder = self.book.folder(None, "", "插画参考").unwrap();
        self.book.folder(None, "", "纸张与肌理").unwrap();
        let job = materials::Context::standalone();
        for (index, card) in self.cards.iter_mut().enumerate() {
            if [1, 4, 7, 10].contains(&index) {
                self.book.mark(card.id()).star = true;
            }
            if card.kind == Kind::Image {
                self.book.mark(card.id()).folder = Some(folder.clone());
                self.book.remember(card.id(), 10 + index as u64);
            }
            card.update(&self.book);
            let preview = self.library.preview(card, 960, 32 * MIB, &job).unwrap();
            self.cache.fixture(ctx, card, preview);
        }
        let mut brush = Brush::studio_default(Tool::Brush);
        for (index, name) in ["圆头硬笔", "软边画笔", "颗粒铅笔"].into_iter().enumerate()
        {
            let id = format!("brush-preview-{index}");
            let card = Card::new(
                Meta::brush(id.clone(), name.into()),
                Origin::Brush,
                0,
                &self.book,
            );
            brush.hardness = [1., 0.17, 0.8][index];
            brush.grain = if index == 2 { 0.65 } else { 0. };
            brush.size = [26., 62., 20.][index];
            self.cache.fixture(
                ctx,
                &card,
                materials::brush_preview(brush.clone(), &job).unwrap(),
            );
            self.sources
                .items
                .insert(id, (format!("base-{index}"), brush.clone()));
            self.cards.insert((index + 1) * 4, card);
        }
        let id = self
            .cards
            .iter()
            .find(|c| c.kind == Kind::Image)
            .unwrap()
            .id()
            .to_owned();
        self.choose(id);
        self.reindex();
        self.rebuild();
        self.previous_width = 0.;
        self.notice("本机素材库");
    }
}

fn example() -> (tempfile::TempDir, Shelf) {
    let dir = tempfile::tempdir().unwrap();
    let mut shelf = Shelf::new(dir.path());
    let report = shelf
        .library
        .scan(&materials::Context::standalone())
        .unwrap();
    shelf.cards = report.cards;
    shelf.book = report.book;
    shelf.loaded = true;
    shelf.open = true;
    shelf.reindex();
    shelf.rebuild();
    (dir, shelf)
}
fn point(id: u64, phase: Phase) -> Pointer {
    Pointer {
        id,
        phase,
        source: Source::Finger,
        x: 0.,
        y: 0.,
        pressure: 1.,
        tilt_x: 0.,
        tilt_y: 0.,
        azimuth: 0.,
        time_us: 250_000 * id,
        buttons: 0,
    }
}
#[test]
fn original_region_covers_a_mirrored_rotated_zoom_after_panning() {
    let mut zoom = Zoom {
        flipped: true,
        ..Default::default()
    };
    let stage = Rect::from_min_size(pos2(90., 33.), vec2(730., 523.));
    let image = vec2(8192., 6144.);
    zoom.move_view(
        stage,
        stage.center(),
        stage.center() + vec2(1080., -340.),
        15.,
        0.68,
    );
    let [x, y, r, b] = zoom.original_region(stage, image).unwrap();
    assert!(r - x < 1700 && b - y < 1700);
    for point in [
        stage.left_top(),
        stage.right_top(),
        stage.left_bottom(),
        stage.right_bottom(),
        stage.center(),
    ] {
        let uv = zoom.uv(stage, image, point).unwrap();
        assert!((x as f32..=r as f32).contains(&(uv.x * image.x)));
        assert!((y as f32..=b as f32).contains(&(uv.y * image.y)));
    }
    zoom.repeat = Repeat::Mirror;
    assert!(zoom.original_region(stage, image).is_none());
}
#[test]
fn repeated_preview_and_document_use_same_axis_parity() {
    let zoom = Zoom {
        repeat: Repeat::Mirror,
        ..Default::default()
    };
    let stage = Rect::from_min_size(Pos2::ZERO, vec2(100., 100.));
    let raw = vec2(50., 50.);
    let left = zoom.uv(stage, raw, pos2(-25., 20.)).unwrap();
    let right = zoom.uv(stage, raw, pos2(125., 20.)).unwrap();
    assert!((left.x - 0.25).abs() < 0.0001);
    assert!((right.x - 0.75).abs() < 0.0001);
    assert!((right.y - 0.2).abs() < 0.0001);
}
#[test]
fn filters_never_keep_hidden_items_in_a_batch() {
    let (_tmp, mut shelf) = example();
    let first = shelf.cards[0].id().to_owned();
    let second = shelf.cards[1].id().to_owned();
    shelf.many = true;
    shelf.checked.extend([first.clone(), second.clone()]);
    shelf.star();
    shelf.rebuild();
    assert!(shelf.cards[0].favorite && shelf.cards[1].favorite);
    shelf.mark(&[first], |m| m.hidden = true);
    shelf.rebuild();
    assert_eq!(shelf.selected_ids(), [second]);
    shelf.scope(Scope::Hidden);
    shelf.rebuild();
    assert_eq!(shelf.results.list, [0]);
    shelf.hide_selected();
    shelf.rebuild();
    assert!(shelf.results.list.is_empty());
}
#[test]
fn range_selection_uses_visible_order_in_both_directions() {
    let (_tmp, mut shelf) = example();
    shelf.query.reverse = true;
    shelf.changed = true;
    shelf.rebuild();
    let order = shelf.results.list.clone();
    shelf.choose(shelf.cards[order[5]].id().into());
    shelf.select_range(order[3]);
    assert_eq!(shelf.chosen(), order[3..=5]);
    shelf.select_range(order[7]);
    assert_eq!(shelf.chosen(), order[3..=7]);
    shelf.checked.clear();
    shelf.select_range(order[5]);
    assert_eq!(shelf.chosen(), [order[5]]);
}
#[test]
fn default_tip_action_and_explicit_placement_are_distinct() {
    let (_tmp, mut shelf) = example();
    let find = |kind| {
        shelf
            .cards
            .iter()
            .find(|c| c.kind == kind)
            .unwrap()
            .id()
            .to_owned()
    };
    let pattern = find(Kind::Pattern);
    let tip = find(Kind::Tip);
    shelf.choose(pattern);
    assert_eq!(shelf.options.repeat, Repeat::Tile);
    shelf.choose(tip);
    assert_eq!(shelf.options.repeat, Repeat::None);
    shelf.activate_default();
    assert!(matches!(
        shelf.action.take(),
        Some(Action::Texture { paper: false, .. })
    ));
    shelf.apply_selected(false);
    assert!(matches!(
        shelf.action.take(),
        Some(Action::Place {
            new: false,
            at: None,
            ..
        })
    ));
    shelf.scope(Scope::Surface);
    shelf.rebuild();
    shelf.activate_default();
    assert!(matches!(
        shelf.action.take(),
        Some(Action::Place {
            new: false,
            at: None,
            ..
        })
    ));
}
#[test]
fn pinning_has_a_budget_and_never_duplicates_sources() {
    let (_tmp, mut shelf) = example();
    let ids: Vec<_> = shelf.cards.iter().map(|c| c.id().to_owned()).collect();
    shelf.pin(&ids[..2]).unwrap();
    shelf.pin(&ids[..1]).unwrap();
    assert_eq!(shelf.prefs.refs.len(), 2);
    assert!(shelf.pin(&ids[..13]).is_err());
    assert_eq!(shelf.prefs.refs.len(), 2);
    let state = serde_json::to_string(&shelf.prefs).unwrap();
    assert!(!state.contains("sha256") && !state.contains("pixels"));
    let layout: Preferences = serde_json::from_str(&state).unwrap();
    assert!(layout.refs.iter().all(Reference::valid));
}
#[test]
fn two_finger_reference_gesture_keeps_preview_anchor() {
    let (_tmp, mut shelf) = example();
    let r = Rect::from_min_size(pos2(20., 30.), vec2(320., 200.));
    let raw = vec2(200., 140.);
    let a = pos2(130., 90.);
    let b = pos2(165., 86.);
    let c = pos2(195., 92.);
    let expected = shelf.zoom.uv(r, raw, a).unwrap();
    shelf.viewports.push((Target::Panel, r));
    assert!(!shelf.finger(point(9, Phase::Down), pos2(530., 370.)));
    assert!(shelf.finger(point(1, Phase::Down), a));
    assert!(shelf.finger(point(2, Phase::Down), b));
    assert!(shelf.finger(point(2, Phase::Move), c));
    let actual = shelf.zoom.uv(r, raw, a).unwrap();
    assert!(actual.distance(expected) < 1e-4);
    assert!(shelf.zoom.factor > 1.5);
    shelf.cancel_gesture();
    assert!(!shelf.finger(point(1, Phase::Move), a));
}
#[test]
fn final_reference_positions_are_applied_once_without_requiring_a_move() {
    let (_tmp, mut shelf) = example();
    let rect = Rect::from_min_size(pos2(20., 30.), vec2(320., 200.));
    shelf.viewports.push((Target::Panel, rect));
    let a = pos2(108., 80.);
    let b = pos2(170., 111.);
    assert!(shelf.finger(point(8, Phase::Down), a));
    assert!(shelf.finger(point(8, Phase::Up), b));
    assert_eq!(shelf.zoom.offset, [62., 31.]);
    assert!(!shelf.gesture.active());
    assert!(shelf.finger(point(8, Phase::Down), b));
    assert!(shelf.finger(point(8, Phase::Move), a));
    assert!(shelf.finger(point(8, Phase::Up), a));
    assert_eq!(shelf.zoom.offset, [0., 0.]);
    for phase in [Phase::Cancel, Phase::Leave] {
        assert!(shelf.finger(point(8, Phase::Down), a));
        assert!(shelf.finger(point(8, phase), b));
        assert_eq!(shelf.zoom.offset, [0., 0.]);
        assert!(!shelf.gesture.active());
    }
}

#[test]
fn a_lower_id_third_contact_cannot_change_the_pinch_or_take_over_on_release() {
    let (_tmp, mut shelf) = example();
    let rect = Rect::from_min_size(pos2(20., 30.), vec2(320., 200.));
    shelf.viewports.push((Target::Panel, rect));
    let (a, b) = (pos2(100., 110.), pos2(160., 110.));
    let raw = vec2(320., 200.);
    let anchor = shelf.zoom.uv(rect, raw, a).unwrap();
    assert!(shelf.finger(point(10, Phase::Down), a));
    assert!(shelf.finger(point(20, Phase::Down), b));
    assert!(shelf.finger(point(1, Phase::Down), pos2(290., 200.)));
    assert!(shelf.finger(point(1, Phase::Move), pos2(10., 500.)));
    assert_eq!(shelf.zoom.factor, 1.);
    assert_eq!(shelf.zoom.offset, [0., 0.]);
    assert!(shelf.finger(point(20, Phase::Up), pos2(220., 110.)));
    assert_eq!(shelf.zoom.factor, 2.);
    assert!(shelf.zoom.uv(rect, raw, a).unwrap().distance(anchor) < 1e-5);
    let offset = shelf.zoom.offset;
    assert!(shelf.finger(point(1, Phase::Move), pos2(120., 80.)));
    assert!(shelf.finger(point(10, Phase::Up), a));
    assert!(!shelf.gesture.active());
    assert!(shelf.finger(point(1, Phase::Up), b));
    assert_eq!(shelf.zoom.offset, offset);
    assert_eq!(shelf.zoom.factor, 2.);
    assert_eq!(shelf.zoom.rotation, 0.);
    // Pointer ids can be used again by the very next Android stream.
    assert!(shelf.finger(point(1, Phase::Down), b));
    assert!(shelf.finger(point(1, Phase::Up), b + vec2(10., -8.)));
    assert_eq!(shelf.zoom.offset, [offset[0] + 10., offset[1] - 8.]);
}

#[test]
fn a_cancelled_reference_drag_breaks_the_double_tap_chain() {
    let (_tmp, mut shelf) = example();
    let rect = Rect::from_min_size(pos2(20., 30.), vec2(320., 200.));
    shelf.viewports.push((Target::Panel, rect));
    shelf.zoom.factor = 2.;
    for phase in [Phase::Up, Phase::Cancel, Phase::Up] {
        assert!(shelf.finger(point(1, Phase::Down), rect.center()));
        assert!(shelf.finger(point(1, phase), rect.center()));
    }
    assert_eq!(shelf.zoom.factor, 2.);
    assert!(shelf.finger(point(1, Phase::Down), rect.center()));
    assert!(shelf.finger(point(1, Phase::Up), rect.center()));
    assert_eq!(shelf.zoom.factor, 1.);
}

#[test]
fn back_closes_the_active_level_first() {
    let (_tmp, mut shelf) = example();
    shelf.loupe = true;
    shelf.edit_selected();
    assert!(shelf.back() && shelf.loupe);
    assert!(shelf.back() && shelf.open);
    shelf.previous_width = 1200.;
    assert!(shelf.back() && !shelf.modal());
    assert!(!shelf.back());
}
#[test]
fn embedded_maps_keep_color_and_deduplicate_shared_references() {
    use mousedraw_ink::{DualTip, TipSequence};
    let tip = Texture::new(2, 1, vec![65535, 5243]).unwrap();
    let colored = Texture::colored(2, 1, vec![[7, 7, 7, 65535], [0, 0, 111, 5243]]).unwrap();
    let grain = Texture::new(1, 2, vec![65535, 5243]).unwrap();
    let brush = Brush {
        tip: Some(tip.clone()),
        dual: Some(DualTip {
            tip: Some(tip.clone()),
            ..Default::default()
        }),
        sequence: Some(TipSequence {
            tips: vec![tip, colored.clone()],
            ..Default::default()
        }),
        texture: Some(grain.clone()),
        ..Default::default()
    };
    let ctx = materials::Context::standalone();
    let result = parts::inspect(
        [("甲".into(), brush.clone()), ("乙".into(), brush)],
        8 * MIB,
        &ctx,
    )
    .unwrap();
    assert_eq!(result.len(), 3);
    assert!(result.iter().all(|p| p.marked && p.handle.is_none()));
    assert_eq!(result[0].kind, Kind::Tip);
    assert_eq!(result[1].image.rgb(), colored.rgb());
    assert_eq!(result[2].kind, Kind::Texture);
    assert_eq!(result[2].image, grain);
}
#[test]
fn map_inspection_rejects_missing_and_over_budget_payloads() {
    let ctx = materials::Context::standalone();
    let make = |tip| {
        [(
            "合成".into(),
            Brush {
                tip,
                ..Default::default()
            },
        )]
    };
    assert!(parts::inspect(make(None), MIB, &ctx).is_err());
    assert!(parts::inspect(make(Texture::new(3, 1, vec![1; 3])), 12, &ctx).is_err());
    for ext in ["LAYER", "tool", "SUT", "sutg"] {
        assert!(parts::tool_file(Path::new(&format!("local.{ext}"))));
    }
    assert!(!parts::tool_file(Path::new("local.sut.zip")));
}
#[test]
fn compact_and_desktop_layouts_build_without_an_android_or_gpu_surface() {
    let (_tmp, mut shelf) = example();
    let ctx = Context::default();
    let mut fonts = egui::FontDefinitions::default();
    fonts.font_data.insert(
        "lucide".into(),
        egui::FontData::from_static(lucide_icons::LUCIDE_FONT_BYTES).into(),
    );
    fonts.families.insert(
        egui::FontFamily::Name("lucide".into()),
        vec!["lucide".into()],
    );
    ctx.set_fonts(fonts);
    for size in [
        vec2(1340., 850.),
        vec2(810., 520.),
        vec2(380., 690.),
        vec2(1280., 730.),
    ] {
        for _ in 0..2 {
            let frame = egui::RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, size)),
                ..Default::default()
            };
            let output = ctx.run(frame, |ctx| shelf.browser(ctx));
            assert!(!output.shapes.is_empty());
        }
        assert_eq!(shelf.side, size.x > 1154.);
        assert_eq!(shelf.detail, size.x > 970.);
    }
}

#[test]
fn trash_respects_checked_items_hidden_flags_and_cancel() {
    let (_dir, mut shelf) = example();
    let ids: Vec<_> = shelf.results.list.iter().take(3)
        .map(|i| shelf.cards[*i].id().to_owned()).collect();
    assert_eq!(ids.len(), 3);
    shelf.many = true;
    shelf.trash_action();
    assert!(shelf.form.is_none());
    shelf.checked.extend(ids[..2].iter().cloned());
    shelf.trash_action();
    assert!(matches!(shelf.form, Some(Form::Delete(ref x)) if x.len() == 2));
    assert!(shelf.back());
    assert!(shelf.cards.iter().all(|c| !c.deleted));
    shelf.mark(&ids[..1], |m| { m.hidden = true; m.star = true; });
    shelf.move_trash(&ids[..2], true).unwrap();
    shelf.rebuild();
    assert!(!shelf.many && shelf.checked.is_empty());
    for scope in [Scope::Star, Scope::Hidden, Scope::All, Scope::Recent] {
        shelf.scope(scope);
        shelf.rebuild();
        assert!(shelf.results.list.iter().all(|i| !ids[..2].contains(&shelf.cards[*i].id().to_string())));
    }
    shelf.scope(Scope::Trash);
    shelf.rebuild();
    assert_eq!(shelf.results.list.len(), 2);
    assert!(!shelf.can_purge());
    shelf.move_trash(&ids[..2], false).unwrap();
    shelf.rebuild();
    assert!(shelf.results.list.is_empty());
    shelf.scope(Scope::Hidden);
    shelf.rebuild();
    assert_eq!(shelf.prefs.selected, ids[0]);
    assert!(shelf.cards[shelf.selected().unwrap()].favorite);
}

#[test]
fn trash_persists_and_foreign_catalogue_cannot_delete() {
    let (_dir, mut shelf) = example();
    let id = shelf.prefs.selected.clone();
    shelf.move_trash(std::slice::from_ref(&id), true).unwrap();
    shelf.library.save_book(&shelf.book).unwrap();
    let report = shelf.library.scan(&materials::Context::standalone()).unwrap();
    assert!(report.cards.iter().any(|card| card.id() == id && card.deleted));
    let mut other = Book::default();
    other.merge(report.book).unwrap();
    assert!(!other.mark(&id).deleted);
    assert!(shelf.prepare_purge(&id).is_err());
    assert!(!shelf.accepts(Path::new("project.zip")));
    assert!(shelf.accepts(Path::new("library.MDASSETS")));
}
