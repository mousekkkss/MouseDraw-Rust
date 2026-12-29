//! Editable document paths, procedural primitives and A16 projection.
use mousedraw_canvas::{Document,Layer,Selection,Tiles,Coord,mul,tiles};
pub use mousedraw_selection::{Mode,Work};
use mousedraw_selection as mask;
use mousedraw_workset::Context;
use serde::{Deserialize,Serialize};
use serde_json::{Map,Value,json};
use std::collections::BTreeSet;
mod curve;
mod primitive;
mod storage;
mod raster;
mod trace;
mod boolean;
pub mod presets;
pub use boolean::merge;
pub use curve::{Point,Node,Segment,Affine,Bounds,Hit,Handle,reduce};
pub use primitive::{Primitive,Kind};
pub use storage::{book,work_path,set_book,set_work,layer_vector,put_layer_vector,Mask,layer_mask,set_mask,rebuild_masks,transform};
pub use raster::{coverage,project};
pub use trace::trace;
#[cfg(test)]
mod tests;

pub type Result<T>=std::result::Result<T,String>;
pub type Extras=Map<String,Value>;
pub type Rgb=[u16;3];
pub const ROOT:&str="mds1.root";
pub const ROW:&str="mds1.row";
pub const DIRECTORY_LIMIT:usize=32*1024*1024;
pub const MAX_NODES:usize=13500;
pub const MAX_PATHS:usize=999;
pub const MAX_CURVES:usize=256;
pub const MAX_INK_CURVES:usize=4096;
pub const MAX_INK_NODES:usize=46000;
const MAX_EDGES:usize=262144;
const INVALID:&str="矢量路径数据无效";
const RANGE:&str="路径超出编辑范围，请拆分图层或减少控制点";
const COMPLEX:&str="路径过于复杂，请提高容差或拆分为较短的路径";
#[cfg(test)]
const FULL:u16=u16::MAX;

pub fn words(hex:&str)->Option<Rgb>{
    let s=hex.strip_prefix('#')?;
    if s.len()!=6 || !s.bytes().all(|b|b.is_ascii_hexdigit()){return None;}
    let value=u32::from_str_radix(s,16).ok()?;
    Some([16,8,0].map(|n|((value>>n)&255)as u16*257))
}
pub fn hex([r,g,b]:Rgb)->String{
    let byte=|v:u16| (v as u32+128)/257;
    format!("#{:02x}{:02x}{:02x}",byte(r),byte(g),byte(b))
}
pub fn exact(s:&str,precise:Option<Rgb>)->Rgb{
    precise.filter(|v|hex(*v).eq_ignore_ascii_case(s)).or_else(||words(s)).unwrap_or([0;3])
}
fn valid_id(s:&str)->bool{
    !s.is_empty()&&s.len()<=96&&s.bytes().all(|b|b.is_ascii_alphanumeric()||matches!(b,b'_'|b'-'))
}
pub(crate) fn clamp16(v:f64)->u16{v.round().clamp(0.,65535.) as u16}

macro_rules! choices{
    ($name:ident,$first:ident $(,$choice:ident)*)=>{
        #[derive(Debug,Clone,Copy,Default,Serialize,Deserialize,PartialEq,Eq)]
        #[serde(rename_all="camelCase")]
        pub enum $name{#[default] $first,$($choice),*}
    }
}
choices!(Op,Add,Subtract,Intersect,Xor);
choices!(Fill,Solid,Linear,Radial,Hatch,Dots);
choices!(Align,Center,Inside,Outside);
choices!(Dash,Solid,Dash,Dot);
choices!(Cap,Butt,Round,Square);
choices!(Join,Miter,Round,Bevel);
choices!(At,End,Start,Both);
choices!(Unit,Stroke,Pixel);
choices!(Rule,Nonzero,Evenodd);

#[derive(Clone,Debug,Serialize,Deserialize,PartialEq)]
#[serde(default)]
pub struct Arrow{
    pub at:At,pub width:f64,pub length:f64,pub concavity:f64,pub unit:Unit,
}
impl Default for Arrow{
    fn default()->Self{Self{at:At::End,width:3.,length:4.,concavity:0.,unit:Unit::Stroke}}
}
#[derive(Clone,Debug,Serialize,Deserialize,PartialEq)]
#[serde(default)]
pub struct Style{
    #[serde(skip_serializing_if="Option::is_none")]
    pub op:Option<Op>,
    pub rule:Rule,pub ink:Fill,pub second:String,pub angle:f64,pub scale:f64,
    #[serde(skip_serializing_if="Option::is_none")]
    pub fill16:Option<Rgb>,
    #[serde(skip_serializing_if="Option::is_none")]
    pub second16:Option<Rgb>,
    #[serde(skip_serializing_if="Option::is_none")]
    pub stroke16:Option<Rgb>,
    pub align:Align,pub dash:Dash,pub cap:Cap,pub join:Join,
    pub gap:f64,pub length:f64,pub offset:f64,
    #[serde(skip_serializing_if="Vec::is_empty")]
    pub extra:Vec<f64>,
    #[serde(skip_serializing_if="Option::is_none")]
    pub arrow:Option<Arrow>,
    #[serde(flatten)]
    pub rest:Extras,
}
impl Default for Style{
    fn default()->Self{
        Self{op:None,rule:Rule::Nonzero,ink:Fill::Solid,second:"#ffffff".into(),angle:0.,scale:20.,
            fill16:None,second16:None,stroke16:None,align:Align::Center,dash:Dash::Solid,
            cap:Cap::Butt,join:Join::Miter,gap:2.,length:4.,offset:0.,extra:vec![],arrow:None,rest:Extras::new()}
    }
}
impl Style{
    fn check(&self)->bool{
        words(&self.second).is_some()&&self.angle.abs()<=1e6&&(0.01..=1e6).contains(&self.scale)
            &&self.offset.abs()<=1e6&&self.extra.len()<=64
            &&self.extra.iter().copied().chain([self.gap,self.length]).all(|x|(0.0..=1e5).contains(&x))
            &&self.arrow.as_ref().is_none_or(|a|(0.0..=2400.).contains(&a.width)
                && (0.0..=2400.).contains(&a.length)&&a.concavity.abs()<=100.)
    }
}

#[derive(Clone,Debug,PartialEq,Serialize,Deserialize)]
pub struct Curve{
    pub id:String,pub nodes:Vec<Node>,pub closed:bool,pub color:String,pub fill:String,
    pub width:f64,pub filled:bool,pub stroked:bool,pub opacity:f64,
    #[serde(default)]
    pub style:Style,
    #[serde(default,skip_serializing_if="Option::is_none")]
    pub shape:Option<Primitive>,
    #[serde(flatten)]
    pub rest:Extras,
}
impl Curve{
    pub fn new(id:impl Into<String>)->Self{
        Self{id:id.into(),nodes:Vec::new(),closed:false,color:"#000000".into(),fill:"#000000".into(),
            width:5.,filled:false,stroked:true,opacity:1.,shape:None,style:Style::default(),rest:Extras::new()}
    }
    pub fn polyline(id:impl Into<String>,points:impl IntoIterator<Item=Point>,closed:bool)->Self{
        let mut c=Self::new(id);
        c.nodes=points.into_iter().map(Node::at).collect();
        c.closed=closed;c.stroked=!closed;c.filled=closed;c
    }
    pub fn validate(&self)->Result<()>{
        if !valid_id(&self.id)||self.nodes.len()<2||self.nodes.len()>MAX_INK_NODES||
            self.nodes.iter().any(|v|!v.valid())||!self.style.check()||
            words(&self.color).is_none()||words(&self.fill).is_none()||
            !(0.1..=2400.).contains(&self.width)||!(0.0..=1.0).contains(&self.opacity)||
            self.shape.as_ref().is_some_and(|s|!s.valid()){
            return Err(INVALID.into());
        }
        Ok(())
    }
}
#[derive(Clone,Debug,Default,PartialEq,Serialize,Deserialize)]
pub struct Paths{
    pub items:Vec<Curve>,
    #[serde(default,skip_serializing_if="std::ops::Not::not")]
    pub ink:bool,
    #[serde(flatten)]
    pub rest:Extras,
}
impl Paths{
    pub fn single(c:Curve)->Self{Self{items:vec![c],..Default::default()}}
    pub fn validate(&self)->Result<()>{
        let (count,nodes)=if self.ink{(MAX_INK_CURVES,MAX_INK_NODES)}else{(MAX_CURVES,MAX_NODES)};
        if self.items.is_empty()&&!self.ink{return Err("路径中没有可用的轮廓".into());}
        if self.items.len()>count{return Err(RANGE.into());}
        let mut seen=BTreeSet::new();let mut sum=0;
        for c in &self.items{
            sum+=c.nodes.len();
            if sum>nodes{return Err(RANGE.into());}
            if !seen.insert(&c.id){return Err("同一路径中存在重复轮廓标识".into());}
            c.validate()?;
        }
        Ok(())
    }
    pub fn push(&mut self,mut curve:Curve)->Result<usize>{
        curve.validate()?;
        let (count,nodes)=if self.ink{(MAX_INK_CURVES,MAX_INK_NODES)}else{(MAX_CURVES,MAX_NODES)};
        if self.items.len()>=count||self.items.iter().map(|c|c.nodes.len()).sum::<usize>()+curve.nodes.len()>nodes{return Err(RANGE.into());}
        if self.items.iter().any(|c|c.id==curve.id){
            let used:BTreeSet<_>=self.items.iter().map(|c|c.id.as_str()).collect();
            curve.id=(1..=count).map(|i|format!("c{i}")).find(|id|!used.contains(id.as_str())).ok_or(RANGE)?;
        }
        self.items.push(curve);Ok(self.items.len()-1)
    }
}

#[derive(Clone,Debug,PartialEq,Serialize,Deserialize)]
pub struct Named{pub id:String,pub name:String,pub vector:Paths,#[serde(flatten)]pub rest:Extras}
#[derive(Clone,Debug,PartialEq,Serialize,Deserialize)]
pub struct Clip{pub id:String,pub flatness:f64,#[serde(flatten)]pub rest:Extras}
#[derive(Clone,Debug,Default,PartialEq,Serialize,Deserialize)]
pub struct Book{
    pub items:Vec<Named>,
    #[serde(default,skip_serializing_if="Option::is_none")]
    pub clip:Option<Clip>,
    #[serde(flatten)]
    pub rest:Extras,
}
impl Book{
    pub fn validate(&self)->Result<()>{
        if self.items.len()>MAX_PATHS{return Err("工程最多可存储 999 条路径".into());}
        let mut seen=BTreeSet::new();
        for row in &self.items{
            if row.id=="work" || !valid_id(&row.id) || !seen.insert(row.id.as_str())
                ||row.name.chars().count()>120||row.name.trim().is_empty()||row.name.chars().any(char::is_control){
                return Err(INVALID.into());
            }
            row.vector.validate()?;
        }
        if let Some(clip)=&self.clip&&(!seen.contains(clip.id.as_str())||
            !(clip.flatness==0.||(0.2..=100.).contains(&clip.flatness))){return Err("剪贴路径引用无效".into());}
        Ok(())
    }
    pub fn add(&mut self,title:&str,vector:Paths)->Result<String>{
        if self.items.len()>=MAX_PATHS{return Err(RANGE.into());}
        vector.validate()?;
        let base:String=title.trim().chars().filter(|c|!c.is_control()).take(113).collect();
        let base=if base.is_empty(){"路径"}else{&base};
        let names:BTreeSet<_>=self.items.iter().map(|r|r.name.as_str()).collect();
        let ids:BTreeSet<_>=self.items.iter().map(|r|r.id.as_str()).collect();
        let name=(1..=MAX_PATHS+1).map(|i|if i==1{base.to_owned()}else{format!("{base} {i}")})
            .find(|n|!names.contains(n.as_str())).ok_or(RANGE)?;
        let id=(1..=MAX_PATHS+1).map(|i|format!("path-{i}")).find(|n|!ids.contains(n.as_str())).ok_or(RANGE)?;
        self.items.push(Named{id:id.clone(),name,vector,rest:Extras::new()});Ok(id)
    }
    pub fn remove(&mut self,id:&str)->bool{
        let n=self.items.len();self.items.retain(|p|p.id!=id);
        if self.clip.as_ref().is_some_and(|v|v.id==id){self.clip=None;}
        self.items.len()!=n
    }
}
