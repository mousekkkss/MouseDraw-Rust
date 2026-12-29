//! Non-destructive development of the current RGB source. Sensor decoding
//! belongs to the importer and does not change this scene-referred pipeline.
use serde::{Serialize,Deserialize};
use std::sync::Arc;
pub const MAX_LOCAL_MASKS:usize=24;
pub const MAX_PARTS:usize=32;
pub const MAX_MASK_STROKES:usize=2500;
pub const MAX_MASK_POINTS:usize=80_000;
const BAD:&str="显影参数、曲线或局部蒙版数据无效";
fn unit(x:f64)->bool{(0.0..=1.).contains(&x)}
fn percent(x:f64)->bool{(0.0..=100.).contains(&x)}
fn shift(x:f64)->bool{(-100.0..=100.).contains(&x)}
#[derive(Clone,Copy,Serialize,Deserialize,Debug,Default,PartialEq)]
#[serde(default)]
pub struct Light{
    pub exposure:f64,pub contrast:f64,pub highlights:f64,pub shadows:f64,pub whites:f64,pub blacks:f64,
    pub temperature:f64,pub tint:f64,pub vibrance:f64,pub saturation:f64,pub texture:f64,pub clarity:f64,pub dehaze:f64,
}
impl Light{
    fn valid(&self)->bool{
        (-5.0..=5.).contains(&self.exposure)&&[self.contrast,self.highlights,self.shadows,self.whites,self.blacks,self.temperature,self.tint,
            self.vibrance,self.saturation,self.texture,self.clarity,self.dehaze].into_iter().all(shift)
    }
}
#[derive(Clone,Copy,Serialize,Deserialize,Debug,Default,PartialEq,Eq)]
#[serde(rename_all="lowercase")]
pub enum LocalShape{#[default] Linear,Radial,Brush,Luma,Color}
impl LocalShape{
    pub const ALL:[Self;5]=[Self::Linear,Self::Radial,Self::Brush,Self::Luma,Self::Color];
    pub fn name(self)->&'static str{
        match self{Self::Linear=>"线性渐变",Self::Radial=>"径向渐变",Self::Brush=>"画笔",Self::Luma=>"明度范围",Self::Color=>"颜色范围"}
    }
}
#[derive(Clone,Copy,Serialize,Deserialize,Debug,Default,PartialEq,Eq)]
#[serde(rename_all="lowercase")]
pub enum LocalOp{#[default] Add,Subtract,Intersect}
#[derive(Clone,Serialize,Deserialize,Debug,PartialEq)]
pub struct LocalStroke{
    pub points:Arc<Vec<[f64;3]>>,pub radius:f64,pub softness:f64,pub flow:f64,pub erase:bool
}
impl Default for LocalStroke{
    fn default()->Self{Self{points:Default::default(),radius:0.06,softness:0.5,flow:1.,erase:false}}
}
#[derive(Clone,Serialize,Deserialize,Debug,PartialEq)]
#[serde(default)]
pub struct LocalPart{
    pub shape:LocalShape,pub op:LocalOp,pub invert:bool,
    pub x:f64,pub y:f64,pub u:f64,pub v:f64,pub softness:f64,
    pub low:f64,pub high:f64,pub sample:[u8;3],pub range:f64,pub strokes:Vec<LocalStroke>,
}
impl Default for LocalPart{
    fn default()->Self{Self{shape:LocalShape::Linear,op:LocalOp::Add,invert:false,
        x:0.5,y:0.5,u:0.5,v:0.8,softness:0.5,low:0.25,high:0.75,sample:[128;3],range:0.25,strokes:vec![]}}
}
impl LocalPart{
    pub fn new(shape:LocalShape)->Self{Self{shape,u:if shape==LocalShape::Radial{0.75}else{0.5},..Self::default()}}
}
#[derive(Clone,Serialize,Deserialize,Debug,PartialEq)]
pub struct LocalMask{
    pub name:String,pub visible:bool,pub invert:bool,pub amount:f64,pub light:Light,pub parts:Vec<LocalPart>
}
impl LocalMask{
    pub fn new(index:usize,shape:LocalShape)->Self{
        Self{name:format!("蒙版 {}",index+1),visible:true,invert:false,amount:1.,light:Light::default(),parts:vec![LocalPart::new(shape)]}
    }
}
#[derive(Clone,Serialize,Deserialize,Debug,PartialEq)]
#[serde(default)]
pub struct Develop{
    pub version:u8,pub light:Light,pub sharpen:f64,pub radius:f64,pub threshold:f64,
    pub noise:f64,pub chroma:f64,pub vignette:f64,pub midpoint:f64,pub grain:f64,
    pub curve:Vec<[f64;2]>,pub mixer:[[f64;3];8],pub masks:Vec<LocalMask>,
}
impl Default for Develop{
    fn default()->Self{
        Self{version:1,light:Light::default(),sharpen:0.,radius:1.,threshold:0.,noise:0.,chroma:0.,vignette:0.,
            midpoint:50.,grain:0.,curve:vec![[0.,0.],[1.,1.]],mixer:[[0.;3];8],masks:vec![]}
    }
}
impl Develop{
    pub fn mask_usage(&self)->(usize,usize){
        let mut strokes=0;let mut points=0;
        for part in self.masks.iter().flat_map(|m|&m.parts){
            strokes+=part.strokes.len();
            for path in &part.strokes{points+=path.points.len()}
        }
        (strokes,points)
    }
    pub fn validate(&self)->Result<(),String>{
        if self.version!=1||!self.light.valid()||!(0.0..=150.).contains(&self.sharpen)||!(0.5..=3.).contains(&self.radius)
            ||![self.threshold,self.noise,self.chroma,self.midpoint,self.grain].into_iter().all(percent)||!shift(self.vignette)
            ||!(2..=64).contains(&self.curve.len())||self.curve.iter().flatten().any(|&v|!unit(v))
            ||self.curve.windows(2).any(|v|v[1][0]-v[0][0]<1e-9)
            ||self.mixer.iter().flatten().any(|&v|!shift(v))||self.masks.len()>MAX_LOCAL_MASKS{return Err(BAD.into())}
        let (strokes,points)=self.mask_usage();
        if strokes>MAX_MASK_STROKES||points>MAX_MASK_POINTS{return Err("局部蒙版超过 2,500 笔或 80,000 个采样点".into())}
        for mask in &self.masks{
            if !mask.light.valid()||!unit(mask.amount)||mask.name.len()>1024||!(1..=MAX_PARTS).contains(&mask.parts.len()){return Err(BAD.into())}
            for part in &mask.parts{
                if ![part.x,part.y,part.u,part.v].iter().all(|n|(-2.0..=3.).contains(n))
                    ||![part.softness,part.low,part.high,part.range].into_iter().all(unit)||part.low>part.high{return Err(BAD.into())}
                for s in &part.strokes{
                    if !(0.00005..=2.).contains(&s.radius)||!unit(s.flow)||!unit(s.softness)||s.points.is_empty()
                        ||s.points.iter().any(|[x,y,p]|!(-1.0..=2.).contains(x)||!(-1.0..=2.).contains(y)||!unit(*p)){return Err(BAD.into())}
                }
            }
        }
        Ok(())
    }
    /// Monotone cubic interpolation, horizontal at every local extremum.
    pub fn curve_samples(&self,count:usize)->Vec<f64>{
        if self.curve.len()<2||count<2{return vec![]}
        let slopes:Vec<_>=self.curve.windows(2).map(|p|(p[1][1]-p[0][1])/(p[1][0]-p[0][0])).collect();
        let tangent=|k:usize|{
            let a=slopes[k.saturating_sub(1)];let b=slopes[k.min(slopes.len()-1)];
            if a*b<=0.{0.}else{2.*a*b/(a+b)}
        };
        let mut k=0;
        (0..count).map(|i|{
            let u=i as f64/(count-1) as f64;
            while k+2<self.curve.len()&&u>self.curve[k+1][0]{k+=1}
            let [x,y]=self.curve[k];let [x1,y1]=self.curve[k+1];
            let h=x1-x;
            let t=((u-x)/h).clamp(0.,1.);
            let a=h*tangent(k);let b=h*tangent(k+1);
            let dy=y1-y;
            (y+t*(a+t*(3.*dy-2.*a-b+t*(a+b-2.*dy)))).clamp(0.,1.)
        }).collect()
    }
}
