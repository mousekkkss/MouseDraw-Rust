//! A smaller advisory cache target must not turn a visible warm canvas
//! into a cold upload. Real pressure and frames without a GPU projection
//! must still release disposable resources.
use super::*;
use crate::Event;
use mousedraw_canvas::{EDGE, PIXELS, Tile};
use std::sync::Arc;

fn memory(d: &mut Desk, available_mib: u32, low: bool) {
    d.now += 0.01;
    d.event(Event::MemoryBudget { total_mib: 4096, available_mib, low });
    d.poll_resources();
}

fn ready(android: bool) -> Desk {
    let mut d = Desk::new(Default::default(), android, None);
    d.gpu_enabled = true;
    d.focus = true;
    d.size = FRAME;
    d.now = 1.;
    memory(&mut d, 700, false);
    assert_eq!(d.composition_budget(), 64 << 20);
    // Consume the initial physical-device configuration before priming.
    d.resources.trim_gpu = false;
    d
}

fn visible(d: &mut Desk) {
    d.resources.observe_projection(Some(gpu::Stats {
        visible_tiles: 136, atlas_bytes: 36 << 20, resident_bytes: 38 << 20,
        ..Default::default()
    }));
}

#[test]
fn advisory_limit_keeps_visible_frames_and_releases_an_empty_frame() {
    for android in [false, true] {
        let mut d = ready(android);
        visible(&mut d);
        memory(&mut d, 341, false);
        assert_eq!(d.composition_budget(), 64 << 20);
        memory(&mut d, 340, false);
        assert!(!d.low_memory());
        assert_eq!(d.composition_budget(), 48 << 20);
        assert!(!d.resources.trim_gpu, "visible projection should be revalidated");
        visible(&mut d);
        memory(&mut d, 425, false);
        assert_eq!(d.composition_budget(), 48 << 20);
        assert!(!d.resources.trim_gpu);
        // The gallery, a fully clipped view and an empty stack can all
        // render a UI frame without preparing a composite callback.
        d.resources.observe_projection(None);
        assert!(std::mem::take(&mut d.resources.trim_gpu));
        d.resources.observe_projection(None);
        assert!(!d.resources.trim_gpu);
        memory(&mut d, 426, false);
        assert_eq!(d.composition_budget(), 64 << 20);
    }
}

#[test]
fn critical_memory_still_trims_once_inside_the_advisory_band() {
    for first in [340, 700] {
        for critical in [191, 0] {
            let mut d = ready(true);
            visible(&mut d);
            memory(&mut d, first, false);
            d.resources.trim_gpu = false;
            visible(&mut d);
            if first == 340 {
                memory(&mut d, 192, false);
                assert!(!d.resources.trim_gpu);
            }
            memory(&mut d, critical, false);
            assert!(std::mem::take(&mut d.resources.trim_gpu), "{first} to {critical}");
            visible(&mut d);
            memory(&mut d, critical, false);
            assert!(!d.resources.trim_gpu, "do not clear on every frame");
            memory(&mut d, 192, false);
            memory(&mut d, critical, false);
            assert!(d.resources.trim_gpu, "fresh pressure after recovery");
        }
    }
}

#[test]
fn advisory_transition_cannot_cancel_another_release_request() {
    let mut d = ready(true);
    visible(&mut d);
    d.resources.trim_gpu = true;
    memory(&mut d, 340, false);
    assert!(std::mem::take(&mut d.resources.trim_gpu));
    visible(&mut d);
    memory(&mut d, 340, true);
    assert_eq!(d.composition_budget(), 24 << 20);
    assert!(std::mem::take(&mut d.resources.trim_gpu));
    visible(&mut d);
    d.event(Event::MemoryPressure);
    assert!(d.resources.trim_gpu);
}

// Match the application order: layout, consume pending trim, submit the
// real callback, consume only this frame's telemetry, release an unused
// projection. The offscreen harness never requests a surface or device input.
fn frame(d: &mut Desk, pair: &mut Pair, show: bool) -> (Option<gpu::Stats>, Vec<u8>) {
    let ctx = d.context.clone();
    let rect = Rect::from_min_size(Pos2::ZERO, vec2(FRAME[0] as f32, FRAME[1] as f32));
    let out = ctx.run(egui::RawInput { screen_rect: Some(rect), ..Default::default() }, |ctx| {
        if show { egui::CentralPanel::default().show(ctx, |ui| d.canvas(ui)); }
    });
    let dev = &mut pair.device;
    if std::mem::take(&mut d.resources.trim_gpu) { gpu::trim(&mut dev.renderer); }
    dev.draw(&ctx, out, &pair.view, FRAME);
    let stats = gpu::take_prepared(&mut dev.renderer);
    d.resources.observe_projection(stats);
    if stats.is_none() {
        if std::mem::take(&mut d.resources.trim_gpu) { gpu::trim(&mut dev.renderer); }
        assert!(gpu::stats(&dev.renderer).is_none(), "unreferenced frame is still resident");
    }
    (stats, pair.read_screen())
}

#[test]
#[ignore = "real studio compositor, Vulkan or DX12 with screen readback"]
fn adaptive_canvas_reuses_static_pages_and_rebuilds_just_the_edit() {
    let mut pair = Pair::new();
    let mut d = ready(true);
    let mut doc = Document::new(4096, 2048, Depth::Sixteen).unwrap();
    for i in 0..136u32 {
        let v = (i as u16).wrapping_mul(9109);
        let page = Tile::from_pixels(vec![[v, !v, v.rotate_left(7), 49071]; PIXELS]).unwrap();
        doc.active_mut().pixels.set([i % 32, i / 32], Some(Arc::new(page)));
    }
    d.view = View::new(doc.dimensions());
    d.editor = Editor::new(doc);
    let (initial, before) = frame(&mut d, &mut pair, true);
    let initial = initial.unwrap();
    assert_eq!((initial.visible_tiles, initial.level), (136, 3));
    assert!(initial.resident_bytes <= 48 << 20);
    memory(&mut d, 340, false);
    assert_eq!(d.composition_budget(), 48 << 20);
    let (warm, current) = frame(&mut d, &mut pair, true);
    let warm = warm.unwrap();
    assert!(before == current);
    assert_eq!((warm.reused_tiles, warm.composited_tiles, warm.upload_bytes), (136, 0, 0));
    d.editor.edit("patch", |doc| {
        for y in 16..80 {
            doc.active_mut().pixels.row_mut(EDGE, y, 4096)[32..96].fill([57377, 3, 13, 65535]);
        }
        Ok(())
    }).unwrap();
    memory(&mut d, 320, false);
    let (edited, changed) = frame(&mut d, &mut pair, true);
    let edited = edited.unwrap();
    assert_ne!(edited.upload_bytes, 0);
    assert_eq!((edited.reused_tiles, edited.composited_tiles), (135, 1));
    assert!(edited.resident_bytes <= 48 << 20 && changed != before);
    assert!(frame(&mut d, &mut pair, false).0.is_none());
    let (rebuilt, fresh) = frame(&mut d, &mut pair, true);
    assert_eq!(rebuilt.unwrap().composited_tiles, 136);
    assert!(fresh == changed);
    memory(&mut d, 191, false);
    let forced = frame(&mut d, &mut pair, true).0.unwrap();
    assert_eq!(forced.composited_tiles, 136);
    memory(&mut d, 191, true);
    let alarm = frame(&mut d, &mut pair, true).0.unwrap();
    assert!(alarm.resident_bytes <= 24 << 20 && alarm.composited_tiles == 136);
    d.gpu_enabled = false;
    assert!(frame(&mut d, &mut pair, true).0.is_none());
    eprintln!("adaptive_canvas visible={} cold_bytes={} warm_bytes={} edit_bytes={} \
        warm_reused={} edit_reused={} critical={} alarm={}", initial.visible_tiles,
        initial.upload_bytes, warm.upload_bytes, edited.upload_bytes, warm.reused_tiles,
        edited.reused_tiles, forced.composited_tiles, alarm.composited_tiles);
}
