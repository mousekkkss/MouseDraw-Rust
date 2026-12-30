//! Isolated, opt-in runner checks. Each command sees a new desk and a
//! generated document. Never service OS requests or submit remote tasks.
use super::{Desk, Duration, PathBuf, View, settle};
use crate::shell::Mode;
use mousedraw_canvas::{Depth, Document, Editor, Layer, Selection, Tool};
use mousedraw_filters as fx;
use mousedraw_mds as mds;
use mousedraw_workset::Context;

fn fixture(depth: Depth) -> Document {
    let mut doc = Document::new(137, 13, depth).unwrap();
    let mut selection = Selection::new(doc.dimensions(), 0);
    for y in 0..doc.height {
        for x in 0..doc.width {
            let p = [
                (x * 15737 + y * 151 + 41) as u16,
                (x * 623 + y * 7253 + 127) as u16,
                (x * 191 + y * 517 + 31415) as u16,
                match (x + 2 * y) % 7 {
                    0 => 0,
                    1 => 32771,
                    _ => u16::MAX,
                },
            ];
            let width = doc.width;
            doc.active_mut().pixels.row_mut(x, y, width)[0] = if depth == Depth::Eight {
                p.map(|v| (v / 257) * 257)
            } else {
                p
            };
            selection.row_mut(x, y)[0] = match x {
                0..=2 | 134.. => 0,
                124..=127 => 32896,
                _ => 65535,
            };
        }
    }
    doc.selection = Some(selection);
    doc
}

fn verify_tiles(want: &mousedraw_canvas::Tiles, got: &mousedraw_canvas::Tiles, label: &str) {
    assert_eq!(want.len(), got.len(), "{label}");
    for (where_, a) in want.iter() {
        let b = got.tile(where_).expect("filtered output lost a page");
        if let Some(i) = a.pixels().iter().zip(b.pixels()).position(|(a, b)| a != b) {
            panic!("{label} page {where_:?} offset {i} {:?} != {:?}", a.pixels()[i], b.pixels()[i]);
        }
    }
}

#[test]
#[ignore = "hosted full filter catalogue, including editable MDS round-trip"]
fn catalog_roundtrip() {
    let depth = match std::env::var("MD_CHECK").unwrap().as_str() {
        "filters-8" => Depth::Eight,
        "filters-16" => Depth::Sixteen,
        _ => panic!("choose a bit depth"),
    };
    let ctx = Context::standalone();
    let scratch = tempfile::tempdir().unwrap();
    let source = fixture(depth);
    let original = &source.active_layer().pixels;
    let mut changed = 0;
    let mut identity = vec![];
    let mut checked = 0;
    for def in fx::catalog() {
        let id = def.code;
        let mut recipe = def.defaults([29, 14, 193], [233, 178, 25]);
        // Replace neutral starts with a visible adjustment, without moving
        // endpoints or mode selectors outside their supported domain.
        match id {
            1 | 2 | 5 => recipe.values[0] = 20.,
            _ => {}
        }
        let op = fx::Op::Filter(recipe.clone());
        let mut destructive = source.clone();
        let single = fx::Job::single(&source, op.clone(), fx::Output::Replace, false).unwrap();
        fx::render(&source, &single, 96 << 20, &ctx).unwrap().apply(&mut destructive).unwrap();
        let mut editor = Editor::new(source.clone());
        let layered = fx::Job::single(&source, op, fx::Output::Stack, false).unwrap();
        let result = fx::render(&source, &layered, 96 << 20, &ctx).unwrap();
        editor.edit("Apply", |doc| result.apply(doc)).unwrap();
        let doc = editor.doc();
        let output = &doc.active_layer().pixels;
        let name = format!("F{id:03} {depth:?}");
        verify_tiles(&destructive.active_layer().pixels, output, &name);
        let mut delta = false;
        for y in 0..doc.height {
            for x in 0..doc.width {
                let v = output.pixel(x, y);
                let o = original.pixel(x, y);
                if source.selection.as_ref().unwrap().value(x, y) == 0 {
                    assert_eq!(v, o, "{name} unselected pixel {x},{y}");
                }
                if depth == Depth::Eight {
                    assert!(v.iter().all(|c| c % 257 == 0), "{name} off byte grid");
                }
                delta |= v != o;
            }
        }
        if delta { changed += 1; } else { identity.push(id); }
        let rev = editor.revision();
        let file = scratch.path().join(format!("effect-{id}.mds"));
        mds::save(&file, doc, None, rev, &ctx).unwrap();
        let (mut opened, stamp) = mds::load(&file, &ctx).unwrap();
        assert_eq!(stamp.revision, rev);
        assert_eq!(opened.depth, depth);
        verify_tiles(output, &opened.active_layer().pixels, &name);
        let mut stack = fx::Stack::read(&opened, opened.active).unwrap().expect("missing stack");
        assert_eq!(stack.steps.len(), 1, "{name}");
        verify_tiles(original, &stack.base, &name);
        match &stack.steps[0].op {
            fx::Op::Filter(r) => assert_eq!(r, &recipe, "{name} parameter change"),
            _ => panic!("{name} wrong recipe kind"),
        }
        let mask = stack.steps[0].mask.as_ref().unwrap();
        for x in [0, 122, 127, 128, 136] {
            assert_eq!(mask.value(x, 5), source.selection.as_ref().unwrap().value(x, 5), "{name}");
        }
        opened.selection = None;
        let job = fx::Job::stack(&opened, &stack);
        fx::render(&opened, &job, 96 << 20, &ctx).unwrap().apply(&mut opened).unwrap();
        verify_tiles(output, &opened.active_layer().pixels, &name);
        stack.steps.clear();
        let clear = fx::Job::stack(&opened, &stack);
        fx::render(&opened, &clear, 96 << 20, &ctx).unwrap().apply(&mut opened).unwrap();
        verify_tiles(original, &opened.active_layer().pixels, &name);
        assert!(editor.undo(), "{name}");
        verify_tiles(original, &editor.doc().active_layer().pixels, &name);
        assert!(editor.redo(), "{name}");
        assert_eq!(editor.revision(), rev);
        verify_tiles(&destructive.active_layer().pixels, &editor.doc().active_layer().pixels, &name);
        checked += 1;
    }
    println!("catalog depth={depth:?} reopened={checked} changed={changed} identity={identity:?}");
    assert_eq!(checked, 190);
    assert_eq!(changed, checked, "inert filter on the generated gradient");
}

fn command_sheet(mode: Mode, code: u16) -> Desk {
    let android = mode != Mode::Desktop;
    let mut d = Desk::new(PathBuf::new(), android, None);
    d.size = match mode {
        Mode::Desktop => [1420, 840],
        Mode::Tablet => [1280, 800],
        Mode::Sketch => [840, 1100],
        Mode::Float => [912, 612],
    };
    let mut sheet = fixture(if android { Depth::Eight } else { Depth::Sixteen });
    let id = sheet.next_id();
    sheet.layers.insert(0, Layer::empty(id, "Background"));
    sheet.canonicalize().unwrap();
    d.view = View::new(sheet.dimensions());
    d.editor = Editor::new(sheet);
    d.choose_layout(mode);
    if matches!(code, 26..=28) {
        d.editor.add_layer().unwrap();
        if code == 27 { assert!(d.editor.undo()); }
    }
    if code == 259 { d.select_tool(Tool::Eraser); }
    settle(&mut d);
    d
}

#[test]
#[ignore = "dispatch each command from a fresh supported layout on a hosted runner"]
fn command_surfaces() {
    let mode = match std::env::var("MD_CHECK").unwrap().as_str() {
        "desktop" => Mode::Desktop,
        "tablet" => Mode::Tablet,
        "float" => Mode::Float,
        "sketch" => Mode::Sketch,
        _ => panic!("choose a layout"),
    };
    let mut accepted = 0;
    let mut unavailable = vec![];
    let mut reserved = 0;
    let mut frames = 0;
    for row in include_str!("../../../../docs/commands.tsv").lines().skip(1) {
        let id = row.split_once('\t').unwrap().0;
        let code = id[1..].parse::<u16>().unwrap();
        let mut d = command_sheet(mode, code);
        assert_eq!(d.shell.active_layout, mode, "{id}");
        let live = matches!(row.rsplit_once('\t').unwrap().1, "已接入·待验收" | "已验收");
        assert_eq!(d.supports_command(code), live, "{id}");
        if !live {
            assert!(!d.run_command(code), "{id}");
            reserved += 1;
            continue;
        }
        if code == 55 {
            // Enter is intentionally inactive on a plain canvas. Transform
            // only the selection, then commit a precise one-pixel move.
            assert!(!d.run_command(55));
            assert!(d.run_command(203));
            let deadline = std::time::Instant::now() + Duration::from_secs(10);
            loop {
                d.tick_geometry();
                if d.transform_key("ArrowRight", false, egui::Modifiers::default()) { break; }
                assert!(std::time::Instant::now() < deadline && d.geometry.active(), "no selection transform");
                std::thread::yield_now();
            }
        }
        let before = d.editor.revision();
        let title = d.shortcuts.title(code);
        assert!(!title.is_empty(), "{id}");
        if !d.run_command(code) {
            unavailable.push(code);
            continue;
        }
        assert!(!d.lan.active(), "a command unexpectedly connected to another desk");
        // Verify state transitions for common commands in addition to entry
        // and layout. Export, native pickers and networking remain unserviced.
        match code {
            55 => {
                let deadline = std::time::Instant::now() + Duration::from_secs(10);
                while d.geometry.active() || d.edits.busy() {
                    d.tick_edits();
                    d.tick_geometry();
                    assert!(std::time::Instant::now() < deadline, "commit timeout");
                    std::thread::yield_now();
                }
                assert_ne!(before, d.editor.revision());
                let moved = d.editor.doc().selection.as_ref().unwrap();
                assert_eq!(moved.bounds(), Some([4, 0, 135, 13]));
                assert_eq!(moved.value(128, 5), 32896);
                assert!(d.editor.undo());
                assert_eq!(d.editor.revision(), before);
            }
            26 | 28 => assert!(d.editor.can_redo(), "{id}"),
            27 => assert!(!d.editor.can_redo(), "{id}"),
            110 | 115 | 127 | 176 | 177 | 179 => assert_ne!(before, d.editor.revision(), "{id}"),
            213 => assert!(d.view.mirror),
            235 => assert!(d.focus),
            239 => assert_eq!(d.shell.options.layout, Mode::Tablet),
            240 => assert_eq!(d.shell.options.layout, Mode::Float),
            241 => assert_eq!(d.shell.options.layout, Mode::Sketch),
            242 => assert_eq!(d.shell.options.layout, Mode::Desktop),
            259 => assert_eq!(d.tool, Tool::Brush),
            260 => assert_eq!(d.tool, Tool::Eraser),
            261 => assert!(d.input.picker),
            262 => assert!(d.input.pan_tool),
            263 => assert!(d.input.turn_tool),
            266 => assert!(d.input.zoom_tool),
            276 => assert_eq!(d.tool, Tool::Smudge),
            303 => assert_eq!(d.color, [255; 3]),
            304 => assert_eq!(d.color, [0; 3]),
            305 => assert!(d.shell.transparent),
            314 => assert!(d.brush_open),
            317 => assert!(d.history_open),
            _ => {}
        }
        for n in 4..=5 {
            let (out, _) = d.run(Duration::from_millis(n * 16));
            assert!(!out.shapes.is_empty(), "{id} no UI");
            let parts = d.context.tessellate(out.shapes, out.pixels_per_point);
            assert!(!parts.is_empty(), "{id} no display primitives");
            for p in parts {
                if let egui::epaint::Primitive::Mesh(mesh) = p.primitive {
                    assert!(mesh.is_valid(), "{id} bad index");
                    assert!(mesh.vertices.iter().all(|v| v.pos.is_finite() && v.uv.is_finite()),
                        "{id} invalid display vertex");
                }
            }
            assert!(d.view.zoom.is_finite() && d.view.zoom > 0., "{id} zoom");
            frames += 1;
        }
        accepted += 1;
    }
    println!("commands mode={mode:?} dispatched={accepted} reserved={reserved} frames={frames} unavailable={unavailable:?}");
    assert!(unavailable.is_empty());
    assert_eq!(accepted, 443);
    assert_eq!(reserved, 26);
}
