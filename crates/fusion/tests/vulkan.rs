//! Software Vulkan is enough. Only synthetic pixels are uploaded, and the
//! final target is read directly instead of through an image codec.
use mousedraw_canvas::{Color,Depth,Tiles,rgba8};
use mousedraw_fusion::{Blend,Edits,Gpu,Plane,Scene,View};
use mousedraw_refine::{Area,Board,Candidate,Frame,Mask,Bytes,Link};
use mousedraw_workset::Context;
use serde_json::json;
const MAX:usize=48<<20;
const W:u32=64;
const H:u32=48;

fn png(r:Area,f:impl Fn(u32,u32)->Color)->Bytes{
    let [w,h]=[r[2]as u32,r[3]as u32];
    let mut pixels=Tiles::default();
    for y in 0..h{
        let row:Vec<_>=(0..w).map(|x|f(x,y)).collect();
        pixels.blit([0,y],[w,1],&row,w);
    }
    Plane{area:r,pixels}.png(Depth::Sixteen,MAX,&Context::standalone()).unwrap()
}
fn scene(depth:Depth,ctx:&Context)->(Scene,String){
    let mut board=Board::new([94,67]);
    board.source=Some(png([0,0,94,67],|x,y|[(x*599)as u16,1304,18019,(y*871)as u16]));
    let mut bottom=Frame::new([30,2,52,45]);
    let bottom_area=[26,0,68,56];
    bottom.extra=json!({"blendNatural":false,"blendMode":"outside","removeBackground":true});
    bottom.push(Candidate::new(png(bottom_area,|x,y|[20239,(y*897)as u16,51553,
        if (x+y)%7==0{0}else{30971}]),bottom_area)).unwrap();
    let mut top=Frame::new([12,19,61,38]);
    let a=[3,8,83,57];
    top.push(Candidate::new(png(a,|x,y|[(x*879)as u16,(y*901)as u16,31479,
        if x%7==1{65535}else{17835}]),a)).unwrap();
    let lock=[29,21,22,33];
    top.lock_area=Some(Mask::new(png(lock,|x,_|[0,0,0,(x*3029)as u16]),lock));
    top.lock_image=Some(Mask::new(png(lock,|_,_|[127,10131,25493,52215]),lock));
    top.display_mask=Some(Mask::new(png([45,37,6,12],|_,_|[0,0,0,23923]),[45,37,6,12]));
    let id=top.id.clone();
    board.boxes=vec![top,bottom];
    let mut scene=Scene::prepare(&board,None,depth,MAX,ctx).unwrap();
    let r=[0,0,94,67];
    let link=Link::new("layer".into(),board.size,r,
        png(r,|x,y|if (x,y)==(32,23){[65535;4]}else{[0;4]}));
    let mut current=Tiles::default();
    current.row_mut(30,22,94)[0]=[1883,5159,64491,63288];
    current.row_mut(31,22,94)[0]=[29390,60766,820,49987];
    current.row_mut(1,14,94)[0]=[60112,218,31076,65235];
    scene.set_edits(&id,Edits::detect(&current,board.size,&link,MAX,ctx).unwrap()).unwrap();
    (scene,id)
}

#[test]
#[ignore="requires a Vulkan adapter, including lavapipe"]
fn submitted_draws_preserve_their_individual_controls_and_match_every_cpu_pixel(){
    let instance=wgpu::Instance::new(&wgpu::InstanceDescriptor{backends:wgpu::Backends::VULKAN,..Default::default()});
    let adapter=pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions::default())).unwrap();
    let (device,queue)=pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor{
        label:Some("Candidate compositor verification"),
        required_features:wgpu::Features::empty(),
        required_limits:wgpu::Limits::downlevel_defaults().using_resolution(adapter.limits()),
        memory_hints:wgpu::MemoryHints::MemoryUsage,
    },None)).unwrap();
    let mut gpu=Gpu::new(&device);
    assert!(gpu.supported());
    let texture=device.create_texture(&wgpu::TextureDescriptor{
        label:None,size:wgpu::Extent3d{width:W,height:H,depth_or_array_layers:1},
        mip_level_count:1,sample_count:1,dimension:wgpu::TextureDimension::D2,
        format:wgpu::TextureFormat::Rgba8Unorm,
        usage:wgpu::TextureUsages::RENDER_ATTACHMENT|wgpu::TextureUsages::COPY_SRC,view_formats:&[],
    });
    let surface=texture.create_view(&Default::default());
    let ctx=Context::standalone();
    let mut commands=device.create_command_encoder(&Default::default());
    let bytes=(W*H*4)as u64;
    let read=device.create_buffer(&wgpu::BufferDescriptor{label:None,size:bytes*12,
        usage:wgpu::BufferUsages::MAP_READ|wgpu::BufferUsages::COPY_DST,mapped_at_creation:false});
    let mut frames=Vec::new();
    for depth in [Depth::Eight,Depth::Sixteen]{
        let (mut scene,id)=scene(depth,&ctx);
        let view=View{area:[1,2,90,64],size:[W,H],compare:None};
        let mut stage=scene.stage(view,MAX,&ctx).unwrap();
        for i in 0..6u32{
            if i==2{stage=scene.stage(View{area:[4,8,W as i32,H as i32],..view},MAX,&ctx).unwrap();}
            if i==4{stage=scene.stage(View{area:[18,10,39,26],..view},MAX,&ctx).unwrap();}
            let blend=Blend{overlap:i*3,feather:i*2,inside:i%2==0,natural:i%3!=0,
                live:i!=1,overlap_set:i!=2,feather_set:i!=4,opacity:if i==1{1.}else{0.79}};
            scene.set_blend(&id,blend).unwrap();
            scene.set_protected(&id,i%2==1).unwrap();
            stage.set_compare(Some([0.,0.1,0.2,0.26,0.24,0.31][i as usize]));
            let expected=stage.cpu(&scene,MAX,&ctx).unwrap();
            let full=scene.render(stage.view(),MAX,&ctx).unwrap();
            for y in 0..H{for x in 0..W{
                let [r,g,b,a]=rgba8(full.pixels.pixel(x,y));
                let p=|v:u8|((v as u32*a as u32+127)/255)as u8;
                let at=((y*W+x)*4)as usize;
                assert_eq!(&expected[at..at+4],&[p(r),p(g),p(b),a]);
            }}
            gpu.paint(&device,&queue,&mut commands,&scene,&stage,&surface).unwrap();
            commands.copy_texture_to_buffer(texture.as_image_copy(),wgpu::TexelCopyBufferInfo{
                buffer:&read,layout:wgpu::TexelCopyBufferLayout{offset:frames.len()as u64*bytes,
                bytes_per_row:Some(W*4),rows_per_image:Some(H)},
            },texture.size());
            frames.push(expected);
        }
    }
    queue.submit([commands.finish()]);
    let (tx,rx)=std::sync::mpsc::channel();
    read.slice(..).map_async(wgpu::MapMode::Read,move|result|tx.send(result).unwrap());
    device.poll(wgpu::Maintain::Wait);
    rx.recv().unwrap().unwrap();
    let output=read.slice(..).get_mapped_range();
    for (i,(actual,expected)) in output.chunks_exact(bytes as usize).zip(&frames).enumerate(){
        if let Some(n)=actual.iter().zip(expected).position(|(a,b)|a!=b){
            panic!("frame {i} pixel ({}, {}) channel {} GPU {} expected {}",
                (n/4)%W as usize,n/4/W as usize,n%4,actual[n],expected[n]);
        }
    }
    drop(output);
    read.unmap();
    gpu.trim();
}
