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
