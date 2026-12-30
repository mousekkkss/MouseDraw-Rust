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
fn patch_rail_and_numbers_change_only_the_patch_opacity() {
    let mut d = tablet(Mode::Tablet);
    let brushes = d.brushes.clone();
    let revision = d.editor.revision();
    let before = d.editor.doc().active_layer().opacity;
    assert!(d.run_command(281));
    settle(&mut d);
    assert!(d.shell.adjust.hits[0].is_none());
    let r = d.shell.adjust.hits[1].unwrap().area;
    let p = egui::pos2(r.center().x, r.bottom() - 13. - (r.height() - 26.) * 0.38);
    send(&mut d, p, Phase::Down);
    assert!(d.shell.adjust.dragging());
    send(&mut d, p, Phase::Up);
    assert_eq!(power(&d), 38.);
    assert!(d.shortcut_key("Digit6", true, false, egui::Modifiers::default()));
    assert_eq!(power(&d), 60.);
    assert!(d.shortcut_key("Digit2", true, false, egui::Modifiers::default()));
    assert_eq!(power(&d), 62.);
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
}
