//! Project annotations, color samplers, calibrated measurements and region statistics.
use mousedraw_canvas::{Color,Depth,Document,Coord,sample_span,tiles};
use mousedraw_paths::{Extras,ROOT};
pub use mousedraw_paths::Point;
use mousedraw_workset::Context;
use serde::{Deserialize,Serialize};
use std::{collections::{BTreeMap,BTreeSet},sync::Arc};

pub const MAX_POINTS:usize=40_000;
pub const MAX_GROUPS:usize=256;
pub const MAX_NOTES:usize=512;
pub const MAX_ROWS:usize=4096;
pub const MAX_SPOTS:usize=10;
pub const SIZES:[u32;7]=[1,3,5,11,31,51,101];
pub const PALETTE:[[u8;3];8]=[[233,41,55],[21,116,202],[0,148,120],[213,150,16],[131,70,233],[219,68,143],[24,138,153],[225,112,35]];
pub const COLOR:&str="mousedraw.color.v1";
pub type Result<T>=std::result::Result<T,String>;
const BAD:&str="测量数据无效，已保留原工程数据";
const LIMIT:&str="已达到测量数据容量限制，请先导出或减少记录";
const MEMORY:&str="测量所需内存超出预算，请缩小选区或只记录汇总";
const MIB:usize=1<<20;
mod store;
mod log;
mod regions;
mod export;
mod paint;
#[cfg(test)]
mod tests;
pub use store::transform;
pub use log::{Source,Column,Record,Histogram,Bins,stamp};
pub use regions::{Analysis,Summary,Metric,Gray,analyze};
pub use export::{Format,write};
pub use paint::{sample,Marker,Corner,Position,scale_bar};

pub fn rgb(s:&str)->Option<[u8;3]>{mousedraw_paths::words(s).map(|v|v.map(|n|(n/257)as u8))}
pub fn hex(value:[u8;3])->String{mousedraw_paths::hex(value.map(|n|n as u16*257))}
pub fn number(v:f64)->String{
    if !v.is_finite(){return "—".into();}
    if v!=0.&&!(1e-4..1e10).contains(&v.abs()){return format!("{v:.5e}");}
    let text=format!("{v:.4}");
    let n=text.trim_end_matches('0').trim_end_matches('.');
    if n=="-0"{"0".into()}else{n.into()}
}
fn valid_text(s:&str,limit:usize)->bool{!s.contains('\0')&&s.chars().count()<=limit}
fn valid_id(s:&str)->bool{!s.is_empty()&&s.len()<=96&&s.bytes().all(|b|b.is_ascii_alphanumeric()||matches!(b,b'-'|b'_'))}
fn unique<'a>(ids:impl Iterator<Item=&'a str>)->bool{
    let mut used=BTreeSet::new();ids.into_iter().all(|s|valid_id(s)&&used.insert(s))
}
fn next_id<'a>(ids:impl Iterator<Item=&'a str>,prefix:&str)->String{
    let taken:BTreeSet<_>=ids.collect();
    (1..=taken.len()+1).map(|n|format!("{prefix}-{n}")).find(|s|!taken.contains(s.as_str())).unwrap()
}
#[derive(Clone,Debug,Serialize,Deserialize,PartialEq)]
#[serde(default)]
pub struct Scale{
    pub pixels:f64,pub units:f64,pub unit:String,pub recheck:bool,
    #[serde(flatten)]pub extra:Extras,
}
impl Default for Scale{
    fn default()->Self{Self{pixels:1.,units:1.,unit:"px".into(),recheck:false,extra:Extras::new()}}
}
impl Scale{
    pub fn valid(&self)->bool{
        (1e-6..=1e9).contains(&self.pixels)&&(1e-6..=1e9).contains(&self.units)&&!self.unit.trim().is_empty()&&valid_text(&self.unit,32)
    }
    pub fn ratio(&self)->f64{self.units/self.pixels}
    pub fn physical(unit:&str,dpi:f64)->Option<Self>{
        if unit=="px"{return Some(Self::default());}
        let units=match unit{"in"=>1.,"cm"=>2.54,"mm"=>25.4,"pt"=>72.,"pc"=>6.,_=>return None};
        let v=Self{pixels:dpi,units,unit:unit.into(),..Default::default()};
        v.valid().then_some(v)
    }
    pub fn label(&self)->String{format!("{} px = {} {}",number(self.pixels),number(self.units),self.unit)}
}
#[derive(Clone,Copy,Debug,PartialEq,Serialize,Deserialize)]
pub struct Line{
    pub a:Point,pub b:Point,
    #[serde(skip_serializing_if="Option::is_none")]pub c:Option<Point>,
}
#[derive(Clone,Copy,Debug,PartialEq,Eq)]
pub enum Handle{Origin,End,Second,Body}
#[derive(Clone,Copy,Debug)]
pub struct Measurement{
    pub position:Point,pub delta:Point,pub length:f64,pub second:Option<f64>,pub angle:f64,pub straighten:f64
}
impl Line{
    pub fn valid(self)->bool{
        self.a.valid()&&self.b.valid()&&(self.b-self.a).norm()>=1e-6&&
            self.c.is_none_or(|p|p.valid()&&(p-self.a).norm()>=1e-6)
    }
    pub fn read(self,scale:&Scale)->Measurement{
        let ratio=scale.ratio();
        let u=self.b-self.a;
        let v=self.c.map(|q|q-self.a);
        let slope=(-u.y).atan2(u.x).to_degrees();
        Measurement{position:self.a*ratio,delta:u*ratio,length:u.norm()*ratio,second:v.map(|v|v.norm()*ratio),
            angle:v.map_or(slope,|v|u.cross(v).abs().atan2(u.dot(v)).to_degrees()),
            straighten:slope-(slope/90.).round()*90.}
    }
    pub fn map(self,convert:impl Fn(Point)->Point)->Self{Self{a:convert(self.a),b:convert(self.b),c:self.c.map(convert)}}
    pub fn hit(self,point:Point,radius:f64)->Option<Handle>{
        let near=|p:Point|(point-p).norm()<=radius;
        if near(self.a){return Some(Handle::Origin);}
        if near(self.b){return Some(Handle::End);}
        if self.c.is_some_and(near){return Some(Handle::Second);}
        let touches=|end:Point|{
            let span=end-self.a;
            let t=(point-self.a).dot(span)/span.dot(span).max(1e-14);
            near(self.a+span*t.clamp(0.,1.))
        };
        (touches(self.b)||self.c.is_some_and(touches)).then_some(Handle::Body)
    }
    pub fn drag(self,handle:Handle,start:Point,to:Point,shift:bool)->Self{
        let lock=|base:Point|{
            let dir=to-base;
            let step=std::f64::consts::FRAC_PI_4;
            if shift{base+Point::from_angle((dir.y.atan2(dir.x)/step).round()*step)*dir.norm()}else{to}
        };
        match handle{
            Handle::Body=>self.map(|q|q+(to-start)),Handle::Origin=>Self{a:lock(self.b),..self},
            Handle::End=>Self{b:lock(self.a),..self},Handle::Second=>Self{c:Some(lock(self.a)),..self},
        }
    }
}
#[derive(Clone,Debug,PartialEq,Serialize,Deserialize)]
pub struct Group{
    pub id:String,pub name:String,pub color:String,pub size:u8,pub label:u8,pub visible:bool,
    #[serde(deserialize_with="store::points")]pub points:Arc<Vec<Point>>,
    #[serde(flatten)]pub extra:Extras,
}
impl Group{
    fn new(index:usize,id:String)->Self{
        Self{id,name:format!("计数组 {}",index+1),color:hex(PALETTE[index%PALETTE.len()]),size:5,label:14,visible:true,
            points:Arc::default(),extra:Extras::new()}
    }
    fn valid(&self)->bool{
        !self.name.trim().is_empty()&&valid_text(&self.name,128)&&rgb(&self.color).is_some()&&(1..=10).contains(&self.size)
            &&(8..=72).contains(&self.label)&&self.points.iter().all(|p|p.valid())
    }
}
#[derive(Clone,Debug,PartialEq,Serialize,Deserialize)]
pub struct Note{
    pub id:String,#[serde(flatten)]pub at:Point,
    #[serde(default)]pub author:String,#[serde(default)]pub title:String,pub text:String,pub color:String,
    #[serde(default)]pub date:String,#[serde(default)]pub open:bool,
    #[serde(flatten)]pub extra:Extras,
}
impl Note{
    fn valid(&self)->bool{
        self.at.valid()&&valid_text(&self.author,80)&&valid_text(&self.title,80)&&valid_text(&self.text,8192)
            &&rgb(&self.color).is_some()&&valid_text(&self.date,80)
    }
}
#[derive(Clone,Copy,Debug,PartialEq,Serialize,Deserialize)]
pub struct Spot{
    #[serde(flatten)]pub at:Point,pub size:u32,
}
impl Spot{pub fn valid(self)->bool{self.at.valid()&&SIZES.contains(&self.size)}}
#[derive(Clone,Copy,Debug,PartialEq,Serialize,Deserialize)]
pub struct Hidden{
    pub index:usize,#[serde(flatten)]pub spot:Spot,
}
#[derive(Clone,Copy,Debug,PartialEq,Serialize,Deserialize)]
#[serde(default)]
pub struct Show{pub ruler:bool,pub counts:bool,pub notes:bool,pub samples:bool}
impl Default for Show{fn default()->Self{Self{ruler:false,counts:true,notes:true,samples:true}}}
#[derive(Clone,Debug,PartialEq,Serialize,Deserialize)]
#[serde(default,rename_all="camelCase")]
pub struct Book{
    #[serde(skip_serializing_if="Option::is_none")]pub line:Option<Line>,
    pub scale:Scale,
    #[serde(deserialize_with="store::groups")]pub groups:Vec<Group>,
    pub active:String,
    #[serde(deserialize_with="store::notes")]pub notes:Vec<Note>,
    pub show:Show,pub next:u32,
    #[serde(deserialize_with="store::records")]pub log:Arc<Vec<Record>>,
    #[serde(deserialize_with="store::columns")]pub columns:Vec<Column>,
    #[serde(skip_serializing_if="Vec::is_empty",deserialize_with="store::hidden")]pub hidden_samples:Vec<Hidden>,
    #[serde(skip)]pub samples:Vec<Spot>,
    #[serde(flatten)]pub extra:Extras,
}
impl Default for Book{
    fn default()->Self{
        let first=Group::new(0,"count-1".into());
        Self{line:None,scale:Scale::default(),active:first.id.clone(),groups:vec![first],notes:vec![],show:Show::default(),
            next:1,columns:Column::standard(),log:Arc::default(),hidden_samples:vec![],samples:vec![],extra:Extras::new()}
    }
}
impl Book{
    pub fn validate(&self)->Result<()>{
        if self.groups.is_empty()||self.groups.len()>MAX_GROUPS||self.count()>MAX_POINTS||self.notes.len()>MAX_NOTES
            ||self.samples.len()+self.hidden_samples.len()>MAX_SPOTS||self.log.len()>MAX_ROWS{return Err(LIMIT.into());}
        if !self.scale.valid()||self.line.is_some_and(|l|!l.valid())||!self.groups.iter().all(Group::valid)
            ||!self.notes.iter().all(Note::valid)||!self.samples.iter().copied().all(Spot::valid)
            ||self.hidden_samples.iter().any(|s|s.index>=MAX_SPOTS||!s.spot.valid())
            ||!self.log.iter().all(Record::valid)||self.next==0||self.next>1_000_000_001||
            !unique(self.groups.iter().map(|g|g.id.as_str()))||!unique(self.notes.iter().map(|g|g.id.as_str()))
            ||!unique(self.log.iter().map(|g|g.id.as_str()))||self.columns.is_empty()||self.columns.len()>Column::ALL.len(){
            return Err(BAD.into());
        }
        Ok(())
    }
    pub fn count(&self)->usize{self.groups.iter().map(|g|g.points.len()).sum()}
    pub fn active_index(&self)->usize{self.groups.iter().position(|g|g.id==self.active).unwrap_or(0)}
    pub fn group(&self)->&Group{&self.groups[self.active_index()]}
    pub fn group_mut(&mut self)->&mut Group{let i=self.active_index();&mut self.groups[i]}
    pub fn add_group(&mut self,points:Vec<Point>)->Result<()>{
        let n=self.groups.len();
        if n>=MAX_GROUPS||self.count()+points.len()>MAX_POINTS{return Err(LIMIT.into());}
        if !points.iter().all(|q|q.valid()){return Err(BAD.into());}
        let id=next_id(self.groups.iter().map(|g|g.id.as_str()),"count");
        let mut group=Group::new(n,id.clone());
        group.points=Arc::new(points);self.groups.push(group);self.active=id;self.show.counts=true;Ok(())
    }
    pub fn add_note(&mut self,p:Point,author:String,color:[u8;3])->Result<usize>{
        if self.notes.len()>=MAX_NOTES{return Err(LIMIT.into());}
        let id=next_id(self.notes.iter().map(|g|g.id.as_str()),"note");
        let note=Note{id,at:p,author,title:String::new(),text:String::new(),date:stamp(),open:true,color:hex(color),extra:Extras::new()};
        if !note.valid(){return Err(BAD.into());}
        self.notes.push(note);self.show.notes=true;Ok(self.notes.len()-1)
    }
}
