//! Run explicitly on a real or software adapter. Compare the application
//! callback with retained atlas pages against the same pose, same LOD and
//! all pages discarded. Flat fields and known marks provide independent
//! oracles so a shared clamp/sampling defect cannot hide behind equality.
use super::*;
use crate::{View,gpu::Gpu,paint::Paint};
mod adaptive;
mod handoff;
use egui::{Color32,Pos2,Rect,pos2,vec2};
use mousedraw_canvas::{Blend,Editor,Layer,Tiles};
use mousedraw_composite_gpu as gpu;
use mousedraw_workset::Context;

const FRAME:[u32;2]=[384,224];
const SHEET:[u32;2]=[397,269];
const BACKGROUND:[u8;4]=[144,32,167,255];
const BUDGET:u64=64<<20;
const FORMAT:wgpu::TextureFormat=wgpu::TextureFormat::Rgba8Unorm;

#[derive(Default)]
struct Track{
    ctx:egui::Context,
    nav:gpu::Navigation,
}
impl Track{
    fn frame(&mut self,doc:&Document,view:&View,moving:bool,ink:Option<(&Paint,bool)>)->egui::FullOutput{
        self.ctx.run(egui::RawInput{screen_rect:Some(view.rect),..Default::default()},|ctx|{
            let p=ctx.layer_painter(egui::LayerId::background());
            let [r,g,b,_]=BACKGROUND;
            p.rect_filled(view.rect,0.,Color32::from_rgb(r,g,b));
            let corners=view.corners(Pos2::ZERO,view.size.to_pos2());
            let complete=if moving{
                self.nav.paint(&p,doc,corners,BUDGET,Some(view.rect.center()),None)
            }else{
                self.nav=Default::default();
                gpu::paint_budgeted(&p,doc,corners,BUDGET,None)
            };
            assert!(complete,"software fallback would invalidate this comparison");
            if let Some((paint,predict))=ink{
                paint.paint(&p,view,doc,predict,120.,None);
            }
        })
    }
}

struct Pair{
    device:Gpu,
    other:egui_wgpu::Renderer,
    kept:Track,
    full:Track,
    tex:wgpu::Texture,
    view:wgpu::TextureView,
    read:wgpu::Buffer,
}
impl Pair{
    fn new()->Self{
        let device=pollster::block_on(Gpu::offscreen()).unwrap();
        assert!(device.composite);
        let mut other=egui_wgpu::Renderer::new(&device.device,FORMAT,None,1,false);
        assert!(gpu::install(&mut other,&device.device,FORMAT));
        let [width,height]=FRAME;
        let tex=device.device.create_texture(&wgpu::TextureDescriptor{
            label:Some("moving surface"),
            size:wgpu::Extent3d{width,height,depth_or_array_layers:1},
            mip_level_count:1,sample_count:1,dimension:wgpu::TextureDimension::D2,
            format:FORMAT,view_formats:&[],
            usage:wgpu::TextureUsages::COPY_SRC|wgpu::TextureUsages::RENDER_ATTACHMENT,
        });
        let view=tex.create_view(&Default::default());
        let read=device.device.create_buffer(&wgpu::BufferDescriptor{
            label:None,size:u64::from(width*height*4),mapped_at_creation:false,
            usage:wgpu::BufferUsages::COPY_DST|wgpu::BufferUsages::MAP_READ,
        });
        Self{device,other,tex,view,read,kept:Track::default(),full:Track::default()}
    }
    fn draw(&mut self,doc:&Document,view:&View,moving:bool,fresh:bool)->(Vec<u8>,gpu::Stats){
        self.render(doc,view,moving,fresh,None)
    }
    fn render(&mut self,doc:&Document,view:&View,moving:bool,fresh:bool,
        ink:Option<(&Paint,bool)>)->(Vec<u8>,gpu::Stats){
        assert!(ink.is_none()||!fresh);
        let d=&mut self.device;
        if fresh{
            std::mem::swap(&mut d.renderer,&mut self.other);
            gpu::trim(&mut d.renderer);
        }
        let track=if fresh{&mut self.full}else{&mut self.kept};
        let frame=track.frame(doc,view,moving,ink);
        d.draw(&track.ctx,frame,&self.view,FRAME);
        let stats=gpu::stats(&d.renderer).expect("projection callback missing");
        assert!(stats.visible_tiles>0&&stats.resident_bytes<=BUDGET);
        if fresh{
            assert_eq!(stats.reused_tiles,0);
            std::mem::swap(&mut d.renderer,&mut self.other);
        }
        (self.read_screen(),stats)
    }
    fn read_screen(&self)->Vec<u8>{
        let d=&self.device;
        let mut encoder=d.device.create_command_encoder(&Default::default());
        encoder.copy_texture_to_buffer(self.tex.as_image_copy(),wgpu::TexelCopyBufferInfo{
            buffer:&self.read,layout:wgpu::TexelCopyBufferLayout{
                offset:0,bytes_per_row:Some(FRAME[0]*4),rows_per_image:Some(FRAME[1]),
            }},self.tex.size());
        d.queue.submit([encoder.finish()]);
        let (tx,rx)=std::sync::mpsc::sync_channel(1);
        self.read.slice(..).map_async(wgpu::MapMode::Read,move|ok|{let _=tx.send(ok);});
        d.device.poll(wgpu::Maintain::Wait);
        rx.recv_timeout(Duration::from_secs(5)).unwrap().unwrap();
        let raw=self.read.slice(..).get_mapped_range().to_vec();
        self.read.unmap();
        raw
    }
}

#[derive(Copy,Clone,Debug,Serialize,PartialEq,Eq)]
enum Field{Dark,Light,Masked}
impl Field{
    fn flat(self)->Option<u8>{match self{Self::Dark=>Some(37),Self::Light=>Some(224),Self::Masked=>None}}
    fn build(self,depth:Depth)->Document{
        let [w,h]=SHEET;
        let mut doc=Document::new(w,h,depth).unwrap();
        doc.paper=None;
        if self==Self::Masked{
            let mut wash=Layer::empty(2,"Multiply");
            wash.blend=Blend::Multiply;wash.mask=Some(Tiles::default());
            wash.mask_density=49151;wash.opacity=53333;
            doc.layers.push(wash);
        }
        for y in 0..h{
            let bottom=(0..w).map(|x|{
                if let Some(q)=self.flat(){
                    let v=u16::from(q)*257;
                    [v,v,v,65535]
                }else if x==128||y==128{[65535;4]}
                else if hole(x,y){[65535,0,0,0]}
                else{[x*123+1093,y*149+447,33861+(x^y)*29,65535].map(|n|fixture::word(depth,n))}
            }).collect::<Vec<_>>();
            doc.layers[0].pixels.blit([0,y],[w,1],&bottom,w);
            if self==Self::Masked{
                let upper=(0..w).map(|x|{
                    let a=if x==128||y==128||hole(x,y){0}else{49218};
                    [1203,16017,48791,a].map(|n|fixture::word(depth,n))
                }).collect::<Vec<_>>();
                let mask=(0..w).map(|x|[0,0,0,fixture::word(depth,x*131+y*39)]).collect::<Vec<_>>();
                doc.layers[1].pixels.blit([0,y],[w,1],&upper,w);
                doc.layers[1].mask.as_mut().unwrap().blit([0,y],[w,1],&mask,w);
            }
        }
        doc.validate().unwrap();doc
    }
}
fn hole(x:u32,y:u32)->bool{(173..185).contains(&x)&&(177..192).contains(&y)}
fn edit(editor:&mut Editor){
    editor.edit("Change across a tile border",|doc|{
        let w=doc.width;
        for y in 109..116{
            doc.layers[0].pixels.blit([248,y],[17,1],&[[0,65535,0,65535];17],w);
            doc.layers[1].mask.as_mut().unwrap().blit([248,y],[17,1],&[[0,0,0,65535];17],w);
        }
        Ok(())
    }).unwrap();
}

fn pose(index:usize,moving:bool,mirror:bool)->View{
    let mut view=View::new(SHEET);
    view.layout(Rect::from_min_size(Pos2::ZERO,vec2(FRAME[0] as f32,FRAME[1] as f32)));
    view.fitted=false;
    if moving{
        view.zoom=if index<12{0.05*40f32.powf(index as f32/11.)}
            else{2.*0.05f32.powf((index-11) as f32/12.)};
        let t=0.37*index as f32;
        view.radians=0.57*(t+0.08).sin();
        view.pan=vec2(18.77*t.sin()+0.37,13.13*t.cos()-0.43);
        view.mirror=mirror;
    }else{
        // Odd document dimensions and an even viewport. Align texel centres
        // to exact pixel centres so an intentional one-pixel line survives.
        view.zoom=1.;view.pan=vec2(0.5,0.5);
    }
    view
}

// CPU oracle for arbitrary poses. Reduce a complete, contiguous image.
// It has no atlas, no visibility list and no tile-neighbour address math.
struct Reference{
    size:[usize;2],
    block:f64,
    cells:Vec<[f64;4]>,
}
impl Reference{
    fn build(doc:&Document,level:u32)->Self{
        let block=1usize<<level;
        let [w,h]=SHEET.map(|n|n as usize);
        let size=[w.div_ceil(block),h.div_ceil(block)];
        let mut pixels=vec![[0;4];w];
        let mut accum=vec![[0u64;4];size[0]*size[1]];
        for y in 0..size[1]*block{
            mousedraw_canvas::sample_span(doc,0,y.min(h-1) as u32,false,&mut pixels);
            for x in 0..size[0]*block{
                let pixel=pixels[x.min(w-1)].map(u64::from);
                let cell=&mut accum[(y/block)*size[0]+x/block];
                for k in 0..3{cell[k]+=pixel[k]*pixel[3];}
                cell[3]+=pixel[3]*65535;
            }
        }
        let denominator=(block*block) as f64*65535.*65535.;
        let cells=accum.into_iter().map(|p|p.map(|v|v as f64/denominator)).collect();
        Self{size,block:block as f64,cells}
    }
    fn pixel(&self,p:Pos2)->[u8;4]{
        let [x,y]=[p.x,p.y].map(|v|f64::from(v)/self.block-0.5);
        let [a,b]=[x-x.floor(),y-y.floor()];
        let mut out=[0.;4];
        for (i,w) in [(0,1.-a),(1,a)]{
            let u=(x.floor() as i32+i).clamp(0,self.size[0] as i32-1) as usize;
            for (j,h) in [(0,1.-b),(1,b)]{
                let v=(y.floor() as i32+j).clamp(0,self.size[1] as i32-1) as usize;
                let cell=self.cells[v*self.size[0]+u];
                for k in 0..4{out[k]+=w*h*cell[k];}
            }
        }
        std::array::from_fn(|k|(out[k]*255.+f64::from(BACKGROUND[k])*(1.-out[3])).round() as u8)
    }
}

#[derive(Default,Serialize)]
struct Checks{
    moving_frames:u32,
    stationary_frames:u32,
    interior_pixels:u64,
    outer_and_fringe_pixels:u64,
    retained_white_pixels:u64,
    transparent_pixels:u64,
    changed_pixels:u64,
    max_abs_channel:u8,
    max_moving_cpu_reference_difference:u8,
    moving_cpu_reference_pixels:u64,
    reused_composites:u64,
    warm_upload_bytes:u64,
    fresh_upload_bytes:u64,
    peak_cache_bytes:u64,
}
impl Checks{
    fn frame(&mut self,pair:&mut Pair,field:Field,doc:&Document,index:usize,moving:bool){
        let view=pose(index,moving,doc.depth==Depth::Eight);
        let (a,kept)=pair.draw(doc,&view,moving,false);
        let (b,fresh)=pair.draw(doc,&view,moving,true);
        assert_eq!(kept.level,fresh.level);
        assert_eq!(kept.visible_tiles,fresh.visible_tiles);
        self.reused_composites+=u64::from(kept.reused_tiles);
        self.warm_upload_bytes+=kept.upload_bytes;
        self.fresh_upload_bytes+=fresh.upload_bytes;
        self.peak_cache_bytes=self.peak_cache_bytes.max(kept.resident_bytes);
        if moving{self.moving_frames+=1;}else{self.stationary_frames+=1;}
        let reference=(field==Field::Masked&&moving).then(||Reference::build(doc,kept.level));
        let prior=self.interior_pixels;
        for (i,(p,q)) in a.chunks_exact(4).zip(b.chunks_exact(4)).enumerate(){
            let x=(i as u32%FRAME[0]) as f32+0.5;
            let y=(i as u32/FRAME[0]) as f32+0.5;
            if p!=q{
                self.changed_pixels+=1;
                for k in 0..4{self.max_abs_channel=self.max_abs_channel.max(p[k].abs_diff(q[k]));}
            }
            let point=view.document(pos2(x,y));
            let margin=point.x.min(point.y).min(view.size.x-point.x).min(view.size.y-point.y)*view.zoom;
            if margin<2.||!view.rect.shrink(2.).contains(pos2(x,y)){
                self.outer_and_fringe_pixels+=1;continue;
            }
            self.interior_pixels+=1;
            if let Some(v)=field.flat(){
                assert_eq!(p,[v,v,v,255],"seam in {field:?} at {index}, {point:?}");
            }else if let Some(grid)=&reference{
                let expected=grid.pixel(point);
                self.moving_cpu_reference_pixels+=1;
                let error=(0..4).map(|k|expected[k].abs_diff(p[k])).max().unwrap();
                self.max_moving_cpu_reference_difference=self.max_moving_cpu_reference_difference.max(error);
                // The reference carries the integrated colour in f64
                // through both the RGBA16 and final RGBA8 blend steps.
                // The retained and rebuilt GPU paths still agree exactly.
                assert!(error<=2,"moving composite {index} {point:?}: {p:?} versus {expected:?}");
            }else if !moving{
                let [u,v]=[point.x as u32,point.y as u32];
                if u==128||v==128{
                    assert_eq!(p,[255;4]);self.retained_white_pixels+=1;
                }else if hole(u,v){
                    assert_eq!(p,BACKGROUND);self.transparent_pixels+=1;
                }else{
                    // The edit and mask both touch pages 1 and 2. Check
                    // all other stationary pixels against the CPU compositor.
                    let expected=mousedraw_canvas::rgba8(mousedraw_canvas::sample(doc,u,v,false));
                    assert!(p.iter().zip(expected).all(|(a,b)|a.abs_diff(b)<=1),
                        "stationary composite {u},{v}: {p:?} versus {expected:?}");
                }
            }
        }
        assert!(self.interior_pixels>prior);
        assert_eq!(self.changed_pixels,0,"{field:?} at frame {index}, max error {}",self.max_abs_channel);
    }
}

#[test]
#[ignore="opt-in projection comparison on a Vulkan or DX12 adapter"]
fn synthetic_projection_acceptance(){
    let mut pair=Pair::new();
    let mut reports=Vec::new();
    let ctx=Context::standalone();
    for depth in [Depth::Eight,Depth::Sixteen]{
        for field in [Field::Dark,Field::Light,Field::Masked]{
            let mut editor=Editor::new(field.build(depth));
            let mut checks=Checks::default();
            checks.frame(&mut pair,field,editor.doc(),0,false);
            if field==Field::Masked{
                edit(&mut editor);
                checks.frame(&mut pair,field,editor.doc(),0,false);
                assert!(editor.undo());
                checks.frame(&mut pair,field,editor.doc(),0,false);
            }
            for i in 0..24{
                if field==Field::Masked{
                    match i{
                        4=>edit(&mut editor),
                        11=>assert!(editor.undo()),
                        16=>assert!(editor.redo()),
                        _=>{}
                    }
                }
                if i==19{gpu::trim(&mut pair.device.renderer);}
                if i==21{
                    let before=mousedraw_delta::digest(editor.doc()).unwrap();
                    let serialized=mds::encode(editor.doc(),editor.revision(),&ctx).unwrap();
                    editor=Editor::new(mds::decode_with_limit(&serialized,REOPEN,&ctx).unwrap());
                    assert_eq!(mousedraw_delta::digest(editor.doc()).unwrap(),before);
                }
                checks.frame(&mut pair,field,editor.doc(),i,true);
            }
            checks.frame(&mut pair,field,editor.doc(),24,false);
            gpu::trim(&mut pair.device.renderer);
            checks.frame(&mut pair,field,editor.doc(),24,false);
            assert_eq!(checks.moving_frames,24);
            assert!(checks.reused_composites>0);
            if field==Field::Masked{assert!(checks.retained_white_pixels>0&&checks.transparent_pixels>0);}
            reports.push(json!({"depth":depth,"field":field,"checks":checks}));
        }
    }
    let data=json!({"schema":1,"scope":"RGBA8 offscreen readback, no display or refresh timing",
        "frame":FRAME,"sheet":SHEET,"sweep":"5 to 200 to 10 percent, rotation and translation",
        "cache_limit_bytes_per_renderer":BUDGET,"scenes":reports});
    serde_json::to_writer_pretty(std::fs::File::create_new("projection-report.json").unwrap(),&data).unwrap();
}
