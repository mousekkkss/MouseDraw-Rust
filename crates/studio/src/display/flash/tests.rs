use super::*;
use egui::pos2;
use mousedraw_ink::{Brush, Texture, TipSequence};
use mousedraw_workset::Context;
use std::sync::{Arc, atomic::AtomicBool};

#[test]
fn the_readout_fits_each_corner_and_keeps_its_side_at_the_midline() {
    for size in [vec2(1280., 800.), vec2(320., 440.), vec2(156., 97.)] {
        let area = Rect::from_min_size(pos2(32., 40.), size);
        for tip in [area.left_top(), area.left_bottom(), area.right_bottom(),
                    area.right_top(), area.center()] {
            for r in [0.5, 80., 32_000.] {
                let (panel, _) = place(area, tip, r, None).unwrap();
                assert!(area.expand(0.01).contains_rect(panel));
            }
        }
    }
    let bounds = Rect::from_min_size(Pos2::ZERO, vec2(940., 640.));
    let side = Some((true, true));
    let (_, stable) = place(bounds, bounds.center()+vec2(3.,-2.), 34., side).unwrap();
    assert_eq!(Some(stable), side);
    assert!(place(Rect::NOTHING, Pos2::ZERO, 1., None).is_none());
}

#[test]
fn the_numerical_fallback_stays_in_the_active_pane_when_the_tip_is_larger() {
    let pane = Rect::from_min_size(pos2(303., 64.), vec2(288., 480.));
    let label = vec2(178., 24.);
    for tip in [pane.left_top(), pane.right_top(), pane.center(),
                pane.left_bottom(), pane.right_bottom()] {
        for radius in [1., 48., 38_400.] {
            let origin = caption_position(pane, label, tip, radius);
            assert!(pane.contains_rect(Rect::from_min_size(origin, label)));
        }
    }
}

#[test]
fn a_finished_old_job_cannot_supply_the_new_previews_pixels() {
    let pool = mousedraw_workset::Scheduler::new(1, 8, 64 << 20).unwrap();
    let task = pool.submit(Priority::Background, 4096, |_| {
        Ok(ColorImage::new([2, 2], Color32::RED))
    }).unwrap();
    // A FIFO barrier in the same lane makes the old result available
    // before cancel(), covering the completion/cancellation race.
    pool.submit(Priority::Background, 4096, |_| Ok(())).unwrap().join().unwrap();
    assert!(task.is_finished());
    let mut flash = Flash {
        worker: Some(Pending { task, cancelled: false }),
        ..Default::default()
    };
    flash.stop();
    flash.trial = Some(Trial {
        title: "画笔".into(), value: "15 px".into(), colors: [[0;3],[255;3]],
        zoom: 1., until: 1., pending: true, image: None,
    });
    flash.receive(&egui::Context::default());
    assert!(flash.worker.is_none());
    assert!(flash.trial.as_ref().unwrap().image.is_none());
    assert!(flash.trial.as_ref().unwrap().pending);

    // The new brush has a wholly transparent synthetic mask. It must not
    // borrow the old red pixels or fall back to a default round tip.
    let task = pool.submit(Priority::Background, FLASH_MEMORY, |ctx| {
        let brush = Brush {
            tip: Texture::new(8, 8, vec![0; 64]), size: 15., ..Default::default()
        };
        let image = flash_sample(brush, Tool::Brush, [[0;3],[255;3]], 1., true, ctx)?;
        assert!(image.pixels.iter().all(|p| p.a() == 0));
        Ok(image)
    }).unwrap();
    pool.submit(Priority::Background, 4096, |_| Ok(())).unwrap().join().unwrap();
    flash.trial.as_mut().unwrap().pending = false;
    flash.worker = Some(Pending { task, cancelled: false });
    let ctx = egui::Context::default();
    flash.receive(&ctx);
    assert!(flash.worker.is_none());
    assert_eq!(flash.trial.as_ref().unwrap().image.as_ref().unwrap().size(), [182, 62]);
}

#[test]
fn the_tiny_sheet_has_its_own_brush_eraser_and_smudge_pixels() {
    let colors = [[166, 33, 61], [15, 68, 216]];
    for sixteen in [true, false] {
        for tool in [Tool::Brush, Tool::Eraser, Tool::Smudge] {
            let brush = Brush { size: 28., smudge_strength: 1., ..Default::default() };
            let image = flash_sample(brush, tool, colors, 1., sixteen, &Context::standalone()).unwrap();
            assert_eq!(image.size, [182,62]);
            match tool {
                Tool::Brush => {
                    assert!(image.pixels.iter().any(|p| p.a() > 0 && p.r() > p.b()));
                    assert!(image.pixels.iter().any(|p| p.a() == 0));
                }
                Tool::Eraser => {
                    assert!(image.pixels.iter().any(|p| p.a() < 255));
                    assert!(image.pixels.iter().any(|p| p.a() == 255));
                }
                Tool::Smudge => {
                    assert!(image.pixels.iter().any(|p| p.r() > p.b()));
                    assert!(image.pixels.iter().any(|p| p.b() > p.r()));
                }
            }
        }
    }
}

#[test]
fn the_eraser_grid_shows_opacity_without_tinting_opaque_ink() {
    let mut image = ColorImage::new([12,12], Color32::TRANSPARENT);
    image.pixels[1] = Color32::RED;
    image.pixels[2] = Color32::from_rgba_premultiplied(120, 40, 0, 128);
    checkers(&mut image);
    assert_eq!(image.pixels[1], Color32::RED);
    assert_eq!(image.pixels[2], Color32::from_rgb(225,145,105));
    assert_eq!(image.pixels[0], Color32::from_gray(210));
    assert_eq!(image.pixels[6], Color32::from_gray(248));
    assert_eq!(image.pixels[12 * 6], image.pixels[6]);
    assert_eq!(image.pixels[12 * 6 + 6], image.pixels[0]);
}

#[test]
fn a_clear_brush_uses_painted_paper_without_changing_the_active_preset() {
    let mut d = Desk::new(Default::default(), false, None);
    d.size = [1280, 800];
    for i in 1..=3 { frame(&mut d, i * 16); }
    let paint_mode = d.brush().paint_mode;
    d.shell.transparent = true;
    d.brush_mut().size = 33.4;
    frame(&mut d, 100);
    assert_eq!(trial(&d).unwrap().title, "橡皮擦 · 大小");
    assert_eq!(d.brush().paint_mode, paint_mode);
    d.shell.transparent = false;
    frame(&mut d, 108);
    assert!(trial(&d).is_none());
    d.brush_mut().paint_mode = PaintMode::Clear;
    d.brush_mut().size = 25.;
    frame(&mut d, 142);
    assert_eq!(trial(&d).unwrap().title, "橡皮擦 · 大小");
    for sixteen in [true, false] {
        let sample = flash_sample(d.brush().clone(), Tool::Brush, [[7;3],[255;3]], 1.,
            sixteen, &Context::standalone()).unwrap();
        assert!(sample.pixels.iter().any(|p| p.a() < 255));
        assert!(sample.pixels.iter().any(|p| p.a() == 255));
    }
    assert_eq!(d.tool, Tool::Brush);
    assert!(!d.editor.can_undo() && d.editor.doc().stored_tiles() == 0);
}

#[test]
fn cancelled_trials_and_oversized_mip_sets_stop_before_sampling() {
    let stop = Context::from_stop(Arc::new(AtomicBool::new(true)));
    let colors = [[0;3],[255;3]];
    assert!(flash_sample(Brush::default(), Tool::Brush, colors, 1., false, &stop).is_err());
    // Share the synthetic mask so testing the reservation does not allocate
    // multiple full sized planes.
    let tip = Texture::new(1024, 1024, vec![u16::MAX; 1 << 20]).unwrap();
    let brush = Brush { sequence: Some(TipSequence { tips: vec![tip; 8],
        ..Default::default() }), ..Default::default() };
    assert!(flash_sample(brush, Tool::Brush, colors, 1., true, &Context::standalone()).is_err());
}

fn frame(d: &mut Desk, ms: u64) {
    let _ = d.run(Duration::from_millis(ms));
}

fn trial(d: &Desk) -> Option<&Trial> {
    d.projection.flash.as_ref()?.trial.as_ref()
}

#[test]
fn a_release_inside_the_scrub_interval_distinguishes_commit_from_cancel() {
    use crate::{Phase, Pointer, Source};
    for end in [Phase::Cancel, Phase::Up] {
        let mut d = Desk::new(Default::default(), false, None);
        d.size = [1280, 800];
        d.brush_mut().size = 12.;
        d.brush_mut().hardness = 0.5;
        for i in 1..=3 { frame(&mut d, i * 16); }
        let at = d.view.rect.center();
        let ppp = d.ppp;
        let point = |phase: Phase, ms: u64, offset: f32| Pointer {
            phase, id: 7, source: Source::Mouse, time_us: ms * 1000,
            x: (at.x + offset) * ppp, y: (at.y + offset) * ppp,
            pressure: 1., tilt_x: 0., tilt_y: 0., azimuth: 0.,
            buttons: if matches!(phase, Phase::Down | Phase::Move) { 2 } else { 0 },
        };
        d.raw.modifiers.alt = true;
        d.pointer(point(Phase::Down, 90, 0.));
        d.pointer(point(Phase::Move, 96, 15.));
        frame(&mut d, 100);
        assert!(trial(&d).unwrap().value.ends_with("60%"));
        d.pointer(point(Phase::Move, 102, 30.));
        frame(&mut d, 105);
        assert!(trial(&d).unwrap().value.ends_with("60%"));
        assert_eq!(d.brush().hardness, 0.5);
        d.pointer(point(end, 107, 30.));
        frame(&mut d, 110);
        if end == Phase::Cancel {
            assert!(trial(&d).is_none());
            assert_eq!((d.brush().size, d.brush().hardness), (12., 0.5));
        } else {
            let expected = format!("{} px  70%", decimal(d.brush().size));
            assert_eq!(trial(&d).unwrap().value, expected);
            assert!(d.brush().size > 12.);
            assert_eq!(d.brush().hardness, 0.7);
            frame(&mut d, 145);
            assert_eq!(trial(&d).unwrap().value, expected);
        }
        assert!(!d.editor.can_undo());
    }
}

#[test]
fn scrubbing_prioritizes_the_latest_value_without_touching_the_document() {
    let mut d = Desk::new(Default::default(), true, None);
    d.size = [1280, 800];
    for i in 1..=3 {frame(&mut d, i * 16);}
    let revision = d.editor.revision();
    assert!(trial(&d).is_none());
    d.brush_mut().size = 44.25;
    frame(&mut d, 100);
    assert_eq!(trial(&d).unwrap().value, "44.25 px");
    for i in 1..=10 {
        d.brush_mut().size = 50. + i as f32;
        frame(&mut d, 100 + i * 2);
    }
    frame(&mut d, 140);
    assert_eq!(trial(&d).unwrap().value, "60 px");
    frame(&mut d, 1141);
    assert!(trial(&d).is_none());
    d.brush_mut().flow = 0.532;
    frame(&mut d, 1170);
    assert_eq!(trial(&d).unwrap().value, "53.2%");
    d.shell.options.brush_flash = false;
    frame(&mut d, 1190);
    assert!(d.projection.flash.is_none());
    assert_eq!(d.editor.revision(), revision);
    assert!(!d.editor.can_undo() && d.editor.doc().stored_tiles() == 0);
}

#[test]
fn losing_focus_cancels_the_trial_without_a_surface_frame() {
    let mut d = Desk::new(Default::default(), true, None);
    d.size = [1280, 800];
    for i in 1..=3 { frame(&mut d, i * 16); }
    d.brush_mut().flow = 0.411;
    frame(&mut d, 100);
    assert!(trial(&d).is_some());
    d.event(crate::Event::Focus(false));
    assert!(d.projection.flash.is_none());
    d.event(crate::Event::Focus(true));
    frame(&mut d, 116);
    assert!(trial(&d).is_none());
    assert_eq!(d.brush().flow, 0.411);
}

#[test]
fn a_stroke_or_preset_change_retires_the_old_trial() {
    let mut d = Desk::new(Default::default(), false, None);
    d.size = [1440, 900];
    for i in 1..=3 { frame(&mut d, i * 16); }
    d.brush_mut().opacity = 0.22;
    frame(&mut d, 100);
    assert_eq!(trial(&d).unwrap().value, "22%");
    d.select_tool(Tool::Eraser);
    frame(&mut d, 136);
    assert!(trial(&d).is_none());
    d.brush_mut().size = 56.56;
    frame(&mut d, 186);
    assert!(trial(&d).is_some());
    d.seed = d.seed.wrapping_add(1);
    frame(&mut d, 200);
    assert!(trial(&d).is_none());
    d.thermal = Some(4);
    d.brush_mut().opacity = 0.36;
    frame(&mut d, 250);
    assert!(trial(&d).is_none());
}

fn size_trial(value: usize, now: f64) -> Trial {
    Trial {
        title: "画笔 · 大小".into(),
        value: format!("{value} px"),
        colors: [[140, 30, 60], [255; 3]],
        zoom: 1.,
        until: now + TRIAL_DURATION,
        pending: true,
        image: None,
    }
}

#[test]
fn the_hover_sample_stays_paired_and_reuses_one_texture_across_a_scrub() {
    let pool = mousedraw_workset::Scheduler::new(1, 8, 64 << 20).unwrap();
    let ctx = egui::Context::default();
    let mut flash = Flash::default();
    let mut id = None;
    for i in 0..32 {
        let now = i as f64 * 0.033;
        flash.begin(size_trial(13 + i, now));
        if i > 0 {
            let paired = flash.presented(now, true).unwrap();
            assert_eq!(paired.value, format!("{} px", 12 + i));
            assert_eq!(Some(paired.image.as_ref().unwrap().id()), id);
            // Releasing must return the current value immediately, with no
            // stale texture transferred to the new numeric readout.
            let up = flash.presented(now, false).unwrap();
            assert_eq!(up.value, format!("{} px", 13 + i));
            assert!(up.image.is_none());
        }
        let shade = Color32::from_gray(90 + i as u8);
        let task = pool.submit(Priority::Background, 64 << 10, move |_| {
            Ok(ColorImage::new([182, 62], shade))
        }).unwrap();
        pool.submit(Priority::Background, 4096, |_| Ok(())).unwrap().join().unwrap();
        flash.trial.as_mut().unwrap().pending = false;
        flash.worker = Some(Pending { task, cancelled: false });
        flash.receive(&ctx);
        let shown = flash.presented(now + 0.008, true).unwrap();
        assert_eq!(shown.value, format!("{} px", 13 + i));
        let tex = shown.image.as_ref().unwrap().id();
        assert_eq!(*id.get_or_insert(tex), tex);
        let delta = ctx.run(Default::default(), |_| {}).textures_delta;
        let uploads = delta.set.iter().filter(|(key,_)| *key == tex).collect::<Vec<_>>();
        assert_eq!(uploads.len(), 1);
        assert_eq!(uploads[0].1.pos, (i > 0).then_some([0, 0]));
        assert!(!delta.free.contains(&tex));
    }
    flash.stop();
    assert!(flash.previous.is_none() && flash.trial.is_none());
    assert!(ctx.run(Default::default(), |_| {}).textures_delta.free.contains(&id.unwrap()));
}

#[test]
fn an_old_sample_expires_even_if_new_requests_arrive_or_the_brush_changes() {
    let ctx = egui::Context::default();
    let mut flash = Flash::default();
    for change in 0..4 {
        flash.stop();
        let mut first = size_trial(13, 0.1);
        first.image = Some(ctx.load_texture("original",
            ColorImage::new([182, 62], Color32::BLUE), TextureOptions::LINEAR));
        first.pending = false;
        flash.begin(first);
        flash.begin(size_trial(18, 0.135));
        let mut request = size_trial(33, 0.168);
        match change {
            1 => request.colors[0][0] += 1,
            2 => request.title = "画笔 · 流量".into(),
            3 => request.zoom = 1.5,
            _ => {}
        }
        flash.begin(request);
        assert_eq!(flash.presented(0.169, true).unwrap().image.is_some(), change == 0);
        assert_eq!(flash.presented(0.182, true).unwrap().value, "33 px");
        flash.trial.as_mut().unwrap().pending = false;
        assert!(flash.presented(0.17, true).unwrap().image.is_none());
    }
}
