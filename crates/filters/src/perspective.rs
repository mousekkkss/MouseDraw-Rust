//! Vanishing-point workspace. Only plane calibration and measurements belong
//! to the document. Surface artwork is a temporary, ordered set of layers.
use mousedraw_canvas::{Coord,Document,Tiles,Color,Brush,InkPoint,CLEAR,tiles,EDGE,PIXELS,SIDE,Tile,Blend,Depth,blend_at,mul,rgba16,rgba8};
use mousedraw_workset::Context;
use mousedraw_tone::{word,MAX};
use serde::{Deserialize,Serialize};
use std::{collections::BTreeSet,sync::Arc};
use crate::retouch::{Range,Reference,Map,Sampler};
mod geometry;
pub use geometry::*;
mod art;
pub use art::*;
mod atlas;
mod raster;
pub use raster::*;
mod export;
pub use export::*;
#[cfg(test)] mod tests;

pub const KEY:&str="mousedraw.perspective-plane.v1";
const OLD:&str="mds1.root";
const LEGACY_LIMIT:usize=16<<20;
const DATA_LIMIT:usize=4<<20;
const MEMORY:&str="消失点图像超出内存预算，请缩小绘制范围或降低输出尺寸";
const INVALID:&str="平面或测量数据异常，原数据已保留";
pub const COLOR_LIST:[&str;6]=["#1486d0","#0ba384","#b65361","#9161c0","#da8730","#3973c6"];
pub const UNITS:[(&str,&str);7]=[("px","像素"),("mm","毫米"),("cm","厘米"),("m","米"),("in","英寸"),("ft","英尺"),("unit","自定单位")];

#[derive(Clone,Debug,PartialEq,Serialize,Deserialize)]
pub struct Gauge{
    pub id:String,pub a:Point,pub b:Point,#[serde(default)]pub name:String,
}
#[derive(Clone,Debug,PartialEq,Serialize,Deserialize)]
pub struct Link{pub parent:String,pub edge:usize,pub angle:f64}
#[derive(Clone,Debug,PartialEq,Serialize,Deserialize)]
pub struct Plane{
    pub id:String,pub name:String,pub points:[Point;4],
    pub width:f64,pub height:f64,pub grid:f64,pub color:String,
    #[serde(default="yes")]pub visible:bool,#[serde(default)]pub locked:bool,
    #[serde(default="px")]pub unit:String,#[serde(default="one")]pub factor:f64,
    #[serde(default)]pub gauges:Arc<Vec<Gauge>>,
    #[serde(default,skip_serializing_if="Option::is_none")]pub link:Option<Link>,
}
fn yes()->bool{true}
fn px()->String{"px".to_owned()}
fn one()->f64{1.}
fn valid_id(s:&str)->bool{(1..=96).contains(&s.len())&&s.bytes().all(|b|b.is_ascii_alphanumeric()||b==b'_'||b==b'-')}
fn valid_name(name:&str)->bool{name.chars().count()<=96&&!name.chars().any(char::is_control)}
fn free_id<'a>(prefix:&str,existing:impl Iterator<Item=&'a str>)->String{
    let used=existing.collect::<BTreeSet<_>>();
    for n in 1..=used.len()+1{
        let id=format!("{prefix}_{n}");
        if !used.contains(id.as_str()){return id}
    }
    unreachable!()
}
impl Plane{
    pub fn tint(&self)->[u8;3]{
        let rgb=self.color.strip_prefix('#').and_then(|hex|u32::from_str_radix(hex,16).ok()).unwrap_or(0x1486d0);
        [(rgb>>16)as u8,(rgb>>8)as u8,rgb as u8]
    }
    pub fn editable(&self)->Result<(),String>{
        if !self.visible||self.locked{Err("请选择可见且未锁定的平面".into())}else{Ok(())}
    }
    pub fn measure(&self,g:&Gauge)->[f64;2]{
        let d=self.metric(g.b-g.a);
        [d.len()*self.factor,d.y.atan2(d.x).to_degrees()]
    }
    pub fn calibrate(&mut self,at:usize,value:f64)->Result<(),String>{
        let g=self.gauges.get(at).ok_or("请先选择测量线")?;
        let factor=value/self.metric(g.b-g.a).len();
        if !(1e-8..=1e8).contains(&factor){return Err("已知长度无效，请输入正数".into())}
        self.factor=factor;Ok(())
    }
    pub fn add_gauge(&mut self,a:Point,b:Point)->Result<usize,String>{
        self.editable()?;
        if self.gauges.len()>=256{return Err("每个平面最多保留 256 条测量".into())}
        if !a.inside()||!b.inside()||(a-b).len()<1e-7{return Err("测量线两端需要在平面内分开".into())}
        let id=free_id("g",self.gauges.iter().map(|v|v.id.as_str()));
        let idx=self.gauges.len();
        Arc::make_mut(&mut self.gauges).push(Gauge{id,a,b,name:String::new()});Ok(idx)
    }
    pub fn grid_lines(&self,limit:usize)->Vec<[Point;2]>{
        let mut lines=vec![];
        let Ok(t)=self.transform()else{return lines};
        if self.grid<0.125||limit==0{return lines}
        for i in 0..2{
            let n=self.edge(i)/self.grid;
            let step=(n/limit as f64).ceil().max(1.)/n;
            for k in 1..=limit{
                let v=k as f64*step;
                if v>=1.-1e-8{break}
                let at=|end|if i==0{Point::new(v,end)}else{Point::new(end,v)};
                if let (Some(a),Some(b))=(t.map(at(0.)),t.map(at(1.))){lines.push([a,b])}
            }
        }
        lines
    }
}
#[derive(Clone,Debug,PartialEq,Serialize,Deserialize)]
#[serde(default,rename_all="camelCase")]
pub struct Book{
    pub items:Vec<Plane>,pub active:String,pub show_grid:bool,pub show_gauges:bool,
    pub multi:bool,pub link_grid:bool,
}
impl Default for Book{
    fn default()->Self{Self{items:vec![],active:String::new(),show_grid:true,show_gauges:true,multi:false,link_grid:false}}
}
fn old_root(doc:&Document)->Result<Option<serde_json::Value>,String>{
    let Some(raw)=doc.metadata.get(OLD)else{return Ok(None)};
    if raw.len()>LEGACY_LIMIT{return Err("旧版工程元数据过大，无法读取平面".into())}
    serde_json::from_str(raw).map(Some).map_err(|_|"旧版工程元数据无法解析，已保留原数据".into())
}
impl Book{
    pub fn validate(&self)->Result<(),String>{
        if self.items.len()>48{return Err("每个工程最多保存 48 个平面".into())}
        let mut ids=BTreeSet::new();
        for p in &self.items{
            p.transform()?;
            if !valid_name(&p.name)||!valid_id(&p.id)||![p.width,p.height].iter().all(|v|(0.01..=1e6).contains(v))
                ||!(0.125..=1e6).contains(&p.grid)||!(1e-8..=1e8).contains(&p.factor)
                ||!UNITS.iter().any(|(u,_)|*u==p.unit)||p.color.len()!=7||!p.color.starts_with('#')
                ||!p.color.bytes().skip(1).all(|b|b.is_ascii_hexdigit())||p.gauges.len()>256{return Err(INVALID.into())}
            if let Some(l)=&p.link&&(!ids.contains(l.parent.as_str())||l.edge>=4||!(-178.0..=178.).contains(&l.angle)){
                return Err("邻接关系无效，保留原有平面".into())
            }
            if !ids.insert(p.id.as_str()){return Err("平面标识重复".into())}
            let mut marks=BTreeSet::new();
            for g in p.gauges.iter(){
                if !valid_id(&g.id)||!marks.insert(&g.id)||!valid_name(&g.name)||!g.a.inside()||!g.b.inside(){return Err(INVALID.into())}
            }
        }
        Ok(())
    }
    pub fn load(doc:&Document)->Result<Self,String>{
        let mut book:Self=if let Some(raw)=doc.metadata.get(KEY){
            if raw.len()>DATA_LIMIT{return Err(INVALID.into())}
            serde_json::from_str(raw).map_err(|_|INVALID)?
        }else if let Some(mut root)=old_root(doc)?&&let Some(data)=root.pointer_mut("/extra/planes").filter(|v|!v.is_null()){
            serde_json::from_value(data.take()).map_err(|_|INVALID)?
        }else{return Ok(Self::default())};
        book.validate()?;
        if book.current().is_none(){book.active=book.items.last().map(|p|p.id.clone()).unwrap_or_default();}
        Ok(book)
    }
    pub fn store(&self,doc:&mut Document)->Result<(),String>{
        self.validate()?;
        let raw=serde_json::to_string(self).map_err(|_|INVALID)?;
        if raw.len()>DATA_LIMIT{return Err(INVALID.into())}
        if let Some(mut root)=old_root(doc)?&&let Some(extra)=root.get_mut("extra").and_then(|v|v.as_object_mut())&&extra.contains_key("planes"){
            if self.items.is_empty(){extra.remove("planes");}else{extra.insert("planes".into(),serde_json::to_value(self).map_err(|_|INVALID)?);}
            let legacy=root.to_string();
            if legacy.len()>LEGACY_LIMIT{return Err(INVALID.into())}
            doc.metadata.insert(OLD.into(),legacy.into());
        }
        if self.items.is_empty(){doc.metadata.remove(KEY);}else{doc.metadata.insert(KEY.into(),raw.into());}
        Ok(())
    }
    /// Update plane geometry only when applying a document-space transform.
    /// Surface coordinates and calibrated physical distances stay invariant.
    pub fn project(doc:&mut Document,scale:f64,point:impl Fn([f64;2])->[f64;2])->Result<(),String>{
        if !doc.metadata.contains_key(KEY)&&!doc.metadata.contains_key(OLD){return Ok(())}
        let mut book=Self::load(doc)?;
        if book.items.is_empty(){return Ok(())}
        if !scale.is_finite()||scale<=0.{return Err("平面缩放比例无效".into())}
        for p in &mut book.items{
            p.points=p.points.map(|q|{let [x,y]=point([q.x,q.y]);Point::new(x,y)});
            p.width*=scale;p.height*=scale;p.grid=(p.grid*scale).max(0.125);
            if p.unit!="px"{p.factor/=scale}
        }
        book.store(doc)
    }
    pub fn index(&self)->Option<usize>{self.items.iter().position(|p|p.id==self.active)}
    pub fn current(&self)->Option<&Plane>{self.items.get(self.index()?)}
    pub fn current_mut(&mut self)->Option<&mut Plane>{let at=self.index()?;self.items.get_mut(at)}
    pub fn hit(&self,xy:Point)->Option<(&Plane,Point)>{
        self.current().into_iter().chain(self.items.iter().rev()).filter(|p|p.visible)
            .find_map(|p|Some((p,p.transform().ok()?.hit(xy)?)))
    }
    pub fn add(&mut self,size:Coord,quad:Option<[Point;4]>)->Result<(),String>{
        let n=self.items.len();
        if n>=48{return Err("平面数量已达 48 个".into())}
        let offset=(n%6)as f64*0.026;
        let points=quad.unwrap_or_else(||CORNERS.map(|q|Point::new((0.21+0.58*q.x+offset)*size[0]as f64,(0.23+0.54*q.y+offset)*size[1]as f64)));
        Transform::new(points)?;
        let [a,b,c,d]=points;
        let width=((b-a).len()+(d-c).len())*0.5;
        let height=((d-a).len()+(b-c).len())*0.5;
        if width>1e6||height>1e6{return Err("平面尺寸过大".into())}
        let id=free_id("face",self.items.iter().map(|p|p.id.as_str()));
        let mut number=n+1;
        while self.items.iter().any(|p|p.name==format!("平面 {number}")){number+=1}
        self.active=id.clone();
        self.items.push(Plane{id,name:format!("平面 {number}"),points,width,height,grid:(width.min(height)/7.).round().max(1.),
            color:COLOR_LIST[n%COLOR_LIST.len()].into(),visible:true,locked:false,unit:px(),factor:1.,gauges:Default::default(),link:None});
        Ok(())
    }
    pub fn duplicate(&mut self,size:Coord)->Result<(),String>{
        let mut p=self.current().ok_or("请选择平面")?.clone();
        p.points=p.points.map(|q|q+Point::new(size[0]as f64,size[1]as f64)*0.03);
        self.add(size,Some(p.points))?;
        let at=self.items.last_mut().unwrap();
        p.id=at.id.clone();p.name=format!("{} 副本",p.name.chars().take(90).collect::<String>());
        p.link=None;p.locked=false;p.visible=true;p.color=at.color.clone();*at=p;Ok(())
    }
    pub fn remove(&mut self){
        let id=self.active.clone();
        self.items.retain(|p|p.id!=id);
        for p in &mut self.items{if p.link.as_ref().is_some_and(|l|l.parent==id){p.link=None}}
        self.active=self.items.last().map(|p|p.id.clone()).unwrap_or_default();
    }
    pub fn extend(&mut self,size:Coord,edge:usize,angle:Option<f64>)->Result<(),String>{
        let p=self.current().ok_or("请先建立平面")?.clone();
        p.editable()?;
        let width=p.edge(edge);
        let height=(width*0.72).min(p.edge((edge%4)+1)*0.62).max(0.25);
        let sign=p.transform()?.signed_area.signum();
        let mut last="请检查邻接平面的折角".to_owned();
        for a in angle.into_iter().chain([-90.,90.,-60.,60.,0.].into_iter().filter(|_|angle.is_none())){
            let points=match p.folded(size,edge,a,height){Ok(v)=>v,Err(e)=>{last=e;continue}};
            if angle.is_none()&&Transform::new(points)?.signed_area.signum()!=sign{continue}
            self.add(size,Some(points))?;
            let child=self.items.last_mut().unwrap();
            child.width=width;child.height=height;child.grid=p.grid;child.unit=p.unit;child.factor=p.factor;
            child.link=Some(Link{edge,angle:a,parent:p.id});return Ok(())
        }
        Err(last)
    }
    pub fn update(&mut self,plane:Plane,size:Coord)->Result<(),String>{
        let mut next=self.clone();
        let i=next.items.iter().position(|p|p.id==plane.id).ok_or("平面已被删除")?;
        let grid_changed=next.items[i].grid!=plane.grid;
        let grid=plane.grid;
        next.items[i]=plane;
        if self.link_grid&&grid_changed{for p in &mut next.items{if !p.locked{p.grid=grid}}}
        next.validate()?;
        let mut changed=BTreeSet::new();
        changed.insert(next.items[i].id.clone());
        for index in i..next.items.len(){
            let (prior,rest)=next.items.split_at_mut(index);
            let row=&mut rest[0];
            if let Some(link)=&row.link&&(index==i||changed.contains(&link.parent)){
                let base=prior.iter().find(|p|p.id==link.parent).ok_or("父平面不存在")?;
                row.width=base.edge(link.edge);
                row.points=base.folded(size,link.edge,link.angle,row.height)?;
                changed.insert(row.id.clone());
            }
        }
        *self=next;Ok(())
    }
}
