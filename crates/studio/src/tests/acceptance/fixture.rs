//! No files or presets. All ink, visible artwork, paths and timings are
//! generated here. Scale affects distances, not brush diameter or sample count.
use super::*;
use egui::{Rect,Vec2,pos2};
use mousedraw_canvas::{Brush,InkPoint,Layer,StrokeSpec,Tool};
use mousedraw_ink::{TaperUnit,Texture,TipShape};
use std::f32::consts::TAU;

pub(super) const COUNT:usize=8;
pub(super) const SAMPLES:usize=50;
pub(super) const STEP:u64=4167;
pub(super) const PERIOD:u64=225_000;
pub(super) const SIZE:[u32;2]=[5760,3240];

pub(super) fn word(depth:Depth,v:u32)->u16 {
    let v=(v&65535) as u16;
    match depth{
        Depth::Eight=>((v as u32+128)/257*257) as u16,
        Depth::Sixteen=>v,
    }
}
pub(super) fn scene(depth:Depth, [w,h]:[u32;2])->Document{
    let mut d=Document::new(w,h,depth).unwrap();
    d.layers.push(Layer::empty(2,"Pigment"));
    d.active=2;
    // A small detailed crop leaves most of the 6K document sparse. The
    // off-centre pattern and transparent fringes expose half-pixel drift.
    for layer in &mut d.layers{
        let mut row=[[0;4];1024];
        for y in 0..576usize{
            for (x,p) in row.iter_mut().enumerate(){
                let ripple=(x*17+y*41+(x*y%137)*97) as u32;
                let u=(x as i32-379).unsigned_abs();
                let v=(y as i32-268).unsigned_abs();
                let alpha=if layer.id==1{65535}else if u+v>501{0}
                    else if (x+3*y)%37==0{1}else{5000+(ripple%37777)};
                *p=[ripple+4093,103*x as u32+117,77*y as u32+1777,alpha].map(|q|word(depth,q));
            }
            layer.pixels.blit([w/2-512,h/2-288+y as u32],[1024,1],&row,w);
        }
    }
    d.validate().unwrap();
    d
}

#[derive(Debug,Clone,Copy,PartialEq,Eq,Serialize)]
#[serde(rename_all="snake_case")]
pub(super) enum Medium{
    Pen,Marker,Wide256,Wide512,Paper640,Texture,Spray,Erase,Smudge,Taper,
}
pub(super) const ALL:[Medium;10]=[
    Medium::Pen,Medium::Marker,Medium::Wide256,Medium::Wide512,Medium::Paper640,
    Medium::Texture,Medium::Spray,Medium::Erase,Medium::Smudge,Medium::Taper,
];
fn grain(w:u32,h:u32,head:bool)->Texture{
    let field=(0..w*h).map(|i|{
        let x=i%w;let y=i/w;
        let noise=19000+((x*3117+y*4517+x*y*307)&32767);
        let r=(x as f32*2./w as f32-1.).powi(2)+(y as f32*2./h as f32-1.).powi(2);
        if head{(noise as f32*(1.-r).clamp(0.,1.)) as u16}else{noise as u16}
    }).collect();
    let t=Texture::new(w,h,field).unwrap();t.prepare();t
}
impl Medium{
    pub(super) fn brush(self,zoom:u32)->(Tool,Brush){
        let tool=match self{Self::Erase=>Tool::Eraser,Self::Smudge=>Tool::Smudge,_=>Tool::Brush};
        let mut b=Brush::studio_default(tool);
        match self{
            Self::Pen=>{b.size=14.;}
            Self::Marker=>{
                b.size=126.;b.shape=TipShape::Rectangle;b.angle=0.38;
                b.ratio=0.34;b.spacing=0.09;b.flow=0.82;b.opacity=0.71;
            }
            Self::Wide256|Self::Wide512=>{
                b.size=if self==Self::Wide256{256.}else{512.};
                b.spacing=0.17;b.hardness=0.55;b.opacity=0.62;
            }
            Self::Paper640=>{
                b.size=640.;b.texture=Some(grain(43,61,false));
                b.texture_angle=0.37;b.texture_strength=0.84;b.texture_scale=0.88;
                b.opacity=0.52;b.spacing=0.29;b.minimum_size=0.23;
            }
            Self::Texture|Self::Taper=>{
                b.size=if self==Self::Taper{95.}else{92.};
                b.tip=Some(grain(67,41,true));b.texture=Some(grain(31,31,false));
                b.texture_strength=0.58;b.angle_jitter=0.52;b.spacing=0.24;
                b.follow_azimuth=true;b.tilt=true;b.size_jitter=0.17;b.hue_jitter=0.08;
                if self==Self::Taper{b.taper_end=52.;b.taper_unit=TaperUnit::Pixels;}
            }
            Self::Spray=>{
                b.size=85.;b.hardness=0.;b.airbrush_hz=180.;b.flow=0.15;
                b.spray_flow=0.23;b.spacing=0.21;
            }
            Self::Erase=>{b.size=58.;b.opacity=0.62;}
            Self::Smudge=>{b.size=74.;b.sample_lower=true;b.smudge_strength=0.67;}
        }
        b.document_per_pixel=100./zoom as f32;
        (tool,b.normalized())
    }
}

#[derive(Clone,Copy,Serialize)]
pub(super) struct Case{
    pub sheet:Option<[u32;2]>,
    pub tool:Medium,
    pub zoom:u32,
    pub depth:Depth,
    pub epoch:usize,
    pub mixed:bool,
}
pub(super) struct Stroke{
    pub spec:StrokeSpec,
    pub samples:[InkPoint;SAMPLES],
}
pub(super) fn strokes(case:Case,start_us:u64)->[Stroke;COUNT]{
    let mut view=crate::View::new(case.sheet.unwrap_or(SIZE));
    view.layout(Rect::from_min_size(pos2(0.,0.),Vec2::new(1280.,800.)));
    view.zoom=case.zoom as f32/100.;
    view.radians=0.087;
    view.fitted=false;
    let center=view.rect.center();
    let (tool,brush)=case.tool.brush(case.zoom);
    std::array::from_fn(|i|{
        let seed=0xab14_4c23+case.epoch as u64*103+i as u64;
        let color=[27625+i as u32*983,58483-i as u32*4719,8311+i as u32*2511,65535]
            .map(|v|word(case.depth,v));
        let spec=StrokeSpec{tool,brush:brush.clone(),color,seed};
        let samples=std::array::from_fn(|k|{
            let hold=if case.tool==Medium::Spray{11}else{0};
            let time=(k-k.saturating_sub(19).min(hold)) as f32/(SAMPLES-1-hold) as f32;
            let t=if i%2==1{1.-time}else{time};
            let y=2.7*(i as f32-3.5)+2.9*(TAU*t).sin()+0.63*(TAU*2.*t).cos();
            let q=view.document(center+Vec2::new(43.*(t-0.5),y))+sheets::offset(case);
            InkPoint{x:q.x,y:q.y,pressure:0.12+0.76*(0.5*TAU*time).sin(),
                tilt_x:0.37*(t*TAU).sin(),tilt_y:0.43*(t*TAU).cos(),azimuth:t*TAU,
                time_us:start_us+PERIOD*i as u64+STEP*k as u64}
        });
        Stroke{spec,samples}
    })
}
