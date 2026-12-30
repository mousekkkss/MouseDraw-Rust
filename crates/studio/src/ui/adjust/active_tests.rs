use super::*;
use std::time::Duration;

fn tablet(mode: Mode) -> Desk {
    let mut d = Desk::new(Default::default(), true, None);
    d.size = [1504, 2048];
    d.ppp = 2.;
    d.gallery.open = false;
    d.choose_layout(mode);
    settle(&mut d);
    d
}

fn settle(d: &mut Desk) {
    for _ in 0..3 { let _ = d.run(Duration::from_secs_f64(d.now + 0.016)); }
}

fn send(d: &mut Desk, at: Pos2, phase: Phase) {
    d.pointer(Pointer {
        phase, source: Source::Finger, id: 18, pressure: 0.6,
        x: at.x * d.ppp, y: at.y * d.ppp, tilt_x: 0., tilt_y: 0., azimuth: 0.,
        buttons: u32::from(matches!(phase, Phase::Down | Phase::Move)),
        time_us: (d.now * 1e6) as u64,
    });
}

fn power(d: &Desk) -> f32 { Binding::for_desk(d, Power).unwrap().get(d) }

#[test]
fn opening_shared_controls_preserves_wide_values_but_edits_still_obey_each_range() {
    let ctx = Context::default();
    let rows = [
        (cell(32., 32., 320., 42.), "大小", (1., 1200.), "px", true),
        (cell(32., 91., 320., 42.), "流量", (0.001, 1.), "%", false),
        (cell(32., 150., 320., 30.), "笔径", (1., 1000.), "px", false),
    ];
    let frame = |values: &mut [f32; 3], events| {
        let raw = egui::RawInput {
            screen_rect: Some(cell(0., 0., 520., 320.)), events, ..Default::default()
        };
        let mut changed = [false; 3];
        let _ = ctx.run(raw, |ctx| {
            egui::CentralPanel::default().show(ctx, |ui| {
                for (i, (r, name, bounds, unit, curve)) in rows.into_iter().enumerate() {
                    changed[i] |= control(ui, r, name, &mut values[i], bounds, unit, curve).changed();
                }
            });
        });
        changed
    };
    let press = |p, pressed| vec![
        egui::Event::PointerMoved(p), egui::Event::PointerButton {
            pos: p, button: egui::PointerButton::Primary, pressed, modifiers: egui::Modifiers::NONE,
        },
    ];
    let prior = [1729., 0., 5036.];
    let mut values = prior;
    for _ in 0..3 {
        assert_eq!(frame(&mut values, vec![]), [false; 3]);
        assert_eq!(values, prior);
    }
    // A completely unrelated control still must not truncate the other rows.
    let low = rows[1].0.left_center() + vec2(83., 0.);
    let _ = frame(&mut values, press(low, true));
    let _ = frame(&mut values, press(low, false));
    assert_eq!(values, [1729., 0.001, 5036.]);
    let high = rows[0].0.right_center() - vec2(76., 0.);
    let _ = frame(&mut values, press(high, true));
    let _ = frame(&mut values, press(high, false));
    assert_eq!(values, [1200., 0.001, 5036.]);
    // The compact rail accepts a wider typed diameter than its track.
    let field = rows[2].0.right_center() - vec2(39., 0.);
    let _ = frame(&mut values, press(field, true));
    let _ = frame(&mut values, press(field, false));
    let _ = frame(&mut values, vec![]);
    assert!(ctx.wants_keyboard_input());
    let _ = frame(&mut values, vec![egui::Event::Text("99999".into()), egui::Event::Key {
        key: Key::Enter, physical_key: Some(Key::Enter), pressed: true, repeat: false,
        modifiers: egui::Modifiers::NONE,
    }]);
    let _ = frame(&mut values, vec![]);
    assert_eq!(values, [1200., 0.001, 4096.]);
}

fn tap(d: &mut Desk, p: Pos2) {
    send(d, p, Phase::Down);
    let _ = d.run(Duration::from_secs_f64(d.now + 0.016));
    send(d, p, Phase::Up);
    settle(d);
}

fn sketch_panel(d: &mut Desk, index: usize, above: bool) -> Rect {
    settle(d);
    let ring = d.shell.adjust.hits[index].unwrap().area;
    tap(d, ring.center());
    assert!(d.shell.adjust.modal());
    let panel = d.context.data_mut(|m| m.get_temp::<Rect>(Id::new("sketch-dial-window"))).unwrap();
    assert!(d.context.screen_rect().contains_rect(panel), "clipped {panel:?}");
    assert!(if above { panel.bottom() < ring.top() } else { panel.top() > ring.bottom() },
        "covered ring {ring:?} with {panel:?}");
    panel
}

fn sketch_row(d: &Desk, name: &str) -> Option<Rect> {
    d.context.data_mut(|m| m.get_temp::<Rect>(Id::new(("sketch-adjust", name))))
}

#[test]
fn sketch_dials_follow_the_strip_and_expose_distinct_live_controls() {
    let mut d = tablet(Mode::Sketch);
    d.brush_mut().angle = 0.;
    let revision = d.editor.revision();
    let top = sketch_panel(&mut d, 0, false);
    assert!(sketch_row(&d, "柔软度").is_none());
    let angle = sketch_row(&d, "角度").unwrap();
    assert!(top.contains_rect(angle));
    tap(&mut d, angle.center() - vec2(42., 0.));
    assert!(d.brush().angle < -0.4);
    assert_eq!(d.editor.revision(), revision);
    let foot = sketch_row(&d, "操作").unwrap();
    tap(&mut d, foot.left_center() + vec2(21., 0.));
    assert!(!d.shell.adjust.modal());

    let mut d = tablet(Mode::Sketch);
    d.size = [1440, 900];
    d.shell.options.header = Some([0.28, 1.]);
    d.select_tool(Tool::Eraser);
    d.brush_mut().hardness = 0.9;
    let ink = d.brushes[slot(Tool::Brush)].clone();
    let bottom = sketch_panel(&mut d, 1, true);
    assert!(sketch_row(&d, "角度").is_none());
    assert!(sketch_row(&d, "防抖").is_none());
    let soft = sketch_row(&d, "柔软度").unwrap();
    assert!(bottom.contains_rect(soft));
    tap(&mut d, soft.center());
    assert!((0.35..0.7).contains(&d.brush().hardness));
    assert_eq!(d.brushes[slot(Tool::Brush)], ink);
    assert!(!d.editor.can_undo());
}

#[test]
fn sketch_smudge_dial_keeps_both_layer_rail_positions_clear() {
    for left in [false, true] {
        let mut d = tablet(Mode::Sketch);
        d.shell.layer_strip = true;
        d.shell.options.rail = true;
        d.controls.left_handed = left;
        d.panel = false;
        d.select_tool(Tool::Smudge);
        d.size = [1120, 1784];
        let _ = sketch_panel(&mut d, 1, false);
        for width in [560, 465, 384, 340, 320, 752, 768, 860] {
            d.size = [width * 2, 1784];
            settle(&mut d);
            assert!(d.shell.adjust.modal());
            let r = d.context.data_mut(|m| m.get_temp::<Rect>(Id::new("sketch-dial-window"))).unwrap();
            let rail = if width < 580 { 54. } else { 69. };
            assert!(if left { r.left() >= rail + 3. } else { r.right() + rail + 3. <= width as f32 },
                "smudge controls {r:?} obstructed the layer strip at {width} points, left={left}");
            let sample = d.context.read_response(Id::new(("smudge-mixture", "采样可见下层"))).unwrap();
            assert!(r.contains_rect(sample.interact_rect) && sample.interact_rect.height() >= 36.);
        }
    }
}

#[test]
fn sketch_tracks_lock_the_first_axis_and_cancel_a_finger_adjustment() {
    let mut d = tablet(Mode::Sketch);
    d.brush_mut().size = 22.;
    sketch_panel(&mut d, 0, false);
    let line = sketch_row(&d, "笔尖大小").unwrap();
    let start = pos2(line.center().x, line.bottom() - 16.);
    let before = d.brushes.clone();
    send(&mut d, start, Phase::Down);
    settle(&mut d);
    assert!(d.shell.adjust.slide.is_some());
    assert_eq!(d.brushes, before);
    send(&mut d, start + vec2(2., -9.), Phase::Move);
    send(&mut d, start + vec2(35., -19.), Phase::Move);
    settle(&mut d);
    assert_eq!(d.brushes, before);
    send(&mut d, start + vec2(43., -19.), Phase::Up);
    settle(&mut d);
    assert!(d.shell.adjust.slide.is_none());
    assert_eq!(d.brushes, before);
    send(&mut d, start, Phase::Down);
    send(&mut d, start + vec2(8., -1.), Phase::Move);
    send(&mut d, start + vec2(26., -31.), Phase::Move);
    settle(&mut d);
    assert!(d.brush().size > 22.);
    send(&mut d, start, Phase::Cancel);
    settle(&mut d);
    assert!(d.shell.adjust.slide.is_none());
    assert_eq!(d.brushes, before);
    tap(&mut d, start);
    // The diameter curve uses t³, including on a single quick tap.
    assert!((d.brush().size - 151.).abs() <= 1.);
    assert!(!d.editor.can_undo());
}

#[test]
fn a_second_touch_on_the_rail_cannot_steal_a_live_size_slider() {
    let mut d=tablet(Mode::Sketch);
    d.sketch_strip_example(false);
    settle(&mut d);
    let n=d.editor.doc().layers.len();
    let layer=d.editor.doc().active;
    let plus=d.sketch_strip_bounds(d.context.screen_rect()).min+vec2(21.,22.);
    sketch_panel(&mut d,0,false);
    let line=sketch_row(&d,"笔尖大小").unwrap();
    let at=pos2(line.center().x,line.bottom()-16.);
    let to=at+vec2(34.,0.);
    send(&mut d,at,Phase::Down);
    settle(&mut d);
    send(&mut d,to,Phase::Move);
    settle(&mut d);
    let before=d.brush().size;
    assert!(d.shell.adjust.slide.is_some());
    for phase in [Phase::Down,Phase::Move,Phase::Up] {
        d.pointer(Pointer {
            phase,source:Source::Finger,id:99,pressure:0.62,x:plus.x*d.ppp,y:plus.y*d.ppp,
            tilt_x:0.,tilt_y:0.,azimuth:0.,buttons:u32::from(phase!=Phase::Up),time_us:(d.now*1e6) as u64,
        });
        settle(&mut d);
        assert!(d.shell.adjust.slide.is_some()&&d.shell.adjust.modal());
        assert_eq!(d.brush().size,before);
    }
    send(&mut d,at,Phase::Up);
    settle(&mut d);
    assert!(d.shell.adjust.slide.is_none()&&d.brush().size<before);
    assert_eq!(d.editor.doc().layers.len(),n);
    assert_eq!(d.editor.doc().active,layer);
}

#[test]
fn opening_a_sketch_slider_preserves_a_tip_larger_than_the_quick_range() {
    let mut d = tablet(Mode::Sketch);
    d.brush_mut().size = 1729.;
    let original = d.brushes.clone();
    sketch_panel(&mut d, 0, false);
    assert_eq!(d.brushes, original);
}

#[test]
fn sketch_sheet_hands_a_single_tap_to_the_adjacent_dial_tool_and_colour() {
    let mut d = tablet(Mode::Sketch);
    let brushes = d.brushes.clone();
    let revision = d.editor.revision();
    sketch_panel(&mut d, 0, false);
    let power = d.shell.adjust.hits[1].unwrap().area.center();
    tap(&mut d, power);
    assert_eq!(d.shell.adjust.edit.map(|b| b.kind), Some(Power));
    let toolbar = d.shell.hot.unwrap().toolbar;
    let eraser = pos2(toolbar.left() + 5. + 2.5 * (toolbar.width() - 10.) / 6.,
        toolbar.center().y);
    tap(&mut d, eraser);
    assert_eq!(d.tool, Tool::Eraser);
    assert!(!d.shell.adjust.modal() && !d.brush_open);
    sketch_panel(&mut d, 0, false);
    let colour = d.shell.hot.unwrap().button.center();
    tap(&mut d, colour);
    assert!(d.shell.palette && !d.shell.adjust.modal());
    assert_eq!(d.editor.revision(), revision);
    assert_eq!(d.brushes, brushes);
    assert!(!d.editor.drawing() && d.input.contact.is_none());
}

#[test]
fn sketch_smudge_mixes_only_the_smudge_slot_and_outside_tap_does_not_draw() {
    let mut d = tablet(Mode::Sketch);
    d.select_tool(Tool::Smudge);
    let before = d.brush().sample_lower;
    let ink = d.brushes[slot(Tool::Brush)].clone();
    let window = sketch_panel(&mut d, 1, false);
    let hit = d.context.read_response(Id::new(("smudge-mixture", "采样可见下层"))).unwrap();
    assert!(window.contains_rect(hit.interact_rect));
    assert!(hit.interact_rect.height() >= 36.);
    tap(&mut d, hit.interact_rect.center());
    assert_ne!(d.brush().sample_lower, before);
    assert_eq!(d.brushes[slot(Tool::Brush)], ink);
    tap(&mut d, pos2(342., 614.));
    assert!(!d.shell.adjust.modal());
    assert!(!d.editor.drawing() && !d.editor.can_undo());
}

#[test]
fn a_hardware_keypad_can_replace_the_number_without_a_second_tap_or_duplicate_text() {
    let key = |d: &mut Desk, key: Key, text: &str| {
        for pressed in [true, false] {
            d.event(crate::Event::Ui(egui::Event::Key {
                key, physical_key: Some(key), pressed, repeat: false, modifiers: egui::Modifiers::NONE,
            }));
            if pressed && !text.is_empty() {
                d.event(crate::Event::Ui(egui::Event::Text(text.to_owned())));
            }
        }
    };
    let mut d = tablet(Mode::Tablet);
    assert!(d.run_command(274));
    let brushes = d.brushes.clone();
    let initial = d.paths.shape_rail(true);
    d.shell.adjust.edit = Binding::for_desk(&d, Size);
    d.shell.adjust.number = Some(decimal(initial));
    d.shell.adjust.fresh = true;
    settle(&mut d);
    assert!(!d.ime.active());
    key(&mut d, Key::Num1, "1");
    key(&mut d, Key::Num7, "7");
    key(&mut d, Key::Comma, ",");
    key(&mut d, Key::Num6, "6");
    settle(&mut d);
    assert_eq!(d.shell.adjust.number.as_deref(), Some("17.6"));
    assert_eq!(d.paths.shape_rail(true), initial);
    key(&mut d, Key::Backspace, "");
    key(&mut d, Key::Num4, "4");
    key(&mut d, Key::Enter, "");
    settle(&mut d);
    assert!(!d.shell.adjust.modal());
    assert_eq!(d.paths.shape_rail(true), 17.4);
    assert_eq!(d.brushes, brushes);
    assert!(!d.editor.drawing() && !d.editor.can_undo());
}

#[test]
fn the_smallest_outline_is_visible_and_drags_by_tenths_without_shift() {
    for layout in [Mode::Float, Mode::Sketch] {
        let mut d = tablet(layout);
        assert!(d.run_command(274));
        d.paths.set_shape_rail(true, 0.1);
        settle(&mut d);
        let target = d.shell.adjust.hits[0].unwrap();
        let start = target.area.center();
        let stop = start + vec2(16., 0.);
        assert_eq!(target.kind.rail_text(target.kind.get(&d)), "0.1");
        assert_eq!(target.kind.quantize(19.63, false), 19.6);
        assert_eq!(target.kind.quantize(21.63, false), 22.);
        assert_eq!(target.kind.quantize(21.63, true), 21.6);
        send(&mut d, start, Phase::Down);
        assert!(d.shell.adjust.dragging());
        send(&mut d, stop, Phase::Move);
        assert_eq!(target.kind.get(&d), 0.2);
        assert_eq!(d.paths.shape_rail(true), 0.1);
        send(&mut d, stop, Phase::Up);
        assert_eq!(d.paths.shape_rail(true), 0.2);
        assert!(!d.editor.can_undo());
    }
}

#[test]
fn fine_drag_uses_whole_repair_pixels_and_keeps_fractional_ink_controls() {
    let mut d = tablet(Mode::Float);
    assert!(!Binding::for_desk(&d, Size).unwrap().whole_step());
    assert!(d.run_command(279));
    settle(&mut d);
    let target = d.shell.adjust.hits[0].unwrap();
    target.kind.set(&mut d, 48.);
    let p = target.area.center();
    d.raw.modifiers.shift = true;
    send(&mut d, p, Phase::Down);
    send(&mut d, p + vec2(18., 0.), Phase::Up);
    assert_eq!(target.kind.get(&d), 52.);
    assert!(Binding::for_desk(&d, Power).unwrap().whole_step());
    assert!(d.run_command(275));
    assert!(!Binding::for_desk(&d, Power).unwrap().whole_step());
}

#[test]
fn patch_rail_and_numbers_change_only_the_patch_opacity() {
    let mut d = tablet(Mode::Tablet);
    let brushes = d.brushes.clone();
    let revision = d.editor.revision();
    let before = d.editor.doc().active_layer().opacity;
    let paired_height = d.shell.adjust.hits[1].unwrap().area.height();
    assert!(d.run_command(281));
    settle(&mut d);
    assert!(d.shell.adjust.hits[0].is_none());
    let r = d.shell.adjust.hits[1].unwrap().area;
    assert!(r.height() >= paired_height * 2.);
    let p = egui::pos2(r.center().x, r.bottom() - 13. - (r.height() - 26.) * 0.38);
    send(&mut d, p, Phase::Down);
    assert!(d.shell.adjust.dragging());
    send(&mut d, p, Phase::Up);
    assert_eq!(power(&d), 38.);
    assert!(d.shortcut_key("Digit6", true, false, egui::Modifiers::default()));
    assert_eq!(power(&d), 60.);
    assert!(d.shortcut_key("Digit2", true, false, egui::Modifiers::default()));
    assert_eq!(power(&d), 62.);
    assert!(d.adjust_special_amount(0, false));
    assert_eq!(power(&d), 0.);
    for id in 306..=309 { assert!(d.run_command(id)); }
    assert!(d.adjust_special_wheel(-48.));
    assert_eq!(d.brushes, brushes);
    assert_eq!(d.editor.doc().active_layer().opacity, before);
    assert_eq!(d.editor.revision(), revision);
}

#[test]
fn selection_pens_and_repairs_have_separate_dials_and_cancel_targets() {
    let mut d = tablet(Mode::Float);
    let brushes = d.brushes.clone();
    for code in [279, 280, 335, 336, 275, 277, 278, 283, 344, 345, 346] {
        assert!(d.run_command(code));
        settle(&mut d);
        assert_eq!(d.tool_id(), code);
        let s = d.shell.adjust.hits[0].unwrap().kind;
        let old = s.get(&d);
        assert!(d.run_command(307));
        assert!(s.get(&d) > old, "missing diameter {code}");
        let area = d.shell.adjust.hits[1].unwrap().area;
        let value = power(&d);
        let start = area.center();
        let stop = start - vec2(48., 0.);
        send(&mut d, start, Phase::Down);
        assert!(d.shell.adjust.dragging(), "unreachable {code}");
        send(&mut d, stop, Phase::Move);
        assert!(power(&d) < value, "ignored {code}");
        send(&mut d, stop, Phase::Cancel);
        assert!((power(&d) - value).abs() < 0.001, "cancelled {code}");
        assert!(d.adjust_special_amount(43, false));
        assert!((power(&d) - 43.).abs() < 0.001);
        assert_eq!(d.brushes, brushes);
    }
}

#[test]
fn stale_dials_and_number_pads_cannot_edit_the_next_tool() {
    let mut d = tablet(Mode::Float);
    assert!(d.run_command(281));
    settle(&mut d);
    let p = d.shell.adjust.hits[1].unwrap().area.center();
    send(&mut d, p, Phase::Down);
    send(&mut d, p, Phase::Up);
    assert!(d.shell.adjust.modal());
    d.select_tool(Tool::Brush);
    settle(&mut d);
    assert!(!d.shell.adjust.modal());
    let b = d.brush().clone();
    assert!(d.run_command(279));
    settle(&mut d);
    let p = d.shell.adjust.hits[1].unwrap().area.center();
    send(&mut d, p, Phase::Down);
    assert!(d.shell.adjust.dragging());
    d.select_tool(Tool::Brush);
    send(&mut d, p - vec2(90., 0.), Phase::Up);
    assert!(!d.shell.adjust.dragging());
    assert_eq!(d.brush(), &b);

    // A layout change and a return to the old tool cannot resurrect a
    // gesture after a move from the old contact was already rejected.
    assert!(d.run_command(279));
    settle(&mut d);
    let initial = power(&d);
    let p = d.shell.adjust.hits[1].unwrap().area.center();
    send(&mut d, p, Phase::Down);
    send(&mut d, p - vec2(35., 0.), Phase::Move);
    assert!(power(&d) < initial);
    d.choose_layout(Mode::Tablet);
    send(&mut d, p - vec2(45., 0.), Phase::Move);
    assert!(d.shell.adjust.dragging());
    d.choose_layout(Mode::Float);
    send(&mut d, p - vec2(95., 0.), Phase::Up);
    assert!(!d.shell.adjust.dragging());
    assert_eq!(power(&d), initial);
    assert_eq!(d.brush(), &b);
}

#[test]
fn quick_tool_ranges_follow_the_active_tool_and_honor_precise_shape_widths() {
    let mut d = tablet(Mode::Tablet);
    let original = d.brushes.clone();
    for (code, cap) in [(275, 500.), (279, 1200.), (333, 800.), (335, 800.),
                        (336, 800.), (274, 360.), (332, 256.)] {
        assert!(d.run_command(code));
        let size = Binding::for_desk(&d, Size).unwrap();
        assert!((size.value(1., true) - cap).abs() < 0.001, "range for {code}");
        if code == 333 {
            assert!(d.adjust_special_amount(36, false));
            assert!((power(&d) - 36.).abs() < 0.001);
        }
        if code == 274 {
            size.set(&mut d, 711.7);
            let width = Binding::for_desk(&d, Size).unwrap();
            assert!((width.get(&d) - 711.7).abs() < 0.001);
            assert!((width.value(1., true) - 712.).abs() < 0.001);
        }
    }
    d.selections.set_magnetic_width(255.);
    assert!(d.run_command(307));
    assert!(d.run_command(307));
    assert_eq!(d.selections.magnetic_width(), 256.);
    assert!(d.run_command(306));
    assert_eq!(d.selections.magnetic_width(), 255.);
    assert_eq!(d.brushes, original);
}

#[test]
fn shape_width_arms_the_outline_only_on_release_and_bucket_keeps_its_own_alpha() {
    let mut d = tablet(Mode::Tablet);
    let brushes = d.brushes.clone();
    assert!(d.run_command(274));
    settle(&mut d);
    let before = d.paths.preferences().clone();
    let size = d.shell.adjust.hits[0].unwrap().area.center();
    let before_size = d.paths.shape_rail(true);
    for end in [Phase::Cancel, Phase::Up] {
        send(&mut d, size, Phase::Down);
        assert!(d.shell.adjust.dragging());
        assert_eq!(d.paths.preferences(), &before);
        send(&mut d, size, end);
        if end == Phase::Cancel { assert_eq!(d.paths.preferences(), &before); }
    }
    assert!(d.paths.shape_rail(true) > before_size);
    assert_eq!(serde_json::to_value(d.paths.preferences()).unwrap()["stroke"], true);
    assert!(d.adjust_special_amount(21, false));
    assert!((d.paths.shape_rail(false) - 21.).abs() < 0.001);
    assert!(d.run_command(269));
    settle(&mut d);
    let size = Binding::for_desk(&d, Size).unwrap();
    size.set(&mut d, 37.6);
    assert_eq!(d.bucket.settings.options.diameter, 38);
    assert!(d.adjust_special_amount(48, false));
    assert_eq!(d.bucket.settings.options.opacity, 31457);
    assert_eq!(d.brushes, brushes);
    assert!(!d.editor.can_undo());
}

#[test]
fn gradient_digits_after_undo_or_layer_change_do_not_leak_to_new_fills() {
    use mousedraw_canvas::{Document, Editor, Depth, Layer};
    use mousedraw_fill as fill;
    let mut d = tablet(Mode::Tablet);
    let mut doc = Document::new(96, 64, Depth::Sixteen).unwrap();
    let first = doc.active;
    let second = doc.next_id();
    let spec = fill::Spec::new(doc.dimensions(), fill::Ramp::default());
    fill::save(doc.active_mut(), &spec).unwrap();
    doc.active_mut().opacity = 42119;
    let mut next = Layer::empty(second, "渐变 B");
    fill::save(&mut next, &spec).unwrap();
    next.opacity = 12003;
    doc.layers.push(next);
    d.editor = Editor::new(doc);
    d.gradient.settings.layer = true;
    d.gradient.settings.opacity = 51767;
    assert!(d.run_command(270));
    // No intervening presentation, tick or handle rebuild in this batch.
    assert!(d.adjust_special_amount(20, false));
    assert_eq!(d.editor.doc().active_layer().opacity, 13107);
    assert!(d.editor.undo());
    assert_eq!(d.editor.doc().active_layer().opacity, 42119);
    assert!(d.adjust_special_amount(60, false));
    assert_eq!(d.editor.doc().active_layer().opacity, 39321);
    let prior = Binding::for_desk(&d, Power).unwrap();
    assert!(d.editor.activate(second));
    prior.set(&mut d, 80.);
    assert_eq!(d.editor.doc().active_layer().opacity, 12003);
    let stale = Binding::for_desk(&d, Power).unwrap();
    stale.set(&mut d, 80.);
    assert!(d.adjust_special_amount(40, false));
    assert_eq!(d.editor.doc().active_layer().opacity, 26214);
    assert_eq!(d.gradient.settings.opacity, 51767);
    assert!(d.editor.activate(first));
    assert_eq!(d.editor.doc().active_layer().opacity, 39321);
}

#[test]
fn a_gradient_layer_uses_a_provisional_opacity_and_one_history_entry() {
    use mousedraw_canvas::{Document, Editor, Depth};
    use mousedraw_fill as fill;
    let mut d = tablet(Mode::Tablet);
    let mut doc = Document::new(96, 64, Depth::Sixteen).unwrap();
    let spec = fill::Spec::new(doc.dimensions(), fill::Ramp::default());
    fill::save(doc.active_mut(), &spec).unwrap();
    doc.active_mut().opacity = 42119;
    let before = doc.active_layer().metadata.clone();
    d.editor = Editor::new(doc);
    d.view = crate::View::new([96, 64]);
    d.gradient.settings.layer = true;
    d.gradient.settings.opacity = 51767;
    assert!(d.run_command(270));
    settle(&mut d);
    assert!(d.gradient_rail_target().is_some());
    assert!(d.shell.adjust.hits[0].is_none());
    let r = d.shell.adjust.hits[1].unwrap().area;
    for end in [Phase::Cancel, Phase::Up] {
        send(&mut d, r.center(), Phase::Down);
        assert!(d.shell.adjust.dragging());
        for i in 1..=5 {
            send(&mut d, r.center() - vec2(0., i as f32 * 2.), Phase::Move);
        }
        d.tick_gradient();
        assert!(d.shell.adjust.gradient_preview(&d).is_some());
        assert_eq!(d.editor.doc().active_layer().opacity, 42119);
        assert!(!d.editor.can_undo());
        send(&mut d, r.center(), end);
        settle(&mut d);
        assert!(d.shell.adjust.gradient_preview(&d).is_none());
        if end == Phase::Cancel {
            assert_eq!(d.editor.doc().active_layer().opacity, 42119);
            assert!(!d.editor.can_undo());
        }
    }
    assert_eq!(d.editor.doc().active_layer().opacity, 32768);
    assert_eq!(d.gradient.settings.opacity, 51767);
    assert_eq!(d.editor.doc().active_layer().metadata, before);
    assert!(d.editor.undo());
    assert_eq!(d.editor.doc().active_layer().opacity, 42119);
    assert!(!d.editor.can_undo());
    d.editor.edit("锁定", |d| { d.active_mut().lock_pixels = true; Ok(()) }).unwrap();
    settle(&mut d);
    let revision = d.editor.revision();
    assert!(d.adjust_special_amount(44, false));
    assert_eq!(d.editor.revision(), revision);
    assert_eq!(d.editor.doc().active_layer().opacity, 42119);
    d.gradient.settings.layer = false;
    assert!(d.adjust_special_amount(44, false));
    assert_eq!(d.gradient.settings.opacity, 28835);
    assert_eq!(d.editor.revision(), revision);
}
