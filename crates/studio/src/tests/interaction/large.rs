use super::*;
use mousedraw_canvas::{Layer, MAX_LAYERS, effect};

fn large_board(mode: Mode) -> Desk {
    let mut d = board(mode);
    let mut doc = d.editor.doc().clone();
    for idx in 2..=MAX_LAYERS {
        let mut l = Layer::empty(idx as u64, format!("图层 {idx}"));
        if idx % 4 == 0 {
            let (x, y) = ((idx * 263 % 3750) as u32, (idx * 71 % 2112) as u32);
            for row in y..y+8 {
                l.pixels.row_mut(x, row, doc.width)[0] = [41115, 514, 36016, 45000];
            }
        }
        doc.layers.push(l);
    }
    for (slot, l) in doc.layers.iter_mut().enumerate() {
        let descriptor = serde_json::json!({
            "unknown": {"id":slot,"notes":"旧版预设".repeat(24)},
            "opacity":1.0, "visible":true, "maskFeather":0.0,
            "vector":null,"gradient":null,"smart":false,"filterBase":null
        });
        l.metadata.insert(effect::OLD_ROW.into(), descriptor.to_string().into());
    }
    doc.active = MAX_LAYERS as u64;
    doc.validate().unwrap();
    d.editor = Editor::new(doc);
    if mode == Mode::Sketch {
        d.shell.layer_strip = true;
        d.panel = false;
    } else {
        d.panel = true;
        d.shell.options.pad_layer_strip = mode != Mode::Desktop;
    }
    for _ in 0..8 { frame(&mut d, 1./120., |_| {}); }
    d
}

fn large_views(runs: &mut Vec<Run>, n: usize, mode: Mode) {
    let mut d = large_board(mode);
    let hz = if d.android { 120 } else { 144 };
    let rev = d.editor.revision();
    let center = d.view.rect.center();
    runs.push(run(&mut d, hz, "legacy-512-hover", n, |d, i| {
        let t = i as f32 * 0.08;
        emit(d, Source::Pen, center + vec2(280.*t.cos(), 107.*t.sin()), Phase::Hover, 0);
    }));
    runs.push(run(&mut d, hz, "legacy-512-switch", n, |d, i| {
        let id = (MAX_LAYERS - ((i+1)*73 % MAX_LAYERS)) as u64;
        d.activate_panel_layer(id, true);
        assert_eq!(d.editor.doc().active, id);
    }));
    assert_eq!(d.editor.revision(), rev);
    assert!(!d.editor.can_undo() && !d.editor.drawing() && !d.paint.busy());
}

fn options(n: usize) -> Run {
    let mut d = board(Mode::Desktop);
    d.size = [910, 755];
    for _ in 0..8 { frame(&mut d, 1./144., |_| {}); }
    let key = egui::Id::new("desktop-pen-mode");
    let initial = d.context.read_response(key).unwrap().rect;
    let old = d.brush().clone();
    let zoom = d.view.zoom;
    let mut last = false;
    let frames = run(&mut d, 144, "desktop-tool-scroll", n, |d, i| {
        let strip = d.context.read_response(key).unwrap();
        last |= strip.interact_rect.width() >= 78.;
        d.event(Event::Scroll {
            x: 21. * d.ppp, y: initial.center().y * d.ppp, dx: 0.,
            dy: if i % 48 < 24 { -86. } else { 86. },
        });
    });
    assert!(last && initial.right() > 910.);
    assert_eq!(d.view.zoom, zoom);
    assert_eq!(&old, d.brush());
    assert!(!d.editor.can_undo());
    frames
}

fn smudge_panel(mode: Mode, n: usize) -> Run {
    let mut d = board(mode);
    d.select_tool(Tool::Smudge);
    d.brush_mut().sample_lower = false;
    let rev = d.editor.revision();
    let mut changed = 0;
    let hz = if d.android { 120 } else { 144 };
    let source = if d.android { Source::Pen } else { Source::Mouse };
    let mut target = Pos2::ZERO;
    let frames = run(&mut d, hz, "smudge-popup", n, |d, i| {
        let step = i % 24;
        if step == 11 {
            assert!(d.brush().sample_lower, "{mode:?} sample toggle");
            changed += 1;
        }
        if step == 17 { assert!(!d.brush().sample_lower, "{mode:?} reset"); }
        if step % 6 == 0 {
            let command = ["涂抹混合", "采样可见下层", "重置混合", "关闭混合"][step/6];
            let id = egui::Id::new(("smudge-mixture", command));
            target = d.context.read_response(id)
                .unwrap_or_else(|| panic!("missing {command} at {i} in {mode:?}")).interact_rect.center();
            emit(d, source, target, Phase::Down, 0);
        } else if step % 6 == 1 {
            emit(d, source, target, Phase::Up, 0);
        }
    });
    assert_eq!(changed, n/24);
    assert_eq!(d.editor.revision(), rev);
    assert!(!d.context.memory(|m| m.any_popup_open()));
    assert!(!d.editor.drawing() && !d.paint.busy());
    frames
}

pub(super) fn workbench(runs: &mut Vec<Run>, n: usize) {
    for mode in Mode::ALL {
        large_views(runs, n, mode);
        if mode != Mode::Sketch { runs.push(smudge_panel(mode, n)); }
    }
    runs.push(options(n));
}

#[test]
fn scheduled_actions_reach_real_controls_and_do_not_mark_the_canvas_dirty() {
    let mut runs = Vec::new();
    workbench(&mut runs, 48);
    assert_eq!(runs.len(), 12);
}
