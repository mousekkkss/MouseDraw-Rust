//! Synthetic landscape with real texels at every resolution. The entire
//! backdrop and the working wash are resident. Sixteen independent veils
//! cover other areas. No image, brush preset or user folder is read.
use super::*;
use mousedraw_canvas::{Color,Layer,Tiles,EDGE};

pub(super) const SIZES:[[u32;2];3]=[[3840,2160],[5760,3240],[7680,4320]];
pub(super) const DISK:u64=1536<<20;
pub(super) const LOAD:usize=1280<<20;

pub(super) fn sessions(sessions:&mut Vec<Vec<Case>>){
    for size in SIZES {
        for depth in [Depth::Eight,Depth::Sixteen]{
            let tools=[(Medium::Pen,50),(Medium::Marker,10),(Medium::Wide512,25),
                (Medium::Texture,200),(Medium::Erase,100),(Medium::Smudge,15),
                (Medium::Paper640,5)];
            sessions.push(tools.into_iter().enumerate().map(|(epoch,(tool,zoom))|
                Case{tool,zoom,epoch,depth,mixed:false,sheet:Some(size)}).collect());
        }
    }
}

fn rgba(depth:Depth,a:[f32;4])->Color{
    a.map(|v|fixture::word(depth,(v.clamp(0.,1.)*65535.+0.5)as u32))
}
fn grain(x:u32,y:u32)->f32{
    let mut r=x.wrapping_mul(41947)^y.wrapping_mul(119089);
    r=(r^(r>>9)).wrapping_mul(782114549);
    ((r^(r>>13))&65535)as f32/65535.-0.5
}
fn transition(a:[f32;3],b:[f32;3],v:f32)->[f32;3]{
    let m=v.clamp(0.,1.);
    std::array::from_fn(|i|a[i]+(b[i]-a[i])*m)
}

pub(super) fn scene(depth:Depth,[w,h]:[u32;2])->Document{
    let mut doc=Document::new(w,h,depth).unwrap();
    let sky=&mut doc.layers[0].pixels;
    let mut wash=Layer::empty(2,"Glaze");
    let mut line=vec![[0;4];w as usize];
    let mut ink=line.clone();
    let heights:Vec<_>=(0..w).map(|x|{
        let u=x as f32/w as f32;
        let ridge=|a:f32|0.46+a*0.07+(u*11.+a*3.9).sin()*0.089
            +(u*33.-a).sin()*0.027+(u*91.+a).cos()*0.009+(u*399.+a).sin()*0.002;
        [ridge(0.),ridge(1.),ridge(2.)]
    }).collect();
    for y in 0..h{
        let v=(y as f32+0.5)/h as f32;
        let lake=v>=0.687;
        let tone=transition([0.055,0.164,0.38],[1.,0.672,0.487],v*1.65);
        let water=transition([0.506,0.403,0.476],[0.043,0.145,0.198],(v-0.687)*3.2);
        for x in 0..w{
            let u=(x as f32+0.5)/w as f32;
            let n=grain(x,y);
            let q=grain(x/4,y/3);
            let d=(u-0.686).hypot((v-0.35)*h as f32/w as f32);
            let glow=(1.-d*3.5).max(0.).powi(3);
            let mut c=tone;
            if d<0.046{
                c=[1.,0.947,0.775];
            }else{
                c[0]+=0.79*glow;
                c[1]+=0.42*glow;
                c[2]+=0.12*glow;
            }
            for (i,edge) in heights[x as usize].iter().enumerate(){
                let a=i as f32;
                let fade=(v-edge+0.0025*q)*790.;
                c=transition(c,[0.44-a*0.147,0.366-a*0.087,0.482-a*0.10],fade);
            }
            if lake{
                let wave=(u*47.+v*814.+q*2.6).sin();
                let shine=(1.-(u-0.686+wave*0.013).abs()*(23.-16.*v)).max(0.).powi(2);
                c=transition(water,[1.,0.78,0.558],shine*(0.3+wave*0.36+n*0.23));
            }
            let noise=n*0.009+q*0.014;
            line[x as usize]=rgba(depth,[c[0]+noise,c[1]+noise,c[2]+noise,1.]);
            // Preserve a clean border for verifying paint at the four edges.
            ink[x as usize]=if x.min(w-1-x)<3||y.min(h-1-y)<3{[0;4]}else{
                let m=(u*24.+v*35.+(v*80.).sin()*0.18).cos();
                rgba(depth,[0.71+v*0.23,0.53+q*0.03,0.46+u*0.27,0.089+m*0.026+n*0.009])
            };
        }
        sky.blit([0,y],[w,1],&line,w);
        wash.pixels.blit([0,y],[w,1],&ink,w);
    }
    let pages=(w.div_ceil(EDGE)*h.div_ceil(EDGE))as usize;
    assert_eq!(sky.len(),pages);
    assert_eq!(wash.pixels.len(),pages);
    for i in 0..16u32{
        let mut pixels=Tiles::default();
        let width=w/5;
        let height=h/12;
        let left=(i*w/19).min(w-width);
        let top=((i*13)%31+2)*h/100;
        let band=&mut line[..width as usize];
        for y in 0..height{
            let v=y as f32/height as f32;
            for (x,p) in band.iter_mut().enumerate(){
                let u=x as f32/width as f32;
                let n=grain(x as u32+i,y);
                let wind=(u*9.+i as f32).sin()*0.13+(u*33.+i as f32).cos()*0.021;
                let t=(1.-(v-0.5+wind+n*0.041).abs()*3.1).max(0.);
                let a=t*t*(4.*u*(1.-u)).powi(2)*(0.143+n*0.036);
                let color=rgba(depth,[1.,0.83,0.7,a]);
                *p=if color[3]>0{color}else{[0;4]};
            }
            pixels.blit([left,y+top],[width,1],band,w);
        }
        let mut layer=Layer::empty((i+3).into(),format!("Mist {i}"));
        assert!(!pixels.is_empty());
        layer.pixels=pixels;
        doc.layers.push(layer);
    }
    doc.layers.push(wash);
    doc.active=2;
    doc.validate().unwrap();
    doc
}

#[test]
fn full_coverage_has_distinct_wash_and_edge_probes(){
    let mut sessions=Vec::new();
    super::dense::sessions(&mut sessions);
    assert_eq!(sessions.len(),6);
    for depth in [Depth::Eight,Depth::Sixteen]{
        let doc=scene(depth,[448,264]);
        assert_eq!(doc.layers.len(),sheets::LAYERS);
        for y in 0..doc.height{
            for x in 0..doc.width{
                let c=doc.layers[0].pixels.pixel(x,y);
                let ink=doc.active_layer().pixels.pixel(x,y);
                assert_eq!(c[3],65535);
                assert_eq!(ink[3]>0,(3..445).contains(&x)&&(3..261).contains(&y));
                if depth==Depth::Eight{
                    assert!(c.into_iter().chain(ink).all(|v|v%257==0));
                }
            }
        }
    }
}