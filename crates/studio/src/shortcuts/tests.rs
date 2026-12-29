use super::*;
use catalog::{COUNT, SEARCH, canonical, chord, valid_chord};
use config::{Profile, Wheel};
use egui::{Modifiers, pos2, vec2};
use mousedraw_canvas::Tool;
use std::{collections::BTreeSet, time::Instant};

fn desk() -> Desk {
    let mut d = Desk::new(PathBuf::new(), false, None);
    d.size = [1280, 800];
    d
}

#[test]
fn public_table_and_json_identifiers_roundtrip_both_profiles() {
    assert_eq!(CATALOG.len(), COUNT as usize);
    let mut names = BTreeSet::new();
    let mut keys = Bindings::default();
    for c in CATALOG.iter() {
        assert!(names.insert(c.name));
        assert_eq!(get(c.code).unwrap().id, c.id);
        for key in c.defaults.iter().flatten() {
            assert!(valid_chord(key), "{}    {key}", c.id);
        }
    }
    for (profile, count) in [(Profile::Ps, 237), (Profile::Csp, 171)] {
        keys.profile = profile;
        let index = keys.index().unwrap();
        assert_eq!(index.len(), count);
        assert!(!index.contains_key(SEARCH));
        assert_eq!(
            index["Ctrl+Y"],
            if profile == Profile::Ps { 399 } else { 27 }
        );
        assert_eq!(
            index["Ctrl+R"],
            if profile == Profile::Ps { 217 } else { 230 }
        );
        assert_eq!(
            index["Ctrl+1"],
            if profile == Profile::Ps { 210 } else { 231 }
        );
        assert_eq!(Bindings::from_json(&keys.to_json().unwrap()).unwrap(), keys);
    }
}

#[test]
fn reassignment_is_explicit_and_restoration_reclaims_only_the_defaults() {
    let mut keys = Bindings::default();
    let eraser = get(260).unwrap();
    let brush = get(259).unwrap();
    keys.assign(eraser, "F24").unwrap();
    keys.assign(eraser, "B").unwrap();
    assert_eq!(keys.owner("B").unwrap().code, 260);
    assert_eq!(keys.keys(eraser), &["B", "F24", "E"]);
    assert!(keys.keys(brush).is_empty());
    keys.profile = Profile::Csp;
    assert_eq!(keys.owner("B").unwrap().code, 259);
    assert!(keys.owner("F24").is_none());
    keys.profile = Profile::Ps;
    keys.restore(brush);
    assert_eq!(keys.keys(eraser), &["F24", "E"]);
    keys.remove(eraser, "E");
    assert_eq!(Bindings::from_json(&keys.to_json().unwrap()).unwrap(), keys);
    keys.reset();
    assert_eq!(keys, Bindings::default());
}

#[test]
fn reject_overflow_before_removing_the_existing_owner() {
    let mut keys = Bindings::default();
    let c = get(1).unwrap();
    for i in 12..19 {
        keys.assign(c, &format!("F{i}")).unwrap();
    }
    assert_eq!(keys.keys(c).len(), 8);
    let original = keys.clone();
    assert!(keys.assign(c, "B").is_err());
    assert_eq!(keys, original);
    assert!(keys.assign(c, "Space").is_err());
    keys.assign(c, "F12").unwrap();
    assert_eq!(keys.keys(c)[0], "F12");
}

#[test]
fn older_export_overrides_and_delete_upgrade_do_not_lose_the_second_binding() {
    let source =
        br#"{"profile":"ps","ps":{"exportWeb":["F12"],"tool.pick":["Delete","F23"]},"csp":{}}"#;
    let mut keys = Bindings::from_json(source).unwrap();
    assert!(keys.keys(get(117).unwrap()).is_empty());
    assert_eq!(keys.keys(get(9).unwrap()), &["Ctrl+Alt+Shift+W", "F12"]);
    assert_eq!(keys.index().unwrap()["Delete"], 261);
    keys.extras.wheel[1] = Wheel::Size;
    keys.pin(259).unwrap();
    assert_eq!(Bindings::from_json(&keys.to_json().unwrap()).unwrap(), keys);
}

#[test]
fn reject_conflicts_in_inactive_scheme_duplicate_ids_reserved_and_oversized_data() {
    for source in [
        r#"{"profile":"ps","ps":{},"csp":{"save":["B"]}}"#,
        r#"{"profile":"ps","ps":{"save":["F10"],"save":["F11"]},"csp":{}}"#,
        r#"{"profile":"ps","ps":{"save":[],"C006":[]},"csp":{}}"#,
        r#"{"profile":"ps","ps":{"missing":[]},"csp":{}}"#,
        r#"{"profile":"ps","ps":{"tool.brush":["Escape"]},"csp":{}}"#,
        r#"{"profile":"ps","ps":{},"csp":{},"shortcuts":{"pins":[1,1]}}"#,
        r#"{"profile":"other","ps":{},"csp":{}}"#,
    ] {
        assert!(Bindings::from_json(source.as_bytes()).is_err(), "{source}");
    }
    assert!(Bindings::from_json(&vec![0; 256 * 1024 + 1]).is_err());
}

#[test]
fn canonical_keys_keep_physical_punctuation_and_number_pad_independent() {
    for (raw, expected) in [
        ("KeyZ", "Z"),
        ("Num1", "1"),
        ("Digit7", "7"),
        ("Numpad7", "Numpad7"),
        ("BracketRight", "]"),
        ("OpenBracket", "["),
        ("Equal", "="),
        ("Backquote", "~"),
        ("Quote", "'"),
        ("NumpadEnter", "NumpadEnter"),
        ("CapsLock", "CapsLock"),
    ] {
        assert_eq!(canonical(raw), expected);
        assert!(valid_chord(expected));
    }
    for key in [
        "",
        "Ctrl+",
        "Alt+Ctrl+B",
        "Space",
        "F0",
        "F01",
        "F25",
        "Shift+Escape",
        "Ctrl+Ctrl+B",
        "键信息",
    ] {
        assert!(!valid_chord(key));
    }
    let mods = Modifiers {
        ctrl: true,
        command: true,
        alt: true,
        shift: true,
        ..Default::default()
    };
    assert_eq!(chord("K", mods), "Ctrl+Alt+Shift+K");
}

#[test]
fn percentage_timing_uses_700ms_and_shift_has_an_independent_target() {
    let mut d = desk();
    let start = Instant::now();
    let press = |d: &mut Desk, ms: u64, k: &str, shift: bool| {
        assert!(d.shortcut_at(
            k,
            true,
            false,
            Modifiers {
                shift,
                ..Default::default()
            },
            start + Duration::from_millis(ms)
        ));
    };
    press(&mut d, 0, "Digit3", false);
    assert_eq!(d.brush().opacity, 0.3);
    press(&mut d, 700, "Numpad5", false);
    assert_eq!(d.brush().opacity, 0.35);
    press(&mut d, 701, "Digit0", false);
    assert_eq!(d.brush().opacity, 1.);
    press(&mut d, 702, "Digit0", false);
    assert_eq!(d.brush().opacity, 0.);
    press(&mut d, 703, "Digit4", false);
    press(&mut d, 1404, "Digit9", false);
    assert_eq!(d.brush().opacity, 0.9);
    press(&mut d, 1405, "Digit7", true);
    assert_eq!(d.brush().flow, 0.7);
    d.select_tool(Tool::Smudge);
    press(&mut d, 1410, "Digit2", false);
    assert_eq!(d.brush().smudge_strength, 0.2);
}

#[test]
fn temporary_threshold_short_stroke_and_release_during_drag() {
    let mut d = desk();
    let start = Instant::now();
    let at = |d: &mut Desk, ms: u64, key: &str, pressed: bool| {
        assert!(d.shortcut_at(
            key,
            pressed,
            false,
            Modifiers::default(),
            start + Duration::from_millis(ms)
        ));
    };
    at(&mut d, 0, "KeyE", true);
    at(&mut d, 389, "KeyE", false);
    assert_eq!(d.tool, Tool::Eraser);
    at(&mut d, 400, "KeyB", true);
    assert_eq!(d.tool, Tool::Brush);
    at(&mut d, 790, "KeyB", false);
    assert_eq!(d.tool, Tool::Eraser);
    at(&mut d, 800, "KeyB", true);
    d.seed += 1;
    at(&mut d, 850, "KeyB", false);
    assert_eq!(d.tool, Tool::Eraser);
    at(&mut d, 910, "KeyB", true);
    d.input.contact = Some((crate::Source::Pen, 8));
    at(&mut d, 990, "KeyB", false);
    assert_eq!(d.tool, Tool::Brush);
    d.input.contact = None;
    d.settle_temporary_tool();
    assert_eq!(d.tool, Tool::Eraser);
    at(&mut d, 1100, "KeyB", true);
    d.release_shortcuts();
    assert_eq!(d.tool, Tool::Eraser);
}

#[test]
fn unbinding_a_default_blocks_legacy_fallback_and_draft_cancel_preserves_live_keys() {
    let mut d = desk();
    d.shortcuts.settings();
    let e = d.shortcuts.draft.as_mut().unwrap();
    e.keys.assign(get(260).unwrap(), "B").unwrap();
    e.record = Some(Recording::new(260, false));
    assert!(d.shortcut_key(
        "KeyS",
        true,
        false,
        Modifiers {
            ctrl: true,
            ..Default::default()
        }
    ));
    assert_eq!(
        d.shortcuts
            .draft
            .as_ref()
            .unwrap()
            .record
            .as_ref()
            .unwrap()
            .captured,
        "Ctrl+S"
    );
    assert!(d.shortcut_back());
    assert!(d.shortcuts.modal());
    assert!(d.shortcut_back());
    assert_eq!(d.shortcuts.label(259), "B");
    d.shortcuts.active.remove(get(260).unwrap(), "E");
    d.shortcuts.index = d.shortcuts.active.index().unwrap();
    assert!(d.shortcut_key("KeyE", true, false, Modifiers::default()));
    assert_eq!(d.tool, Tool::Brush);
}

#[test]
fn wheel_does_not_move_the_pixel_under_the_cursor_or_rotate_on_zero_vertical_delta() {
    let mut d = desk();
    d.view
        .layout(egui::Rect::from_min_size(Pos2::ZERO, vec2(900., 700.)));
    let at = pos2(275., 320.);
    let p = d.view.document(at);
    let zoom = d.view.zoom;
    assert!(d.shortcut_wheel(at, 0., 36.));
    assert!(d.view.zoom > zoom);
    assert!(d.view.document(at).distance(p) < 0.002);
    d.raw.modifiers.alt = true;
    assert!(d.shortcut_wheel(at, 24., 0.));
    assert!(d.view.radians.abs() < 1e-5);
    assert!(d.shortcut_wheel(at, 0., 36.));
    assert!((d.view.radians.to_degrees() + 5.).abs() < 0.001);
    assert!(d.view.document(at).distance(p) < 0.002);
    d.shortcuts.settings();
    assert!(!d.shortcut_wheel(at, 0., 36.));
}

#[test]
fn keyboard_panels_render_on_compact_and_desktop_screens() {
    let mut d = desk();
    let available: Vec<_> = CATALOG.iter().collect();
    for size in [vec2(360., 600.), vec2(640., 350.), vec2(1280., 800.)] {
        d.shortcuts.touch = size.x < 800.;
        d.shortcuts.settings();
        let ctx = d.context.clone();
        for step in 0..8 {
            match step {
                1 => d.shortcuts.draft.as_mut().unwrap().record = Some(Recording::new(6, true)),
                2 => {
                    let e = d.shortcuts.draft.as_mut().unwrap();
                    e.record = None;
                    e.tab = Tab::Toolbar;
                }
                3 => d.shortcuts.draft.as_mut().unwrap().tab = Tab::Wheel,
                4 => d.shortcuts.manual(),
                5 => d.shortcuts.quick(pos2(18., 60.)),
                6 => d.shortcuts.search(),
                7 => {
                    d.shortcuts.filter.text = "Ctrl + S".into();
                    d.shortcuts.filter.delta = 1;
                }
                _ => {}
            }
            let raw = egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(Pos2::ZERO, size)),
                ..Default::default()
            };
            let frame = ctx.run(raw, |ctx| {
                let _ = d.shortcuts.show(ctx, &available);
            });
            assert!(!frame.shapes.is_empty());
        }
    }
}
