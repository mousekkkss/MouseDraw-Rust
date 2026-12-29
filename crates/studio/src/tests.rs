use super::*;
use egui::pos2;
use mousedraw_canvas::sample;
use std::time::Duration;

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
fn burst_queued_while_previous_stroke_seals_keeps_order() {
    let mut d=desk(false,[1280,800]);
    settle(&mut d);
    for n in 0..17 {
        d.color=[n*15,8,10];
        let ts=u64::from(n)*30000;
        d.event(pointer(1,Source::Pen,Phase::Down,410.,380.,ts));
        for i in 1..=48{
            d.event(pointer(1,Source::Pen,Phase::Move,410.+i as f32,380.,ts+i*500));
        }
        let phase=if n==6||n==16{Phase::Cancel}else{Phase::Up};
        d.event(pointer(1,Source::Pen,phase,458.,380.,ts+25000));
    }
    d.finish_ink();
    assert_eq!(d.editor.history().count(),15);
    assert_eq!(d.paint.committed,15);
    assert_eq!(d.paint.backlog(),0);
    let p=d.view.document(pos2(440.,380.));
    let c=sample(d.editor.doc(),p.x as u32,p.y as u32,false);
    assert_eq!(c[0],225*257);
    for _ in 0..15{assert!(d.editor.undo());}
    assert_eq!(d.editor.doc().stored_tiles(),0);
}

#[test]
#[ignore="requires Vulkan software adapter in CI"]
fn offscreen_preview_respects_clipping_and_coverage(){
    use mousedraw_preview::{Point,paint,paint_clipped};
    let mut gpu=pollster::block_on(gpu::Gpu::offscreen()).unwrap();
    let tex=gpu.device.create_texture(&wgpu::TextureDescriptor{
        label:Some("preview check"),size:wgpu::Extent3d{width:256,height:128,depth_or_array_layers:1},mip_level_count:1,sample_count:1,dimension:wgpu::TextureDimension::D2,format:wgpu::TextureFormat::Rgba8Unorm,usage:wgpu::TextureUsages::RENDER_ATTACHMENT|wgpu::TextureUsages::COPY_SRC,view_formats:&[],
    });
    let tv=tex.create_view(&Default::default());
    let ctx=egui::Context::default();
    let bounds=egui::Rect::from_min_size(egui::Pos2::ZERO,egui::vec2(256.,128.));
    let out=ctx.run(egui::RawInput{screen_rect:Some(bounds),..Default::default()},|ctx|{
        let painter=ctx.layer_painter(egui::LayerId::background());
        painter.rect_filled(bounds,0.,egui::Color32::WHITE);
        let p=|x,y|Point{x,y,radius:8.,opacity:1.};
        paint(&painter,&[p(30.,32.),p(90.,32.),p(30.,32.)],[0,0,0,128],1.);
        paint(&painter,&[p(190.,32.)],[255,0,0,255],1.);
        paint(&painter,&[p(15.,62.)],[0,0,0,128],1.);
        mousedraw_preview::paint_tail(&painter,&[p(15.,62.),p(75.,62.)],[0,0,0,128],1.,
            [bounds.left_top(),bounds.right_top(),bounds.right_bottom(),bounds.left_bottom()]);
        paint_clipped(&painter,&[p(10.,90.),p(240.,90.)],[0,50,255,255],1.,
            [pos2(128.,55.),pos2(160.,90.),pos2(128.,125.),pos2(96.,90.)]);
    });
    gpu.draw(&ctx,out,&tv,[256,128]);
    let buf=gpu.device.create_buffer(&wgpu::BufferDescriptor{label:None,size:256*128*4,usage:wgpu::BufferUsages::COPY_DST|wgpu::BufferUsages::MAP_READ,mapped_at_creation:false});
    let mut enc=gpu.device.create_command_encoder(&Default::default());
    enc.copy_texture_to_buffer(tex.as_image_copy(),wgpu::TexelCopyBufferInfo{
        buffer:&buf,layout:wgpu::TexelCopyBufferLayout{offset:0,bytes_per_row:Some(1024),rows_per_image:Some(128)}
    },tex.size());
    gpu.queue.submit([enc.finish()]);
    let (tx,rx)=std::sync::mpsc::channel();
    buf.slice(..).map_async(wgpu::MapMode::Read,move|ok|{tx.send(ok).unwrap();});
    gpu.device.poll(wgpu::Maintain::Wait);
    rx.recv().unwrap().unwrap();
    let bytes=buf.slice(..).get_mapped_range();
    let at=|x:usize,y:usize|&bytes[(256*y+x)*4..(256*y+x)*4+4];
    assert!((125..=130).contains(&at(55,32)[0]),"overdraw {:?}",at(55,32));
    assert_eq!(at(190,32),[255,0,0,255]);
    for x in [15,20,40,60]{assert!((125..=130).contains(&at(x,62)[0]),"join {x} {:?}",at(x,62));}
    assert_eq!(at(128,90),[0,50,255,255]);
    assert_eq!(at(72,90),[255;4]);
    assert_eq!(at(190,90),[255;4]);
}

#[test]
#[ignore = "requires Vulkan software adapter in CI"]
fn offscreen_draw_and_readback() {
    use std::io::Write;
    let mut gpu = pollster::block_on(gpu::Gpu::offscreen()).unwrap();
    println!("Offscreen adapter: {}", gpu.label);
    for (name, android, w, h) in [("desktop", false, 1280, 800), ("portrait", true, 512, 850)] {
        let mut d = desk(android, [w, h]);
        d.backend = "Vulkan".into();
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
        for i in 0..4 {
            let (out, _) = d.run(Duration::from_millis(16 * i));
            gpu.draw(&d.context, out, &tv, [w, h]);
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
        assert!(d.editor.doc().stored_tiles() > 5);
        for i in 5..8 {
            let (out, _) = d.run(Duration::from_millis(i * 16));
            gpu.draw(&d.context, out, &tv, [w, h]);
        }
        let buf = gpu.device.create_buffer(&wgpu::BufferDescriptor {
            label: None,
            size: 4 * w as u64 * h as u64,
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
                    bytes_per_row: Some(w * 4),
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
        for p in bytes.chunks_exact(4) {
            file.write_all(&p[..3]).unwrap();
        }
        file.flush().unwrap();
        let idx = (centre.y.round() as usize * w as usize + centre.x.round() as usize) * 4;
        let rgb = &bytes[idx..idx + 3];
        assert!(
            rgb[0] > 140 && rgb[0] < 190 && rgb[1] < 60,
            "unpainted centre {rgb:?}"
        );
        assert!(
            bytes
                .chunks_exact(4)
                .filter(|p| p[0] > 250 && p[1] > 250 && p[2] > 250)
                .count()
                > (w * h / 20) as usize
        );
    }
}
