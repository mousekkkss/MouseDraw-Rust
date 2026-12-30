use super::*;
use crate::shell::{Mode, Theme};
use egui::{Event, Modifiers, PointerButton, RawInput};
use model::{Axis, Grid, Space};
use std::path::PathBuf;

#[test]
fn numeric_models_keep_exact_bytes_and_gray_preserves_hue() {
    for c in [
        [255, 0, 0],
        [107, 193, 9],
        [255; 3],
        [0; 3],
        [65, 65, 65],
        [2, 3, 4],
        [2, 1, 254],
    ] {
        for model in [Model::Hsv, Model::Hls] {
            let q = model.read(c, [0.3, 0.23, 0.7]);
            assert_eq!(model.color(q), c);
            if c[0] == c[1] && c[1] == c[2] {
                assert_eq!(q[0], 0.3);
            }
        }
        assert_eq!(model::process(model::cmyk(c)), c);
    }
    assert_eq!(precision::shorthand("#F8c"), Some([255, 136, 204]));
    assert_eq!(parse_hex(" 09Acfc "), Some([9, 172, 252]));
    for bad in ["##223344", "-1A002", "0Xabcd", "12345", "蓝色", "#+01023"] {
        assert_eq!(parse_hex(bad), None);
    }
}

#[test]
fn relation_grids_distinguish_perceptual_linear_and_encoded_light() {
    let mut grid = Grid {
        corners: Some([[0; 3], [255; 3], [0; 3], [255; 3]]),
        ..Grid::default()
    };
    for (space, mid) in [(Space::Rgb, 128), (Space::Linear, 188), (Space::Lab, 99)] {
        grid.space = space;
        let values = grid.entries(3, true, [0; 3], Model::Hsv);
        assert_eq!(values[0], [0; 3]);
        assert_eq!(values[8], [255; 3]);
        assert!(values[4].iter().all(|n| n.abs_diff(mid) <= 1));
    }
    grid.axes = [Axis::Red, Axis::Blue];
    grid.spread = [100, 100];
    let base = [107, 193, 9];
    let values = grid.entries(9, false, base, Model::Hsv);
    assert_eq!(values[40], base);
    assert_eq!(values[0], [0, 193, 255]);
    assert_eq!(values[80], [255, 193, 0]);
    grid.axes = [Axis::Hue, Axis::Light];
    assert_eq!(grid.entries(9, false, base, Model::Hsv)[40], base);
    grid.pixel = 7;
    assert_eq!(grid.count(1700.), 48);
    assert_eq!(grid.count(5.), 2);
}

#[test]
fn drag_settles_once_and_quick_contacts_register_without_duplicate_entries() {
    let mut options = Settings::default();
    let mut recent = Recent::default();
    let pair = |n: u8| [[n, 31, 74], [255; 3]];
    recent.track(&mut options, pair(1), 0., false, false);
    for n in 2..24 {
        recent.track(&mut options, pair(n), f64::from(n), true, false);
        assert!(options.history.is_empty());
    }
    assert!(
        recent
            .track(&mut options, pair(23), 23.03, false, false)
            .is_some()
    );
    recent.track(&mut options, pair(23), 23.4, false, false);
    assert_eq!(options.history, [[23, 31, 74]]);
    recent.track(&mut options, pair(31), 23.5, false, true);
    recent.track(&mut options, pair(31), 23.6, false, false);
    recent.track(&mut options, pair(23), 23.7, false, true);
    assert_eq!(options.history, [[23, 31, 74], [31, 31, 74]]);
    for n in 0..300_u16 {
        options.remember([(n / 256) as u8, n as u8, 0]);
    }
    assert_eq!(options.history.len(), 256);
    recent.clear(&mut options);
    recent.flush(&mut options);
    assert!(options.history.is_empty());
}

#[test]
fn importing_a_grid_deduplicates_and_never_evicts_existing_swatches() {
    let mut local = vec![[123, 58, 9]];
    let start = local[0];
    let colors: Vec<_> = (0..700_u16)
        .map(|v| [v as u8, (v / 256) as u8, 17])
        .collect();
    assert_eq!(pages::insert(&mut local, &[start, start]), 0);
    assert_eq!(pages::insert(&mut local, &colors), 511);
    assert_eq!(local.len(), 512);
    assert_eq!(local.last(), Some(&start));
}

fn draw(colors: &mut Colors, desk: &mut Desk, screen: Rect, events: Vec<Event>) {
    let ctx = desk.context.clone();
    let raw = RawInput {
        screen_rect: Some(screen),
        events,
        ..RawInput::default()
    };
    let mut custom = Vec::new();
    let frame = ctx.run(raw, |ctx| {
        let sketch_rect=desk.sketch_color_rect(screen);
        colors.palette(ctx, desk, &mut custom,sketch_rect);
    });
    assert!(!frame.shapes.is_empty());
}

#[test]
fn all_color_commands_open_on_short_landscape_portrait_and_desktop() {
    for (mode, theme, w, h) in [
        (Mode::Sketch, Theme::Dark, 1280., 800.),
        (Mode::Tablet, Theme::Graphite, 360., 630.),
        (Mode::Desktop, Theme::Light, 660., 348.),
    ] {
        let mut desk = Desk::new(PathBuf::new(), true, None);
        desk.gallery.open = false;
        desk.set_theme(theme);
        desk.shell.active_layout = mode;
        desk.shell.palette = true;
        desk.shell.foreground = Some(false);
        let mut colors = Colors::default();
        for id in 373..=379 {
            colors.page(id);
            draw(&mut colors, &mut desk, cell(0., 0., w, h), Vec::new());
            assert_eq!(Page::code(id), Some(colors.settings.page));
            assert!(colors.background);
            assert!(desk.shell.foreground.is_none());
            assert!(!desk.editor.unsaved());
        }
        colors.release_textures();
    }
}

#[test]
fn dragging_the_ring_changes_only_the_background_hue_even_across_the_inner_square() {
    let mut desk = Desk::new(PathBuf::new(), false, None);
    desk.gallery.open = false;
    desk.shell.active_layout = Mode::Sketch;
    desk.shell.palette = true;
    desk.shell.foreground = Some(false);
    desk.background = [255, 0, 0];
    let untouched = desk.color;
    let mut colors = Colors::default();
    let viewport = cell(0., 0., 1280., 800.);
    for _ in 0..3 {
        draw(&mut colors, &mut desk, viewport, Vec::new());
    }
    let ring = colors.panel.wheel.unwrap();
    let start = ring.center() - vec2(0., ring.height() * 0.45);
    let end = ring.center() + vec2(0., ring.height() * 0.175);
    let button = |pos, pressed| Event::PointerButton {
        pos,
        button: PointerButton::Primary,
        pressed,
        modifiers: Modifiers::NONE,
    };
    draw(
        &mut colors,
        &mut desk,
        viewport,
        vec![Event::PointerMoved(start), button(start, true)],
    );
    draw(
        &mut colors,
        &mut desk,
        viewport,
        vec![Event::PointerMoved(end)],
    );
    draw(&mut colors, &mut desk, viewport, vec![button(end, false)]);
    assert_eq!(desk.background, [0, 255, 255]);
    assert_eq!(desk.color, untouched);
    assert!(!desk.editor.unsaved());
}
