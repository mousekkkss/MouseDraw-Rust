//! Document-space layout guides, precision grids and drawing constraints.
use mousedraw_canvas::{Document,tiles};
use mousedraw_workset::Context;
pub use mousedraw_paths::{Point,Bounds};
use mousedraw_paths::{Segment,Extras,ROOT,ROW};
use serde::{Deserialize,Serialize};
use serde_json::{Value,json};
use std::collections::BTreeSet;
use std::f64::consts::{PI,TAU};
pub type Result<T>=std::result::Result<T,String>;
pub const MAX_LINES:usize=2048;
pub const MAX_RULES:usize=48;
const BAD:&str="参考线或尺规的坐标无效";
const BIG:&str="工程中的参考线或尺规超出支持范围";
mod storage;
mod ruler;
mod snapping;
pub use storage::{State,transform,layer_name};
pub use ruler::{Kind,Ruler,Rulers,Camera,Projection,Constraint,Track,Drawing,Class};
pub use snapping::{Snap,Targets,Hint,Hit,Anchor,AxisTargets};
#[cfg(test)]
mod tests;

pub fn rgb(color:&str)->Option<[u8;3]>{mousedraw_paths::words(color).map(|c|c.map(|n|(n/257)as u8))}
pub fn hex(c:[u8;3])->String{mousedraw_paths::hex(c.map(|n|n as u16*257))}
fn valid_id(id:&str)->bool{!id.is_empty()&&id.len()<=96&&id.bytes().all(|v|v.is_ascii_alphanumeric()||matches!(v,b'-'|b'_'))}
fn named<'a>(ids:impl Iterator<Item=&'a str>,prefix:&str)->String{
    let taken:BTreeSet<_>=ids.collect();
    (1..=taken.len()+1).map(|i|format!("{prefix}-{i}")).find(|id|!taken.contains(id.as_str())).unwrap()
}
#[derive(Clone,Copy,Debug,Default,Serialize,Deserialize,PartialEq,Eq)]
#[serde(rename_all="lowercase")]
pub enum Axis{#[default] X,Y}
impl Axis{
    pub fn coord(self,p:Point)->f64{if self==Self::X{p.x}else{p.y}}
    pub fn index(self)->usize{usize::from(self==Self::Y)}
    pub fn other(self)->Self{if self==Self::X{Self::Y}else{Self::X}}
    pub fn vector(self)->Point{if self==Self::X{Point::new(1.,0.)}else{Point::new(0.,1.)}}
}
#[derive(Clone,Copy,Debug,Default,Serialize,Deserialize,PartialEq,Eq)]
#[serde(rename_all="lowercase")]
pub enum Unit{#[default] Px,Mm,Cm,In,Pt,Pc,Percent}
impl Unit{
    pub fn pixels(self,dpi:f64,extent:f64)->f64{
        let dpi=if dpi.is_finite()&&dpi>0.{dpi}else{72.};
        match self{
            Self::Px=>1.,Self::Mm=>dpi/25.4,Self::Cm=>dpi/2.54,Self::In=>dpi,Self::Pt=>dpi/72.,
            Self::Pc=>dpi/6.,Self::Percent=>extent.max(1.)/100.,
        }
    }
    pub fn suffix(self)->&'static str{
        match self{Self::Px=>"px",Self::Mm=>"mm",Self::Cm=>"cm",Self::In=>"in",Self::Pt=>"pt",Self::Pc=>"pc",Self::Percent=>"%"}
    }
}
#[derive(Clone,Copy,Default,Debug,PartialEq,Eq,Serialize,Deserialize)]
#[serde(rename_all="lowercase")]
pub enum Style{#[default] Solid,Dashed,Dots}

#[derive(Clone,Debug,PartialEq,Serialize,Deserialize)]
#[serde(default)]
pub struct Grid{
    pub x:f64,pub y:f64,pub divisions:usize,pub color:String,pub alpha:f64,pub style:Style,
    #[serde(flatten)]
    pub extra:Extras,
}
impl Default for Grid{
    fn default()->Self{Self{x:64.,y:64.,divisions:1,color:"#25658b".into(),alpha:0.38,style:Style::Solid,extra:Extras::new()}}
}
impl Grid{
    pub fn pitch(&self,a:Axis)->f64{
        (if a==Axis::X{self.x}else{self.y})/self.divisions.max(1)as f64
    }
    pub fn valid(&self)->bool{
        (0.125..=1e6).contains(&self.x)&&(0.125..=1e6).contains(&self.y)
            &&(1..=64).contains(&self.divisions)&&(0.02..=1.).contains(&self.alpha)&&rgb(&self.color).is_some()
    }
}
#[derive(Clone,Debug,PartialEq,Serialize,Deserialize)]
#[serde(default)]
pub struct Line{
    pub id:String,pub axis:Axis,pub at:f64,pub angle:f64,pub color:String,pub locked:bool,
    #[serde(flatten)]
    pub extra:Extras,
}
impl Default for Line{
    fn default()->Self{
        Self{id:"guide".into(),axis:Axis::X,at:0.,angle:0.,color:"#12c9e4".into(),locked:false,extra:Extras::new()}
    }
}
impl Line{
    pub fn normal(&self)->Point{
        let v=Point::from_angle(self.angle.to_radians());
        if self.axis==Axis::X{v}else{v.perp()}
    }
    pub fn signed(&self,p:Point)->f64{self.normal().dot(p)-self.at}
    pub fn project(&self,p:Point)->Point{p-self.normal()*self.signed(p)}
    pub fn segment(&self,b:Bounds)->Option<[Point;2]>{
        let n=self.normal();clip(n*self.at,n.perp(),b)
    }
    pub fn valid(&self)->bool{
        self.angle.abs()<=90.&&self.at.abs()<=1e7&&valid_id(&self.id)&&rgb(&self.color).is_some()
    }
}
/// Clip an infinite line to a document-space rectangle.
pub fn clip(a:Point,dir:Point,box_:Bounds)->Option<[Point;2]>{
    if dir.norm()<1e-10{return None;}
    let (mut lo,mut hi)=(f64::NEG_INFINITY,f64::INFINITY);
    for axis in [Axis::X,Axis::Y]{
        let p=axis.coord(a);let d=axis.coord(dir);
        let min=axis.coord(box_.min);let max=axis.coord(box_.max);
        if d.abs()<1e-12{
            if p<min-1e-8||p>max+1e-8{return None;}
        }else{
            let (x,y)=((min-p)/d,(max-p)/d);
            lo=lo.max(x.min(y));hi=hi.min(x.max(y));
        }
    }
    (lo<=hi&&lo.is_finite()&&hi.is_finite()).then(||[a+dir*lo,a+dir*hi])
}
#[derive(Clone,Debug,Default,PartialEq,Serialize,Deserialize)]
#[serde(default)]
pub struct Book{
    pub items:Vec<Line>,pub origin:Point,pub unit:Unit,
    #[serde(skip_serializing_if="Option::is_none")]
    pub grid:Option<Grid>,
    #[serde(flatten)]
    pub extra:Extras,
}
impl Book{
    pub fn validate(&self)->Result<()>{
        if self.items.len()>MAX_LINES{return Err(BIG.into());}
        let mut seen=BTreeSet::new();
        if !self.origin.valid()||self.grid.as_ref().is_some_and(|grid|!grid.valid())||
            self.items.iter().any(|l|!l.valid()||!seen.insert(&l.id)){return Err(BAD.into());}
        Ok(())
    }
    pub fn insert(&mut self,mut line:Line)->Result<bool>{
        if self.items.iter().any(|v|v.axis==line.axis&&(v.at-line.at).abs()<1e-5&&(v.angle-line.angle).abs()<1e-7){return Ok(false);}
        if self.items.len()>=MAX_LINES{return Err("每个工程最多 2048 条参考线".into());}
        line.id=named(self.items.iter().map(|v|v.id.as_str()),"guide");
        if !line.valid(){return Err(BAD.into());}
        self.items.push(line);Ok(true)
    }
    pub fn add_box(&mut self,b:Bounds,color:[u8;3])->Result<()>{
        let mut next=self.clone();
        for axis in [Axis::X,Axis::Y]{
            for p in [b.min,b.max]{
                next.insert(Line{axis,at:axis.coord(p),color:hex(color),..Default::default()})?;
            }
        }
        *self=next;Ok(())
    }
    pub fn clear_unlocked(&mut self){self.items.retain(|v|v.locked);}
    pub fn hit(&self,p:Point,radius:f64)->Option<usize>{
        self.items.iter().enumerate().rev().filter(|(_,l)|!l.locked)
            .map(|(i,l)|(i,l.signed(p).abs())).filter(|(_,d)|*d<=radius)
            .min_by(|a,b|a.1.total_cmp(&b.1)).map(|v|v.0)
    }
    pub fn with_layout(&self,b:Bounds,opts:&Layout)->Result<Self>{
        let mut out=self.clone();
        if opts.replace{out.clear_unlocked();}
        for axis in [Axis::X,Axis::Y]{
            let i=axis.index();
            let count=opts.count[i];
            if count>256{return Err("行列数不能超过 256".into());}
            let (a,z)=if opts.margins{(opts.before[i],opts.after[i])}else{(0.,0.)};
            let start=axis.coord(b.min)+a;let end=axis.coord(b.max)-z;
            if !start.is_finite()||!end.is_finite()||a<0.||z<0.||start>=end{return Err("页边距超出可用区域".into());}
            let mut put=|at|out.insert(Line{axis,at,color:hex(opts.color),..Default::default()});
            if opts.margins{put(start)?;put(end)?;}
            if count==0{continue;}
            let gap=if count>1{opts.gap[i]}else{0.};
            let free=end-start-gap*(count-1)as f64;
            let span=if opts.size[i]==0.{free/count as f64}else{opts.size[i]};
            if span<=0.||!span.is_finite()||gap<0.||free-span*(count as f64)< -1e-6{return Err("栏宽、行高或间距超过可用区域".into());}
            let origin=if opts.center{start+(free-span*count as f64)*0.5}else{start};
            for k in 0..count{
                let p=origin+(gap+span)*k as f64;
                put(p)?;put(p+span)?;
            }
        }
        out.validate()?;Ok(out)
    }
}
#[derive(Clone,Debug,PartialEq,Serialize,Deserialize)]
#[serde(default)]
pub struct Layout{
    pub count:[usize;2],pub gap:[f64;2],pub size:[f64;2],pub margins:bool,pub before:[f64;2],pub after:[f64;2],
    pub center:bool,pub replace:bool,pub color:[u8;3],
}
impl Default for Layout{
    fn default()->Self{
        Self{count:[3,3],gap:[0.;2],size:[0.;2],margins:false,before:[0.;2],after:[0.;2],center:true,
            replace:false,color:[18,201,228]}
    }
}
