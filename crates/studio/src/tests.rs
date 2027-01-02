use super::*;
use egui::pos2;
use mousedraw_canvas::sample;
use std::time::Duration;
mod acceptance;
mod coverage;
mod interaction;
mod workbench;

fn desk(android: bool, size: [u32; 2]) -> Desk {
    let font = std::env::var_os("MOUSEDRAW_CI_FONT").and_then(|p| std::fs::read(p).ok());
    let mut d = Desk::new(PathBuf::new(), android, font);
    d.size = size;
    d
}
fn pointer(id: u64, source: Source, phase: Phase, x: f32, y: f32, time: u64) -> Event {
    Event::Pointer(Pointer {
        id,
        source,
        phase,
        x,
        y,
        time_us: time,
        tilt_x: 0.,
        tilt_y: 0.,
        azimuth: 0.,
        pressure: 0.8,
        buttons: 1,
    })
}
fn settle(d: &mut Desk) {
    for t in 1..=3 {
        let _ = d.run(Duration::from_millis(t * 16));
    }
}
#[test]
fn interruption_cancels_ui_contact_and_keeps_tool(){
    let mut d=desk(true,[1024,720]);
    settle(&mut d);
    assert!(d.run_command(269));
    d.input.ui=Some((Source::Finger,142,egui::PointerButton::Primary));
    d.interrupt();
    assert!(d.input.ui.is_none());
    assert_eq!(d.input.extra,Some(269));
    assert!(d.raw.events.iter().any(|v|matches!(v,egui::Event::Touch{id:egui::TouchId(142),phase:egui::TouchPhase::Cancel,..})));
}
#[test]
fn eraser_takes_precedence_over_an_undo_barrel_chord(){
    for tablet in [false,true]{
        let mut d=desk(tablet,[1240,820]);settle(&mut d);
        d.controls.barrel=crate::gesture::Barrel::Undo;
        let c=d.view.rect.center();
        let pt=d.view.document(c);
        d.editor.edit("source",|doc|{
            let width=doc.width;
            doc.active_mut().pixels.row_mut(pt.x as u32,pt.y as u32,width)[0]=[777,2222,34567,65535];
            Ok(())
        }).unwrap();
        let baseline=d.editor.revision();
        for (i,phase)in [Phase::Down,Phase::Up].into_iter().enumerate(){
            let mut event=pointer(4,Source::Pen,phase,c.x,c.y,400+i as u64*4000);
            if let Event::Pointer(ref mut p)=event{p.buttons=1|2|8;}
            d.event(event);
            if i==0{assert!(d.editor.drawing());}
        }
        d.finish_ink();
        assert!(d.editor.doc().active_layer().pixels.pixel(pt.x as u32,pt.y as u32)[3]<65535);
        assert!(d.editor.undo());assert_eq!(d.editor.revision(),baseline);
        assert_eq!(d.tool,mousedraw_canvas::Tool::Brush);
    }
}
#[test]
fn rejection_restores_but_interruption_commits() {
    let mut d = desk(true, [1024, 720]);
    settle(&mut d);
    for cancel in [true, false] {
        d.event(pointer(1, Source::Pen, Phase::Down, 450., 360., 120));
        assert!(d.editor.drawing());
        d.event(pointer(5, Source::Finger, Phase::Down, 480., 370., 121));
        d.event(pointer(1, Source::Pen, Phase::Move, 550., 360., 130));
        assert!(d.editor.drawing());
        if cancel {
            d.event(pointer(1, Source::Pen, Phase::Cancel, 550., 360., 140));
            assert_eq!(d.editor.doc().stored_tiles(), 0);
        } else {
            d.event(Event::Interrupted);
            assert!(d.editor.can_undo() && d.editor.doc().stored_tiles() > 0);
            d.event(Event::Back);
            assert!(d.close);
            assert!(!d.requests.iter().any(|r| matches!(r, Request::Exit)));
        }
    }
}
#[test]
fn two_tap_undo_three_tap_redo_and_hidpi() {
    let mut d = desk(true, [2048, 1320]);
    d.ppp = 2.;
    settle(&mut d);
    let p = d.view.document(pos2(512., 330.));
    d.event(pointer(0, Source::Pen, Phase::Down, 1024., 660., 1));
    d.event(pointer(0, Source::Pen, Phase::Up, 1024., 660., 2));
    d.finish_ink();
    assert!(sample(d.editor.doc(), p.x as u32, p.y as u32, false)[3] > 0);
    for count in [2, 3] {
        for phase in [Phase::Down, Phase::Up] {
            for i in 1..=count {
                d.event(pointer(
                    i,
                    Source::Finger,
                    phase,
                    900. + i as f32 * 40.,
                    650.,
                    50 + i,
                ));
            }
        }
        assert_eq!(d.editor.can_undo(), count == 3);
    }
}
#[test]
fn ui_contact_never_crosses_into_canvas() {
    let mut d = desk(false, [1280, 800]);
    settle(&mut d);
    d.event(pointer(4, Source::Mouse, Phase::Down, 20., 80., 500));
    d.event(pointer(4, Source::Mouse, Phase::Move, 450., 450., 600));
    d.event(pointer(4, Source::Mouse, Phase::Up, 450., 450., 700));
    assert_eq!(d.editor.doc().stored_tiles(), 0);
}
#[test]
fn pen_pressure_survives_zero_packets_and_barrel_does_not_switch_tools() {
    let mut d = desk(false, [1280, 800]);
    settle(&mut d);
    let p = |phase, time, pressure, buttons| {
        Event::Pointer(Pointer {
            phase,
            source: Source::Pen,
            id: 2,
            x: 450.,
            y: 350.,
            time_us: time,
            pressure,
            buttons,
            tilt_x: 0.3,
            tilt_y: 0.1,
            azimuth: 0.4,
        })
    };
    d.event(p(Phase::Down, 0, 0.725, 1));
    d.event(p(Phase::Move, 8000, 0., 1));
    assert_eq!(d.input.last.unwrap().pressure, 0.725);
    d.event(p(Phase::Up, 16000, 0., 0));
    d.finish_ink();
    let n = d.editor.history().count();
    d.event(p(Phase::Down, 28000, 0.8, 2));
    d.event(p(Phase::Up, 30000, 0., 0));
    assert_eq!(d.editor.history().count(), n);
    assert_eq!(d.tool, mousedraw_canvas::Tool::Brush);
}
#[test]
fn disabling_pressure_includes_zero_down_and_lift_on_both_pen_ends(){
    let mut d=desk(false,[1280,800]);
    settle(&mut d);
    d.controls.pressure_enabled=false;
    for source in [Source::Pen,Source::Eraser]{
        for (i,(phase,pressure)) in [
            (Phase::Down,0.),(Phase::Move,0.34),(Phase::Move,f32::NAN),(Phase::Up,0.)
        ].into_iter().enumerate(){
            let p=Pointer{id:123,source,phase,x:410.+i as f32*9.,y:350.,time_us:5000*i as u64,
                pressure,buttons:u32::from(phase!=Phase::Up),tilt_x:0.1,tilt_y:-0.2,azimuth:0.3};
            let point=d.point(p,pos2(p.x,p.y));
            assert_eq!(point.pressure,1.);
            assert_eq!(point.time_us,p.time_us);
        }
    }
    d.controls.pressure_enabled=true;
    let p=Pointer{id:123,source:Source::Pen,phase:Phase::Down,x:410.,y:350.,time_us:22000,
        pressure:0.,buttons:1,tilt_x:0.1,tilt_y:-0.2,azimuth:0.3};
    assert_eq!(d.point(p,pos2(p.x,p.y)).pressure,0.005);
}
#[test]
fn second_finger_cancels_transient_ink_before_pinch() {
    let mut d = desk(true, [1280, 800]);
    settle(&mut d);
    d.finger_paint = true;
    let before = d.view.zoom;
    d.event(pointer(0, Source::Finger, Phase::Down, 400., 420., 1));
    assert!(d.editor.drawing());
    d.event(pointer(1, Source::Finger, Phase::Down, 550., 420., 2));
    d.event(pointer(1, Source::Finger, Phase::Move, 780., 420., 3));
    assert!(d.view.zoom > before);
    for id in [0, 1] {
        d.event(pointer(id, Source::Finger, Phase::Up, 570., 420., 4));
    }
    d.finish_ink();
    assert_eq!(d.editor.doc().stored_tiles(), 0);
    assert!(!d.editor.can_undo());
}
#[test]
fn resize_drag_and_rotation_obey_view_space() {
    let mut d = desk(false, [1280, 800]);
    settle(&mut d);
    let centre = d.view.rect.center();
    let p = |phase, x, y, buttons| {
        Event::Pointer(Pointer {
            phase,
            id: 1,
            source: Source::Mouse,
            x,
            y,
            pressure: 1.,
            tilt_x: 0.,
            tilt_y: 0.,
            azimuth: 0.,
            time_us: 2000,
            buttons,
        })
    };
    let size = d.brush().size;
    d.raw.modifiers.alt = true;
    d.event(p(Phase::Down, 430., 380., 2));
    d.event(p(Phase::Up, 455., 305., 0));
    assert_eq!(d.brush().size, (size + 50. / d.view.zoom).round());
    assert_eq!(d.brush().hardness, 0.5);
    d.raw.modifiers.alt = false;
    d.raw.modifiers.shift = true;
    d.input.turn_tool = true;
    d.event(p(Phase::Down, centre.x + 100., centre.y, 1));
    d.event(p(Phase::Up, centre.x + 3., centre.y + 100., 0));
    assert!((d.view.radians.to_degrees() - 90.).abs() < 0.001);
    d.event(p(Phase::Down, 430., 380., 2));
    assert!(d.view.radians.abs() < 1e-5);
    assert!(!d.editor.unsaved());
}
#[test]
fn all_brush_sections_fit_tablet_and_desktop_without_mutating_project() {
    for (android, size) in [(true, [512, 830]), (false, [1420, 860])] {
        let mut d = desk(android, size);
        settle(&mut d);
        d.catalogue.studio = true;
        for tab in 0..14 {
            d.catalogue.select_tab(tab);
            let _ = d.run(Duration::from_millis(70 + 16 * tab as u64));
        }
        assert!(!d.editor.unsaved());
        d.event(Event::Back);
        assert!(!d.catalogue.studio);
    }
}

#[test]
fn burst_queued_while_previous_stroke_seals_keeps_order() {
    let mut d = desk(false, [1280, 800]);
    settle(&mut d);
    for n in 0..17 {
        d.color = [n * 15, 8, 10];
        let ts = u64::from(n) * 30000;
        d.event(pointer(1, Source::Pen, Phase::Down, 410., 380., ts));
        for i in 1..=48 {
            d.event(pointer(
                1,
                Source::Pen,
                Phase::Move,
                410. + i as f32,
                380.,
                ts + i * 500,
            ));
        }
        let phase = if n == 6 || n == 16 {
            Phase::Cancel
        } else {
            Phase::Up
        };
        d.event(pointer(1, Source::Pen, phase, 458., 380., ts + 25000));
    }
    d.finish_ink();
    assert_eq!(d.editor.history().count(), 15);
    assert_eq!(d.paint.committed, 15);
    assert_eq!(d.paint.backlog(), 0);
    let p = d.view.document(pos2(440., 380.));
    let c = sample(d.editor.doc(), p.x as u32, p.y as u32, false);
    assert_eq!(c[0], 225 * 257);
    for _ in 0..15 {
        assert!(d.editor.undo());
    }
    assert_eq!(d.editor.doc().stored_tiles(), 0);
}

#[test]
#[ignore = "requires Vulkan software adapter in CI"]
fn offscreen_preview_respects_clipping_and_coverage() {
    use mousedraw_preview::{Point, paint, paint_clipped};
    let mut gpu = pollster::block_on(gpu::Gpu::offscreen()).unwrap();
    let tex = gpu.device.create_texture(&wgpu::TextureDescriptor {
        label: Some("preview check"),
        size: wgpu::Extent3d {
            width: 256,
            height: 128,
            depth_or_array_layers: 1,
        },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: wgpu::TextureFormat::Rgba8Unorm,
        usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
        view_formats: &[],
    });
    let tv = tex.create_view(&Default::default());
    let ctx = egui::Context::default();
    let bounds = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(256., 128.));
    let out = ctx.run(
        egui::RawInput {
            screen_rect: Some(bounds),
            ..Default::default()
        },
        |ctx| {
            let painter = ctx.layer_painter(egui::LayerId::background());
            painter.rect_filled(bounds, 0., egui::Color32::WHITE);
            let p = |x, y| Point {
                x,
                y,
                radius: 8.,
                opacity: 1.,
            };
            paint(
                &painter,
                &[p(30., 32.), p(90., 32.), p(30., 32.)],
                [0, 0, 0, 128],
                1.,
            );
            paint(&painter, &[p(190., 32.)], [255, 0, 0, 255], 1.);
            paint(&painter, &[p(15., 62.)], [0, 0, 0, 128], 1.);
            mousedraw_preview::paint_tail(
                &painter,
                &[p(15., 62.), p(75., 62.)],
                [0, 0, 0, 128],
                1.,
                [
                    bounds.left_top(),
                    bounds.right_top(),
                    bounds.right_bottom(),
                    bounds.left_bottom(),
                ],
            );
            paint_clipped(
                &painter,
                &[p(10., 90.), p(240., 90.)],
                [0, 50, 255, 255],
                1.,
                [
                    pos2(128., 55.),
                    pos2(160., 90.),
                    pos2(128., 125.),
                    pos2(96., 90.),
                ],
            );
        },
    );
    gpu.draw(&ctx, out, &tv, [256, 128]);
    let buf = gpu.device.create_buffer(&wgpu::BufferDescriptor {
        label: None,
        size: 256 * 128 * 4,
        usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
        mapped_at_creation: false,
    });
    let mut enc = gpu.device.create_command_encoder(&Default::default());
    enc.copy_texture_to_buffer(
        tex.as_image_copy(),
        wgpu::TexelCopyBufferInfo {
            buffer: &buf,
            layout: wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(1024),
                rows_per_image: Some(128),
            },
        },
        tex.size(),
    );
    gpu.queue.submit([enc.finish()]);
    let (tx, rx) = std::sync::mpsc::channel();
    buf.slice(..).map_async(wgpu::MapMode::Read, move |ok| {
        tx.send(ok).unwrap();
    });
    gpu.device.poll(wgpu::Maintain::Wait);
    rx.recv().unwrap().unwrap();
    let bytes = buf.slice(..).get_mapped_range();
    let at = |x: usize, y: usize| &bytes[(256 * y + x) * 4..(256 * y + x) * 4 + 4];
    assert!(
        (125..=130).contains(&at(55, 32)[0]),
        "overdraw {:?}",
        at(55, 32)
    );
    assert_eq!(at(190, 32), [255, 0, 0, 255]);
    for x in [15, 20, 40, 60] {
        assert!(
            (125..=130).contains(&at(x, 62)[0]),
            "join {x} {:?}",
            at(x, 62)
        );
    }
    assert_eq!(at(128, 90), [0, 50, 255, 255]);
    assert_eq!(at(72, 90), [255; 4]);
    assert_eq!(at(190, 90), [255; 4]);
}

#[test]
#[ignore = "requires Vulkan software adapter in CI"]
fn offscreen_draw_and_readback() {
    use std::io::Write;
    let mut gpu = pollster::block_on(gpu::Gpu::offscreen()).unwrap();
    let compact=std::env::var("MOUSEDRAW_SETTLE").as_deref()==Ok("compact");
    println!("Offscreen adapter: {}, compact warm-up: {compact}", gpu.label);
    let mut frames=0;
    let mut folded=0;
    fn env_number(key: &str, default: usize) -> usize {
        match std::env::var(key) {
            Ok(value) => value.parse().unwrap_or_else(|_| panic!("invalid {key}")),
            Err(std::env::VarError::NotPresent) => default,
            Err(_) => panic!("invalid {key}"),
        }
    }
    let part = env_number("MOUSEDRAW_FRAME_INDEX", 0);
    let count = env_number("MOUSEDRAW_FRAME_COUNT", 1);
    assert!(part < count && count <= 16);
    let scenes = [
        ("desktop", false, 1664, 940),
        ("dock-edit-menu",false,1024,720),
        ("dock-smudge-menu",false,1366,768),
        ("dock-smudge-tablet-menu",true,1280,800),
        ("dock-tablet-layers-menu",true,1280,800),
        ("dock-float-layers-menu",true,896,620),
        ("dock-image-menu",false,1340,940),
        ("dock-window-menu",false,1152,648),
        ("dock-compact-menu",false,812,601),
        ("dock-narrow-menu",false,430,760),
        ("workspace-portrait",false,800,1200),
        ("workspace-wide",false,1024,1366),
        ("workspace-short",false,816,512),
        ("dock-gradients",false,1664,940),
        ("dock-patterns",false,1664,940),
        ("dock-info",false,1280,800),
        ("focus-layer",false,1280,800),
        ("focus-tablet",true,1280,800),
        ("portrait", true, 512, 850),
        ("brush-shelf", false, 1280, 800),
        ("brush-studio", false, 1280, 800),
        ("new-project", false, 1408, 832),
        ("new-portrait", true, 448, 780),
        ("network", false, 1344, 820),
        ("network-portrait", true, 448, 780),
        ("gallery", false, 1280, 800),
        ("gallery-portrait", true, 832, 1280),
        ("gallery-light", true, 1024, 640),
        ("gallery-list", false, 1280, 800),
        ("gallery-grid", true, 1280, 800),
        ("materials", false, 1344, 820),
        ("materials-portrait", true, 768, 1104),
        ("shortcuts", false, 1344, 820),
        ("settings", true, 1280, 800),
        ("creative-bar",true,1280,800),
        ("creative-tools",true,1280,800),
        ("creative-ellipse",true,1280,800),
        ("creative-parameters",true,1280,800),
        ("creative-perspective",true,1280,800),
        ("creative-kaleidoscope",true,1280,800),
        ("creative-navigator",true,1280,800),
        ("creative-portrait",true,800,1280),
        ("creative-compact",true,384,720),
        ("dock-brush-ribbon",true,1280,800),
        ("dock-brush-paper",true,460,820),
        ("dock-brush-fill",true,1280,800),
        ("dock-brush-bundle",true,1280,800),
        ("dock-brush-profile",true,420,760),
        ("dock-pad-cascade",true,1280,800),
        ("dock-portrait-cascade",true,384,720),
        ("dock-pad-selection",true,1280,800),
        ("dock-pad-actions",true,1280,800),
        ("dock-light-draw",true,1280,800),
        ("dock-light-edit",true,1280,800),
        ("dock-light-more",true,1280,800),
        ("dock-pad-small",true,380,720),
        ("dock-pad-view",true,1280,800),
        ("dock-float-tools",true,1280,800),
        ("dock-small",false,720,600),
        ("dock-narrow",false,388,790),
        ("dock-measure-menu",false,1440,900),
        ("dock-select-menu",false,1366,768),
        ("dock-full-strip",false,1920,1080),
        ("dock-precise",false,1440,880),
        ("dock-brush-left",false,1310,818),
        ("dock-precise-portrait",false,830,1102),
        ("creative-fx-shelf",true,1280,800),
        ("creative-fx-curves",true,1280,800),
        ("creative-fx-blur",true,1280,800),
        ("creative-fx-grade",true,1280,800),
        ("creative-fx-curves-portrait",true,384,720),
        ("creative-fx-grade-compact",true,384,720),
        ("creative-fx-band",true,910,520),
        ("generation-dock",false,1440,950),
        ("generation-params",false,1440,950),
        ("generation-board",false,1440,950),
        ("generation-detail",false,1440,950),
        ("generation-mix",false,1440,950),
        ("generation-protect",false,1440,950),
        ("generation-export",false,1440,950),
        ("generation-rat",false,1440,950),
        ("generation-account",false,1440,950),
        ("generation-portrait",true,800,1280),
        ("generation-queue",false,1440,950),
        ("creative-fill-linear",true,1280,800),
        ("creative-fill-radial",true,1280,800),
        ("creative-fill-sweep",true,1280,800),
        ("creative-fill-pattern",true,1280,800),
        ("creative-fill-menu",true,1280,800),
        ("creative-fill-stops",true,1280,800),
        ("creative-fill-solid",true,1280,800),
        ("creative-liquid",true,1280,800),
        ("creative-liquid-grid",true,1280,800),
        ("creative-compact-ellipse",true,384,720),
        ("creative-transform",true,1280,800),
        ("creative-anchor",true,1280,800),
        ("creative-distort",true,1280,800),
        ("creative-mesh",true,1280,800),
        ("creative-transform-menu",true,1280,800),
        ("creative-crop",true,1280,800),
        ("creative-resize",true,1280,800),
        ("creative-straighten",true,1280,800),
        ("creative-text",true,1280,800),
        ("creative-text-format",true,760,475),
        ("creative-text-size",true,1280,800),
        ("creative-text-input",true,800,1280),
        ("creative-select-ellipse",true,1280,800),
        ("creative-select-menu",true,1280,800),
        ("creative-select-fuzz",true,1280,800),
        ("creative-select-path",true,1280,800),
        ("creative-repeat-axis",true,1280,800),
        ("creative-repeat-path",true,1280,800),
        ("creative-repeat-stitch",true,1280,800),
        ("creative-repeat-tile",true,1280,800),
        ("creative-edit",true,1280,800),
        ("creative-clone",true,1280,800),
        ("creative-width",true,1280,800),
        ("creative-colour",true,1280,800),
        ("creative-layers",true,1280,800),
        ("tablet", true, 1280, 800),
        ("tablet-layers", true, 1280, 800),
        ("float", true, 1280, 800),
        ("sketch", true, 1280, 800),
        ("sketch-portrait", true, 832, 1180),
        ("sketch-colors", true, 1280, 800),
        ("sketch-brush-top", true, 1280, 800),
        ("sketch-strip", true, 1280, 800),
        ("sketch-strip-colors", true, 1280, 800),
        ("sketch-strip-colors-narrow", true, 412, 915),
        ("sketch-strip-brush", true, 1280, 800),
        ("sketch-strip-card", true, 1280, 800),
        ("sketch-strip-left", true, 1280, 800),
        ("sketch-strip-portrait", true, 560, 892),
        ("sketch-layer-card", true, 1280, 800),
        ("sketch-layer-portrait", true, 412, 915),
        ("sketch-layer-short", true, 915, 412),
        ("sketch-layer-more", true, 1280, 800),
        ("sketch-layer-more-short", true, 915, 412),
        ("sketch-layer-more-portrait", true, 412, 915),
        ("sketch-brush-bottom", true, 1280, 800),
        ("sketch-brush-short", true, 740, 384),
        ("sketch-colors-short", true, 800, 500),
        ("sketch-dial-size", true, 1280, 800),
        ("sketch-dial-strength", true, 752, 1200),
        ("sketch-dial-blend", true, 560, 892),
        ("sketch-compact", true, 482, 814),
        ("sketch-narrow", true, 340, 640),
        ("tablet-compact", true, 384, 720),
        ("light-left", false, 1280, 800),
        ("graphite", false, 1024, 680),
        ("floating-dock", false, 1536, 890),
        ("dual-view", false, 1664, 940),
        ("dual-tablet", true, 1280, 800),
        ("dual-float", true, 1280, 800),
        ("selection-desktop",false,1536,876),
        ("selection-portrait",true,768,1112),
        ("selection-refine",false,1472,880),
        ("selection-subject",true,768,1112),
        ("channels",false,1280,800),
        ("filter-workbench",false,1472,880),
        ("filter-portrait",true,768,1112),
        ("liquify-desktop",false,1420,862),
        ("liquify-portrait",true,772,1110),
        ("adjustment",false,1280,800),
        ("export-workbench",false,1472,880),
        ("export-portrait",true,768,1112),
        ("type-desktop",false,1472,880),
        ("crop",false,1472,880),
        ("perspective-portrait",true,768,1112),
        ("resize",false,1216,758),
        ("canvas",true,1216,760),
        ("proof-profile",false,1408,860),
        ("proof-points",true,768,1112),
        ("develop",false,1472,880),
        ("develop-portrait",true,768,1112),
        ("develop-camera",false,1280,800),
        ("develop-camera-portrait",true,600,1000),
        ("shape-library",false,1472,880),
        ("path-panel",true,768,1112),
        ("guide-panel",true,768,1112),
        ("mask-overlay",false,1318,828),
        ("paper-dialog",true,764,1076),
        ("layer-isolation",true,1180,836),
        ("actions",false,1352,855),
        ("actions-batch",true,765,1115),
        ("perspective",false,1430,896),
        ("perspective-tablet",true,795,1177),
        ("content-scale",false,1390,874),
        ("layer-style",false,1392,870),
        ("layer-style-tablet",true,805,1200),
        ("layer-style-library",true,1240,805),
        ("gradient-editor",true,1280,800),
        ("gradient-curve",true,1280,800),
        ("gradient-range",true,800,500),
        ("gradient-noise",true,805,1200),
        ("gradient-canvas",true,1280,800),
        ("gradient-solid",true,800,480),
        ("gradient-pattern",true,960,540),
        ("pattern-library",true,800,500),
        ("pattern-define",true,800,500),
        ("pattern-portrait",true,805,1200),
        ("bucket",false,1280,800),
        ("bucket-compact",true,800,500),
        ("bucket-tablet",true,805,1200),
        ("content-scale-tablet",true,805,1200),
        ("artboards",false,1390,867),
        ("slices-portrait",true,761,1103),
        ("frame-mask",true,1240,810),
        ("clone-sources",true,810,1080),
        ("layer-comps",false,1350,830),
        ("repair-lab",false,1366,900),
        ("clone-toolbar",true,1220,834),
        ("history-states",false,1270,816),
        ("measure-line",true,1220,834),
        ("history-options",true,768,1112),
        ("transform-desktop",false,1536,876),
        ("transform-portrait",true,768,1112),
        ("warp-grid",false,1408,840),
        ("gallery-iris",false,1280,800),
        ("gallery-iris-portrait",true,768,1112),
        ("gallery-lens",false,1472,880),
        ("matte",false,1472,880),
        ("type-portrait",true,768,1112),
    ];
    let mut readbacks = 0;
    let filtered = std::env::var_os("MOUSEDRAW_FRAME_SET").is_some();
    assert!(!filtered || count == 1);
    let expected = scenes.len().saturating_sub(part).div_ceil(count);
    for (name, android, w, h) in scenes.into_iter().skip(part).step_by(count) {
        if matches!(std::env::var("MOUSEDRAW_FRAME_SET").as_deref(), Ok("workspace"))
            && !matches!(name, "desktop" | "tablet" | "float" | "light-left" | "graphite" |
                "creative-tools" | "creative-portrait" | "portrait" | "dock-light-draw" | "tablet-layers")
            && !name.starts_with("sketch") {
            continue;
        }
        if matches!(std::env::var("MOUSEDRAW_FRAME_SET").as_deref(), Ok("menus"))
            && !(name.starts_with("dock-") && name.ends_with("-menu"))
            && !matches!(name,"desktop"|"dock-pad-actions"|"dock-pad-selection"|"dock-pad-small"
                              |"dock-pad-cascade"|"dock-portrait-cascade") {
            continue;
        }
        let session = tempfile::tempdir().unwrap();
        let mut d = desk(android, [w, h]);
        if name=="dock-edit-menu" { d.show_image_clipboard_fixture(); }
        d.materials = crate::materials::Shelf::new(session.path());
        if name.starts_with("pattern-")||name.starts_with("layer-style")||name.starts_with("gradient-"){
            d.data=session.path().to_path_buf();
        }
        if name.starts_with("sketch")||name.starts_with("dock-light-") {
            d.choose_layout(shell::Mode::Sketch);
        }
        if matches!(name, "float" | "dual-float" | "dock-float-tools" | "dock-float-layers-menu") {
            d.choose_layout(shell::Mode::Float);
        }
        if name == "light-left" {
            d.controls.left_handed = true;
            d.set_theme(shell::Theme::Light);
        }
        if name == "graphite" {
            d.set_theme(shell::Theme::Graphite);
        }
        if matches!(name, "gallery-light" | "gallery-grid") {
            d.set_theme(shell::Theme::Light);
        }
        d.backend = "Vulkan".into();
        assert!(gpu.composite);
        d.gpu_enabled = gpu.composite;
        let tex = gpu.device.create_texture(&wgpu::TextureDescriptor {
            label: Some("qa"),
            size: wgpu::Extent3d {
                width: w,
                height: h,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Rgba8Unorm,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
            view_formats: &[],
        });
        let tv = tex.create_view(&Default::default());
        // A push still tests every layout, gesture and resulting framebuffer.
        // Settle repeated widget and fade-in passes without rasterizing every
        // redundant full window on a CPU adapter. Always preserve texture
        // updates in order. Dispatch and PR checks render every iteration.
        let mut show=|gpu:&mut gpu::Gpu,d:&Desk,out:egui::FullOutput,meaningful:bool|{
            if !compact || meaningful || name.starts_with("generation-") || name.starts_with("dual-"){
                gpu.draw(&d.context,out,&tv,[w,h]);
                frames+=1;
            } else {
                for (id,delta) in &out.textures_delta.set{
                    gpu.renderer.update_texture(&gpu.device,&gpu.queue,*id,delta);
                }
                for id in out.textures_delta.free{gpu.renderer.free_texture(&id);}
                folded+=1;
            }
        };
        for i in 0..4 {
            let (out, _) = d.run(Duration::from_millis(16 * i));
            show(&mut gpu,&d,out,i==3);
        }
        let centre = d.view.screen(pos2(960., 540.));
        d.color = [172, 39, 66];
        d.brush_mut().size = 88.;
        for i in 0..=80 {
            let t = i as f32 / 80.;
            let p = d.view.screen(pos2(
                280. + 1360. * t,
                540. + (t * std::f32::consts::TAU).sin() * 234.,
            ));
            let phase = match i {
                0 => Phase::Down,
                80 => Phase::Up,
                _ => Phase::Move,
            };
            d.event(pointer(1, Source::Pen, phase, p.x, p.y, i * 4000));
        }
        d.finish_ink();
        assert!(d.editor.doc().stored_tiles()>5,"{name} cannot draw from {centre:?} in {:?}",d.view.rect);
        d.brush_open = name == "brush-shelf";
        d.catalogue.studio = name == "brush-studio";
        if name.starts_with("new-") {
            d.new_project_dialog();
        }
        d.lan.open = name.starts_with("network");
        match name {
            "gallery" => d.gallery.fixture(&d.context, 0, 0),
            "gallery-light" => d.gallery.fixture(&d.context, 0, 1),
            "gallery-portrait" => d.gallery.fixture(&d.context, 0, 2),
            "gallery-grid" => d.gallery.fixture(&d.context, 1, 1),
            "gallery-list" => d.gallery.fixture(&d.context, 2, 0),
            "materials" | "materials-portrait" => d.materials.fixture(&d.context),
            "creative-bar"=>d.creative_example(0),
            "creative-tools"=>d.creative_example(1),
            "creative-ellipse"=>d.creative_example(2),
            "creative-parameters"=>d.creative_example(3),
            "creative-perspective"=>d.creative_example(4),
            "creative-kaleidoscope"=>d.creative_example(5),
            "creative-navigator"=>d.creative_example(6),
            "creative-portrait"|"creative-compact"=>d.creative_example(1),
            "dock-brush-ribbon"=>d.ink_material_example(0),
            "dock-brush-paper"=>d.ink_material_example(10),
            "dock-brush-fill"=>d.ink_material_example(2),
            "dock-brush-bundle"=>d.bundle_example(false),
            "dock-brush-profile"=>d.bundle_example(true),
            "dock-pad-cascade"=>d.menu_example(8),
            "dock-portrait-cascade"=>d.menu_example(8),
            "dock-pad-selection"=>d.menu_example(0),
            "dock-pad-actions"=>d.menu_example(1),
            "dock-light-draw"=>d.menu_example(2),
            "dock-light-edit"=>d.menu_example(3),
            "dock-light-more"=>d.menu_example(4),
            "dock-pad-small"=>d.menu_example(5),
            "dock-pad-view"=>d.menu_example(6),
            "dock-float-tools"=>d.menu_example(7),
            "dock-small"=>{},
            "dock-narrow"=>{},
            "dock-smudge-menu"|"dock-smudge-tablet-menu"=>{
                if android { d.choose_layout(shell::Mode::Tablet); }
                d.select_tool(mousedraw_canvas::Tool::Smudge);
                let b = d.brush_mut();
                b.smudge_blur = 0.17;
                b.drag = 0.72;
                b.set_smudge_flow(0.86);
                b.sample_lower = true;
            }
            "dock-tablet-layers-menu" | "dock-float-layers-menu" => {
                if name == "dock-tablet-layers-menu" {
                    d.choose_layout(shell::Mode::Tablet);
                } else {
                    d.controls.left_handed = true;
                }
                for _ in 0..4 { d.editor.add_layer().unwrap(); }
                d.panel = true;
                d.shell.options.pad_layer_strip = true;
                assert!(d.pad_layer_strip());
            }
            "dock-measure-menu"=>{},
            "dock-select-menu"=>{},
            "dock-full-strip"=>{},
            "dock-precise"=>d.dock.toggle_color_editor(),
            "dock-brush-left"=>{ d.controls.left_handed=true; d.brush_open=true; },
            "dock-precise-portrait"=>d.dock.toggle_color_editor(),
            "creative-fx-shelf"=>d.tablet_fx_example(0),
            "creative-fx-curves"=>d.tablet_fx_example(1),
            "creative-fx-blur"=>d.tablet_fx_example(2),
            "creative-fx-grade"=>d.tablet_fx_example(3),
            "creative-fx-curves-portrait"=>d.tablet_fx_example(1),
            "creative-fx-grade-compact"=>d.tablet_fx_example(3),
            "creative-fx-band"=>d.tablet_fx_example(4),
            "generation-dock"=>d.ai_example(0),
            "generation-params"=>d.ai_example(1),
            "generation-board"=>d.ai_example(2),
            "generation-detail"=>d.ai_example(3),
            "generation-mix"=>d.ai_example(4),
            "generation-protect"=>d.ai_example(5),
            "generation-export"=>d.ai_example(6),
            "generation-rat"=>d.ai_example(7),
            "generation-account"=>d.ai_example(8),
            "generation-portrait"=>d.ai_example(9),
            "generation-queue"=>d.ai_example(10),
            "creative-fill-linear"=>d.creative_fill_example(0),
            "creative-fill-radial"=>d.creative_fill_example(1),
            "creative-fill-sweep"=>d.creative_fill_example(2),
            "creative-fill-pattern"=>d.creative_fill_example(3),
            "creative-fill-menu"=>d.creative_fill_example(4),
            "creative-fill-stops"=>d.creative_fill_example(5),
            "creative-fill-solid"=>d.creative_fill_example(6),
            "creative-liquid"=>d.creative_liquid_example(false),
            "creative-liquid-grid"=>d.creative_liquid_example(true),
            "creative-compact-ellipse"=>d.creative_example(2),
            "creative-transform"=>d.creative_transform_example(0),
            "creative-anchor"=>d.creative_transform_example(1),
            "creative-distort"=>d.creative_transform_example(2),
            "creative-mesh"=>d.creative_transform_example(3),
            "creative-transform-menu"=>d.creative_transform_example(4),
            "creative-crop"=>d.creative_page_example(268),
            "creative-resize"=>d.creative_page_example(60),
            "creative-straighten"=>d.creative_page_example(64),
            "creative-text"=>d.creative_text_example(0),
            "creative-text-format"=>d.creative_text_example(1),
            "creative-text-size"=>d.creative_text_example(2),
            "creative-text-input"=>d.creative_text_example(3),
            "creative-select-ellipse"=>d.creative_selection_example(0),
            "creative-select-menu"=>d.creative_selection_example(1),
            "creative-select-fuzz"=>d.creative_selection_example(2),
            "creative-select-path"=>d.creative_selection_example(3),
            "creative-repeat-axis"=>d.creative_repeat_example(0),
            "creative-repeat-path"=>d.creative_repeat_example(1),
            "creative-repeat-stitch"=>d.creative_repeat_example(2),
            "creative-repeat-tile"=>d.creative_repeat_example(3),
            "creative-edit"=>d.creative_example(11),
            "creative-clone"=>d.creative_example(7),
            "creative-width"=>d.creative_example(8),
            "creative-colour"=>d.creative_example(9),
            "creative-layers"=>d.creative_example(10),
            "settings" => {
                d.shell.settings = true;
                d.shell.settings_tab = 1;
            }
            "shortcuts" => d.shortcuts.settings(),
            "selection-desktop"|"selection-portrait"=>{
                d.editor.edit("选区",|doc|{
                    doc.selection=Some(mousedraw_canvas::Selection::rectangle(doc.dimensions(),[381,270],[1433,792]));
                    Ok(())
                }).unwrap();
                assert!(d.run_command(271));
            }
            "workspace-portrait"|"workspace-wide"=>{d.workspace_example();}
            "channels"=>{d.channel_example(true);assert!(d.run_command(354));}
            "dock-patterns"=>{d.channel_example(false);d.dock_example(name);}
            "selection-subject"|"selection-refine"=>{
                d.editor.edit("选区",|doc|{
                    doc.selection=Some(mousedraw_canvas::Selection::rectangle(doc.dimensions(),[418,220],[1524,848]));
                    Ok(())
                }).unwrap();
                assert!(d.run_command(if name=="selection-refine"{189}else{186}));
            }
            "liquify-desktop"|"liquify-portrait"=>{assert!(d.run_command(284));}
            "filter-workbench"|"filter-portrait"=>{assert!(d.run_command(319));}
            "adjustment"=>{assert!(d.run_command(79));}
            "export-workbench"|"export-portrait"=>{assert!(d.run_command(9));}
            "type-desktop"|"type-portrait"=>d.typography_example(),
            "crop"=>d.page_example(62),
            "perspective-portrait"=>d.page_example(63),
            "resize"=>d.page_example(60),
            "canvas"=>d.page_example(61),
            "proof-profile"=>{assert!(d.run_command(397));}
            "proof-points"=>{assert!(d.run_command(398));}
            "develop"|"develop-portrait"=>{assert!(d.run_command(287));}
            "develop-camera"|"develop-camera-portrait"=>{
                let bytes=crate::camera_fixture::dng(6);
                let picture=mousedraw_interchange::from_bytes(&bytes,96<<20,&mousedraw_workset::Context::standalone()).unwrap();
                d.editor=mousedraw_canvas::Editor::new(picture.doc);
                assert!(d.run_command(287));
            }
            "shape-library"=>{assert!(d.run_command(106));}
            "path-panel"=>{assert!(d.run_command(413));}
            "guide-panel"=>d.guide_example(),
            "repair-lab"=>{
                d.editor.edit("合成目标",|doc|{
                    doc.selection=Some(mousedraw_canvas::Selection::rectangle(doc.dimensions(),[904,490],[1024,585]));
                    Ok(())
                }).unwrap();
                assert!(d.retouch_command(44));
            }
            "paper-dialog"=>{assert!(d.run_command(98));}
            "layer-isolation"=>{
                d.editor.add_layer().unwrap();d.editor.add_layer().unwrap();
                d.set_action_layers(&[1,3]);assert!(d.run_command(138));assert!(d.run_command(183));
            }
            "mask-overlay"=>{
                d.editor.edit("合成蒙版",|doc|{
                    let size=doc.dimensions();
                    let mask=mousedraw_canvas::Selection::rectangle(size,[372,145],[1362,850]);
                    mask.install_mask(doc.active_mut());doc.edit_mask=true;Ok(())
                }).unwrap();
                assert!(d.run_command(131));assert!(d.inspecting_mask());
            }
            "actions"=>{assert!(d.run_command(401));}
            "actions-batch"=>{assert!(d.run_command(405));}
            "perspective"|"perspective-tablet"=>{
                d.editor.edit("建立平面",|doc|{
                    let mut book=mousedraw_filters::perspective::Book::default();
                    book.add(doc.dimensions(),None)?;book.store(doc)
                }).unwrap();
                assert!(d.run_command(286));
            }
            "layer-style"|"layer-style-tablet"=>{
                use mousedraw_style::{Kind,Style};
                let mut style=Style::default();
                for k in [Kind::DropShadow,Kind::GradientOverlay,Kind::Stroke,Kind::Bevel]{style.add(k).unwrap();}
                d.editor.edit("图层样式",|doc|mousedraw_canvas::style::write(doc.active_mut(),&style)).unwrap();
                assert!(d.layer_style());d.styles.select_effect(if name=="layer-style"{2}else{0});
            }
            "layer-style-library"=>{assert!(d.run_command(310));}
            n if n.starts_with("dock-")=>d.dock_example(n),
            "focus-layer"|"focus-tablet"=>{
                d.editor.add_layer().unwrap();
                d.editor.edit("测试色块",|doc|{
                    let w=doc.width;
                    for y in 340..740{
                        let mut x=760;
                        while x<1160{
                            let tile=doc.active_mut().pixels.row_mut(x,y,w);
                            let n=tile.len().min((1160-x)as usize);
                            tile[..n].fill([13700,31121,48231,65535]);
                            x+=n as u32;
                        }
                    }
                    Ok(())
                }).unwrap();
                d.toggle_layer_view();
                d.dock.show_fade_controls();
                if android{d.panel=true;}
            }
            "pattern-define"=>{assert!(d.run_command(102));}
            "pattern-library"|"pattern-portrait"=>{assert!(d.run_command(103));}
            n if n.starts_with("gradient-")=>d.gradient_example(n),
            "bucket"|"bucket-tablet"|"bucket-compact"=>d.bucket_example(),
            "content-scale"|"content-scale-tablet"=>{assert!(d.run_command(52));}
            "artboards"=>d.zones_example(169),
            "slices-portrait"=>d.zones_example(66),
            "frame-mask"=>d.zones_example(170),
            "layer-comps"=>{assert!(d.run_command(407));}
            "clone-sources"=>{assert!(d.run_command(296));}
            "clone-toolbar"=>{assert!(d.run_command(275));}
            "measure-line"=>d.measure_example(),
            "history-states"=>{assert!(d.run_command(317));}
            "history-options"=>{assert!(d.run_command(382));}
            "transform-desktop"|"transform-portrait"=>d.geometry_example(45),
            "warp-grid"=>d.geometry_example(49),
            "gallery-iris"|"gallery-iris-portrait"=>{assert!(d.run_command(349));}
            "gallery-lens"=>{assert!(d.run_command(353));}
            "matte"=>{assert!(d.run_command(147));}
            "sketch-strip-colors" | "sketch-strip-colors-narrow" | "sketch-strip-brush" => {
                d.editor.add_layer().unwrap();
                d.sketch_strip_example(false);
                if name == "sketch-strip-brush" {
                    d.brush_open = true;
                } else {
                    d.dock.color_page(373);
                    d.shell.palette = true;
                }
            }
            "sketch-strip" | "sketch-strip-card" | "sketch-strip-left" | "sketch-strip-portrait" => {
                d.controls.left_handed = name == "sketch-strip-left";
                d.editor.add_layer().unwrap();
                d.editor.add_layer().unwrap();
                d.sketch_strip_example(name != "sketch-strip");
            }
            "sketch-layer-card"
            | "sketch-layer-portrait"
            | "sketch-layer-short"
            | "sketch-layer-more"
            | "sketch-layer-more-short"
            | "sketch-layer-more-portrait" => d.sketch_layer_example(name.starts_with("sketch-layer-more")),
            "sketch-dial-blend" => d.select_tool(mousedraw_canvas::Tool::Smudge),
            "sketch-brush-top" | "sketch-brush-bottom" | "sketch-brush-short" => {
                d.brush_open = true;
                if name != "sketch-brush-top" {
                    d.shell.options.header = Some([0.5, 1.]);
                }
            }
            "sketch-colors" | "sketch-colors-short" => {
                d.dock.color_page(373);
                d.shell.palette = true;
            }
            "tablet-layers" => {
                d.editor.add_layer().unwrap();
                d.panel = true;
            }
            "floating-dock" => d.shell.options.overlay = true,
            "dual-view" | "dual-tablet" | "dual-float" => {
                d.keep_current();
                let copy = d.editor.doc().clone();
                d.open_generated(copy, "局部观察".into());
                d.tick_tabs();
                assert!(d.run_command(if name == "dual-view" {
                    20
                } else if name == "dual-float" {
                    18
                } else {
                    17
                }));
                assert!(d.projects.tabs_ui.visible_key().is_some());
            }
            _ => {}
        }
        d.event(pointer(1, Source::Pen, Phase::Leave, 0., 0., 345000));
        let modal = !matches!(
            name,
            "desktop"
                | "portrait"
                | "tablet"
                | "float"
                | "sketch"
                | "sketch-portrait"
                | "tablet-compact"
                | "light-left"
                | "graphite"
        );
        let end=if modal {17}else{8};
        let drawn_revision = d.editor.revision();
        for i in 5..end {
            if name.starts_with("sketch-dial-") && matches!(i, 6 | 7) {
                let ring = if name == "sketch-dial-size" {
                    d.shell.adjust.size_center()
                } else {
                    d.shell.adjust.strength_center()
                }.expect("missing sketch dial") * d.ppp;
                let phase = if i == 6 { Phase::Down } else { Phase::Up };
                d.event(pointer(91, Source::Finger, phase, ring.x, ring.y, 350000 + 16000 * i));
            }
            if name=="dock-measure-menu"{d.strip_example(261,i);}
            if name=="dock-select-menu"{d.strip_example(272,i);}
            match name {
                "dock-smudge-menu" | "dock-smudge-tablet-menu" => d.desktop_menu_example("涂抹混合", i),
                "dock-edit-menu" => d.desktop_menu_example("编辑", i),
                "dock-image-menu" => d.desktop_menu_example("图像", i),
                "dock-window-menu" => d.desktop_menu_example("窗口", i),
                "dock-compact-menu" | "dock-narrow-menu" => d.desktop_menu_example("工作台菜单", i),
                _=>{}
            }
            gpu.refine.register(&gpu.device,&mut gpu.renderer,&mut d);
            let (out, _) = d.run(Duration::from_millis(i * 16));
            gpu.refine.stage(&d);
            show(&mut gpu,&d,out,i==5||i+1==end||i==8&&name.ends_with("-menu"));
            if name.starts_with("sketch-dial-") {
                std::thread::sleep(Duration::from_millis(8));
            }
            if d.brush_open || d.catalogue.studio || name.starts_with("export-") || name.starts_with("selection-")
                || name.starts_with("filter-") || name.starts_with("gallery-iris") || matches!(name,"gallery-lens"|"matte") || matches!(name,"adjustment"|"channels") {
                std::thread::sleep(Duration::from_millis(24));
            }
            if name.starts_with("dual-") {
                if i == 6 {
                    let anchor = d.view.rect.center();
                    d.view.gesture(anchor, anchor, 2., 0.12);
                }
                std::thread::sleep(Duration::from_millis(16));
            }
        }
        if name.starts_with("sketch-dial-") {
            assert!(d.shell.adjust.modal(), "{name} did not open");
            assert_eq!(d.editor.revision(), drawn_revision);
            let rect = d.context.data_mut(|m| m.get_temp::<egui::Rect>(egui::Id::new("sketch-dial-window"))).unwrap();
            assert!(d.context.screen_rect().contains_rect(rect), "{name} clipped {rect:?}");
        }
        let await_effect=name.starts_with("creative-fx-")||name.starts_with("creative-liquid")||name.starts_with("liquify-")||name.starts_with("proof-")||name.starts_with("gallery-iris")||matches!(name,"gallery-lens"|"matte"|"filter-workbench"|"filter-portrait"|"develop"|"develop-portrait"|"develop-camera"|"develop-camera-portrait");
        if name.starts_with("generation-")||name.starts_with("creative-fill-")||name.starts_with("creative-select-")||matches!(name,"dock-patterns"|"channels")||matches!(name,"perspective"|"perspective-tablet")||name.starts_with("layer-style")||name.starts_with("gradient-")||name.starts_with("pattern-")||name.starts_with("bucket")||name.starts_with("content-scale")||await_effect||name=="frame-mask"||name=="repair-lab"||name=="layer-comps"||matches!(name,"selection-subject"|"selection-refine"|"export-workbench"){
            let timeout=std::time::Instant::now()+Duration::from_secs(30);
            let mut tick=17;
            loop{
                let ready=if name.starts_with("generation-"){d.ai_ready()}else if name.starts_with("creative-fill-"){d.creative_fill_ready()}else if name.starts_with("creative-select-"){Ok(d.creative_selection_ready())}else if name=="dock-patterns"{d.patterns.quick_ready().and_then(|p|d.selections.channel_ready().map(|q|q&&p))}else if name=="channels"{d.selections.channel_ready()}else if matches!(name,"perspective"|"perspective-tablet"){d.retouch.perspective_preview_ready()}else if name.starts_with("layer-style"){d.styles.preview_ready()}else if name.starts_with("gradient-"){d.gradient.preview_ready()}else if name.starts_with("pattern-"){d.patterns.preview_ready()}else if name.starts_with("bucket"){d.bucket.preview_ready()}else if name.starts_with("content-scale"){d.scaling.preview_ready()}else if name=="frame-mask"{d.frame_mask_ready()}else if name=="layer-comps"{d.history_tools.comp_ready()}else if name=="repair-lab"{d.retouch.repair_preview_ready()}else if await_effect{d.filters.preview_ready()}else if name=="export-workbench"{d.interchange.preview_ready()}else{d.selections.preview_ready()};
                if ready.unwrap_or_else(|err|panic!("{name}: {err}")){break;}
                assert!(std::time::Instant::now()<timeout,"{name} preview never completed");
                std::thread::sleep(Duration::from_millis(50));
                gpu.refine.register(&gpu.device,&mut gpu.renderer,&mut d);
                let (out,_)=d.run(Duration::from_millis(tick*16));
                gpu.refine.stage(&d);
                gpu.draw(&d.context,out,&tv,[w,h]);
                tick+=3;
            }
        }
        // Host readback buffers require aligned row strides even for odd-sized tablet windows.
        let pitch=(w*4).next_multiple_of(wgpu::COPY_BYTES_PER_ROW_ALIGNMENT);
        let buf = gpu.device.create_buffer(&wgpu::BufferDescriptor {
            label: None,
            size: u64::from(pitch)*u64::from(h),
            usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
            mapped_at_creation: false,
        });
        let mut enc = gpu.device.create_command_encoder(&Default::default());
        enc.copy_texture_to_buffer(
            tex.as_image_copy(),
            wgpu::TexelCopyBufferInfo {
                buffer: &buf,
                layout: wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(pitch),
                    rows_per_image: Some(h),
                },
            },
            tex.size(),
        );
        gpu.queue.submit([enc.finish()]);
        let (tx, rx) = std::sync::mpsc::channel();
        buf.slice(..).map_async(wgpu::MapMode::Read, move |ok| {
            tx.send(ok).unwrap();
        });
        gpu.device.poll(wgpu::Maintain::Wait);
        rx.recv().unwrap().unwrap();
        let bytes = buf.slice(..).get_mapped_range();
        let mut file =
            std::io::BufWriter::new(std::fs::File::create(format!("{name}.ppm")).unwrap());
        writeln!(file, "P6\n{w} {h}\n255").unwrap();
        for row in bytes.chunks_exact(pitch as usize){
            for p in row[..(w*4) as usize].chunks_exact(4){file.write_all(&p[..3]).unwrap();}
        }
        file.flush().unwrap();
        readbacks += 1;
        if modal {
            continue;
        }
        let idx = centre.y.round() as usize*pitch as usize+centre.x.round() as usize*4;
        let rgb = &bytes[idx..idx + 3];
        assert!(
            rgb[0] > 140 && rgb[0] < 190 && rgb[1] < 60,
            "unpainted centre {rgb:?}"
        );
        assert!(
            bytes.chunks_exact(pitch as usize)
                .flat_map(|row|row[..(w*4) as usize].chunks_exact(4))
                .filter(|p| p[0] > 250 && p[1] > 250 && p[2] > 250)
                .count()
                > (w * h / 20) as usize
        );
    }
    assert!(readbacks > 0);
    if !filtered {
        assert_eq!(readbacks, expected);
    }
    println!("UI part {}/{} checked {} scenes", part + 1, count, readbacks);
    println!("UI settle passes rendered {frames}, coalesced {folded}. All final images read back.");
}
