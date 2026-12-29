//! Real Vulkan/DX12 test. Inputs are analytic marks and tiny synthetic planes.
use egui::{Context,Painter,Pos2,Rect,pos2};
use egui_wgpu::{Renderer,ScreenDescriptor};
use mousedraw_canvas::{Brush,Depth,Document,Editor,InkPoint,StrokeSpec,Tool};
use mousedraw_ink::{DualMode,DualTip,Texture,TipSequence,TipShape};
use mousedraw_preview::{install,paint_dabs,trim};

const N:u32=64;
const FORMAT:wgpu::TextureFormat=wgpu::TextureFormat::Rgba8Unorm;
const VIEW:[Pos2;4]=[pos2(0.,0.),pos2(64.,0.),pos2(64.,64.),pos2(0.,64.)];

struct TestGpu {
    ctx:Context,
    device:wgpu::Device,
    queue:wgpu::Queue,
    renderer:Renderer,
    texture:wgpu::Texture,
}

impl TestGpu {
    async fn new()->Self {
        let instance=wgpu::Instance::new(&wgpu::InstanceDescriptor {
            backends:wgpu::Backends::VULKAN|wgpu::Backends::DX12,..Default::default()
        });
        let adapter=instance.request_adapter(&wgpu::RequestAdapterOptions::default()).await
            .expect("test requires a Vulkan or DX12 adapter");
        let (device,queue)=adapter.request_device(&wgpu::DeviceDescriptor {
            label:Some("Preview verification"),
            required_features:wgpu::Features::empty(),
            required_limits:wgpu::Limits::downlevel_defaults().using_resolution(adapter.limits()),
            memory_hints:wgpu::MemoryHints::MemoryUsage,
        },None).await.unwrap();
        let mut renderer=Renderer::new(&device,FORMAT,None,1,false);
        install(&mut renderer,&device,FORMAT);
        let texture=device.create_texture(&wgpu::TextureDescriptor {
            label:Some("Test output"),
            size:wgpu::Extent3d {width:N,height:N,depth_or_array_layers:1},
            mip_level_count:1,sample_count:1,dimension:wgpu::TextureDimension::D2,
            format:FORMAT,usage:wgpu::TextureUsages::RENDER_ATTACHMENT|wgpu::TextureUsages::COPY_SRC,
            view_formats:&[],
        });
        Self {ctx:Context::default(),device,queue,renderer,texture}
    }

    fn draw(&mut self, paint:impl Fn(&Painter)) -> Vec<[u8;4]> {
        let raw=egui::RawInput {
            screen_rect:Some(Rect::from_min_max(VIEW[0],VIEW[2])),..Default::default()
        };
        let frame=self.ctx.run(raw,|ctx|paint(&ctx.layer_painter(egui::LayerId::background())));
        let screen=ScreenDescriptor {size_in_pixels:[N,N],pixels_per_point:frame.pixels_per_point};
        let jobs=self.ctx.tessellate(frame.shapes,frame.pixels_per_point);
        for (id,change) in frame.textures_delta.set {
            self.renderer.update_texture(&self.device,&self.queue,id,&change);
        }
        let view=self.texture.create_view(&Default::default());
        let buffer=self.device.create_buffer(&wgpu::BufferDescriptor {
            label:None,size:u64::from(4*N*N),usage:wgpu::BufferUsages::COPY_DST|wgpu::BufferUsages::MAP_READ,
            mapped_at_creation:false,
        });
        let mut encoder=self.device.create_command_encoder(&Default::default());
        let early=self.renderer.update_buffers(&self.device,&self.queue,&mut encoder,&jobs,&screen);
        {
            let pass=encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label:Some("Read preview over transparent black"),
                color_attachments:&[Some(wgpu::RenderPassColorAttachment {
                    view:&view,resolve_target:None,
                    ops:wgpu::Operations {
                        load:wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT),store:wgpu::StoreOp::Store,
                    },
                })],
                depth_stencil_attachment:None,timestamp_writes:None,occlusion_query_set:None,
            });
            self.renderer.render(&mut pass.forget_lifetime(),&jobs,&screen);
        }
        encoder.copy_texture_to_buffer(self.texture.as_image_copy(),wgpu::TexelCopyBufferInfo {
            buffer:&buffer,
            layout:wgpu::TexelCopyBufferLayout {offset:0,bytes_per_row:Some(4*N),rows_per_image:Some(N)},
        },self.texture.size());
        self.queue.submit(early.into_iter().chain([encoder.finish()]));
        let (tx,rx)=std::sync::mpsc::channel();
        buffer.slice(..).map_async(wgpu::MapMode::Read,move|result|tx.send(result).unwrap());
        self.device.poll(wgpu::Maintain::Wait);
        rx.recv().unwrap().unwrap();
        let bytes=buffer.slice(..).get_mapped_range();
        bytemuck::cast_slice(&bytes[..]).to_vec()
    }
}

fn blank() -> Document {
    let mut doc=Document::new(N,N,Depth::Sixteen).unwrap();
    doc.paper=None;
    doc
}

fn spec(brush:Brush) -> StrokeSpec {
    StrokeSpec {
        brush:brush.normalized(),tool:Tool::Brush,
        color:[65535,257*36,257*117,65535],seed:0x921a_33f0_8765_4421,
    }
}

// Compare associated display values against the live, unquantized tile.
// The authority uses integer 16-bit compositing; the overlay uses float16.
fn compare(gpu:&mut TestGpu,brush:Brush) {
    let spec=spec(brush);
    let mut editor=Editor::new(blank());
    assert!(editor.begin(spec.clone()));
    let dabs=editor.push(InkPoint::new(31.5,34.5,0.77,1000));
    assert_eq!(dabs.len(),1);
    let bytes=gpu.draw(|p|paint_dabs(p,&spec,editor.doc(),VIEW,&[],&dabs,&[]));
    let mut painted=0;
    for y in 0..N {
        for x in 0..N {
            let [r,g,b,a]=editor.doc().active_layer().pixels.pixel(x,y);
            let expected=[r,g,b,65535].map(|v| {
                (f64::from(v)*f64::from(a)/(65535.*257.)).round() as u8
            });
            let actual=bytes[(y*N+x) as usize];
            if a!=0 {painted+=1;}
            for i in 0..4 {
                assert!(expected[i].abs_diff(actual[i])<=3,
                    "{:?} at ({x},{y}) expected {expected:?}, observed {actual:?}",spec.brush.shape);
            }
        }
    }
    assert!(painted>8);
}

#[test]
#[ignore="requires a GPU or the CI Vulkan software adapter"]
fn sampled_brush_heads_follow_canonical_ink_and_do_not_reapply_visible_flow() {
    let mut gpu=pollster::block_on(TestGpu::new());
    let base=Brush {
        size:35.,ratio:0.62,angle:0.48,hardness:0.72,
        pressure_opacity:true,opacity:0.72,flow:0.79,head_depth:0.24,
        ..Default::default()
    };
    for shape in [TipShape::Round, TipShape::Rectangle, TipShape::Diamond, TipShape::Pixel] {
        compare(&mut gpu,Brush {shape,..base.clone()});
    }
    let alpha=Texture::new(3,2,vec![30000,65535,6000,5000,21000,65535]).unwrap();
    let color=Texture::colored(2,2,vec![
        [65535,0,0,65535],[0,65535,0,0],[0,0,65535,23679],[20000;4],
    ]).unwrap();
    compare(&mut gpu,Brush {
        tip:Some(alpha.clone()),texture:Some(alpha.clone()),texture_scale:1.32,
        texture_angle:1.07,texture_strength:0.8,grain:0.45,..base.clone()
    });
    compare(&mut gpu,Brush {
        tip:Some(color.clone()),
        dual:Some(DualTip {
            shape:TipShape::Diamond,tip:Some(alpha.clone()),angle:0.1,mode:DualMode::Hard,
            offset_x:0.1,strength:0.68,..Default::default()
        }),
        ..base.clone()
    });

    // The second callback sees one already visible impression. Replaying
    // that cap and the continuation must match drawing both at once.
    let doc=blank();
    let spec=spec(Brush {
        pressure_size:false,hardness:1.,flow:0.65,opacity:0.48,
        shape:TipShape::Rectangle,ratio:0.6,angle:0.7,
        sequence:Some(TipSequence {tips:vec![alpha,color],..Default::default()}),
        ..base
    });
    let mut editor=Editor::new(doc.clone());
    assert!(editor.begin(spec.clone()));
    let first=editor.push(InkPoint::new(28.5,31.5,1.,1000))[0];
    let next=mousedraw_ink::Dab {x:39.5,..first};
    let one=gpu.draw(|p|paint_dabs(p,&spec,&doc,VIEW,&[],&[first,next],&[]));
    let two=gpu.draw(|p| {
        paint_dabs(p,&spec,&doc,VIEW,&[],&[first],&[]);
        paint_dabs(p,&spec,&doc,VIEW,&[first],&[next],&[]);
    });
    assert!(one.iter().any(|p|p[3]>50));
    assert!(one.iter().zip(&two).all(|(a,b)|(0..4).all(|c|a[c].abs_diff(b[c])<=2)));

    // Reflect the paper and vary sequence, crop, flow and prediction.
    trim(&mut gpu.renderer);
    let next=mousedraw_ink::Dab {tip_index:1,x:1.5,y:32.,..first};
    let corners=[pos2(54.,4.),pos2(22.,4.),pos2(22.,36.),pos2(54.,36.)];
    let reflected=gpu.draw(|p|paint_dabs(p,&spec,&doc,corners,&[],&[next],&[]));
    let prediction=gpu.draw(|p|paint_dabs(p,&spec,&doc,corners,&[],&[],&[next]));
    let alpha_sum=|pixels:&[[u8;4]]|pixels.iter().map(|p|u32::from(p[3])).sum::<u32>();
    assert!(alpha_sum(&prediction)>0 && alpha_sum(&prediction)<alpha_sum(&reflected));
    for (i,p) in reflected.iter().enumerate() {
        if p[3]!=0 {
            let x=i%64;
            let y=i/64;
            assert!((22..54).contains(&x) && (4..36).contains(&y));
        }
    }
}
