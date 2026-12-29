//! Content-aware scaling of one layer or layer mask. Energy and monotone
//! coordinate maps are bounded independently of the full resolution planes.
//! Original pixels are sampled just once, one destination tile at a time.
use super::{Color,Coord,Document,Result,Selection,Work,Layer,Tiles,Depth,EDGE,PIXELS,SIDE,FULL,CLEAR,
    BYTES,mul,rgba8,quantize,store,alpha,geometry::{self,Kernel}};
use mousedraw_canvas::{Blend,effect,vector_mask,tiles};
use mousedraw_selection as sel;
use serde::{Deserialize, Serialize};
use std::sync::Arc;
mod energy;
mod protection;
mod raster;
#[cfg(test)]
mod tests;

pub type Point=[f64;2];
pub const SIDE_LIMIT:f64=32768.;
const BAD:&str="缩放参数超出范围";
const CHANGED:&str="图层或选区已变化，请重新打开内容识别缩放";
const MAX_MARKS:usize=1024;
const MAX_POINTS:usize=131072;

#[derive(Clone,Copy,Debug,PartialEq,Eq,Default,Serialize,Deserialize)]
pub enum Scope{#[default] Contents,Canvas,Selection}
#[derive(Clone,Copy,Debug,PartialEq,Eq,Default,Serialize,Deserialize)]
pub enum Quality{Quick,#[default] Normal,Fine}
#[derive(Clone,Copy,Debug,PartialEq,Eq,Default,Serialize,Deserialize)]
pub enum Guard{#[default] None,Selection,Mask,Opacity,Channel(usize)}
#[derive(Clone,Copy,Debug,PartialEq,Eq,Serialize,Deserialize)]
pub enum Pen{Protect,Reduce,Erase}
#[derive(Clone,Copy,Debug,PartialEq,Serialize,Deserialize)]
pub struct Dot{pub point:Point,pub pressure:f32}
#[derive(Clone,Debug,PartialEq,Serialize,Deserialize)]
pub struct Mark{pub pen:Pen,pub size:f32,pub opacity:f32,pub points:Vec<Dot>}
#[derive(Clone,Debug,PartialEq,Default,Serialize,Deserialize)]
pub struct Protection{pub source:Guard,pub inverted:bool,pub skin:bool,pub marks:Vec<Arc<Mark>>}
impl Protection{
    pub fn active(&self)->bool{self.source!=Guard::None||self.skin||!self.marks.is_empty()}
    pub fn add(&mut self,mark:Mark)->Result<()>{
        if self.marks.len()>=MAX_MARKS||self.marks.iter().map(|m|m.points.len()).sum::<usize>()+mark.points.len()>MAX_POINTS{
            return Err("保护笔迹过多，请先保存保护通道".into());
        }
        mark.validate()?;
        self.marks.push(Arc::new(mark));Ok(())
    }
}
impl Mark{
    fn validate(&self)->Result<()>{
        if !(1.0..=4096.).contains(&self.size)||!(0.0..=1.).contains(&self.opacity)||self.points.is_empty()
            ||self.points.iter().any(|d|!(0.0..=1.).contains(&d.pressure)||d.point.iter().any(|v|!v.is_finite()||v.abs()>1_000_000.)){
            return Err("保护笔画无效".into());
        }
        Ok(())
    }
}

#[derive(Clone,Copy,Debug,Default,PartialEq,Serialize,Deserialize)]
pub struct Rect{pub x:f64,pub y:f64,pub w:f64,pub h:f64}
impl Rect{
    fn bounds([x,y,u,v]:[u32;4])->Self{Self{x:x as f64,y:y as f64,w:(u-x)as f64,h:(v-y)as f64}}
    pub fn at(self,[u,v]:Point)->Point{[self.x+self.w*u,self.y+self.h*v]}
    pub fn reference(self,anchor:u8)->Point{self.at(anchor_unit(anchor))}
    pub fn uv(self,[x,y]:Point)->Point{[(x-self.x)/self.w,(y-self.y)/self.h]}
    pub fn intersects(self,size:Coord)->bool{
        self.x<size[0] as f64&&self.y<size[1] as f64&&self.x+self.w>0.&&self.y+self.h>0.
    }
}
pub fn anchor_unit(anchor:u8)->Point{[f64::from(anchor%3)/2.,f64::from(anchor/3)/2.]}
#[derive(Clone,Debug)]
pub struct Setup{
    pub size:Coord,pub layer:u64,pub mask:bool,pub contents:Rect,pub selection:Option<Rect>,
    pub copy_required:bool,pub linked:bool,pub choices:Vec<(Guard,String)>,
}
impl Setup{
    pub fn area(&self,scope:Scope)->Result<Rect>{
        match scope{
            Scope::Contents=>Ok(self.contents),
            Scope::Selection=>self.selection.ok_or_else(||"当前没有选区".into()),
            Scope::Canvas=>Ok(Rect::bounds([0,0,self.size[0],self.size[1]]))
        }
    }
    pub fn start(&self)->State{
        let scope=if self.selection.is_some(){Scope::Selection}else{Scope::Contents};
        let area=self.selection.unwrap_or(self.contents);
        State{scope,source:area,target:area,quality:Quality::Normal,guard:Protection::default(),amount:1.,
            anchor:4,relative:false,linked:false,copy:self.copy_required,linked_masks:true,
            kernel:Kernel::Cubic,save_channel:false}
    }
}

pub fn inspect(d:&Document,w:&Work<'_>)->Result<Setup>{
    w.checkpoint()?;
    d.validate()?;
    let l=d.active_layer();
    let mask=d.edit_mask;
    if !d.editable(l.id)||l.lock_position||d.ancestors(l.id).any(|p|p.lock_position)||!mask&&l.lock_pixels{
        return Err("请先显示并解锁图层与位置".into());
    }
    if !mask&&(l.group||effect::adjustment(l)){return Err("请选择单个包含像素的图层或图层蒙版".into());}
    if mask&&l.mask.is_none(){return Err("当前图层没有蒙版".into());}
    let size=d.dimensions();
    let contents=if mask&&l.mask_default>0{Rect::bounds([0,0,size[0],size[1]])}
        else{Rect::bounds(geometry::bounds(l.plane(mask),size,w)?.ok_or("当前图层没有可缩放的内容")?)};
    let selection=d.selection.as_ref().and_then(Selection::bounds).map(Rect::bounds);
    let vector=mousedraw_paths::layer_mask(l)?;
    let mut choices=vec![(Guard::None,"无".into())];
    if selection.is_some(){choices.push((Guard::Selection,"当前选区".into()));}
    if !mask{
        if l.mask.is_some()||vector.is_some(){choices.push((Guard::Mask,"图层蒙版".into()));}
        choices.push((Guard::Opacity,"图层不透明区域".into()));
    }
    for c in sel::channels(d)?{choices.push((Guard::Channel(c.plane),c.name));}
    let linked=!mask&&(l.mask.is_some()&&l.mask_linked||vector.is_some_and(|m|m.linked));
    let copy_required=!mask&&(effect::protected(l)||effect::has_stack(l)||l.metadata.contains_key("mousedraw.crop.pixels"));
    Ok(Setup{size,layer:l.id,mask,contents,selection,copy_required,linked,choices})
}

#[derive(Clone,Debug,PartialEq,Serialize,Deserialize)]
pub struct State{
    pub scope:Scope,pub source:Rect,pub target:Rect,pub anchor:u8,pub relative:bool,pub linked:bool,
    pub amount:f32,pub quality:Quality,pub guard:Protection,pub kernel:Kernel,
    pub copy:bool,pub linked_masks:bool,pub save_channel:bool,
}
impl State{
    pub fn use_scope(&mut self,setup:&Setup,scope:Scope)->Result<()>{
        self.source=setup.area(scope)?;self.target=self.source;self.scope=scope;Ok(())
    }
    pub fn coordinate(&self)->Point{
        let [x,y]=self.target.reference(self.anchor);
        if !self.relative{return [x,y];}
        let [a,b]=self.source.reference(self.anchor);
        [x-a,y-b]
    }
    pub fn shift(&mut self,dx:f64,dy:f64){
        self.target.x=(self.target.x+dx).clamp(-65536.,65536.);
        self.target.y=(self.target.y+dy).clamp(-65536.,65536.);
    }
    fn resize(&mut self,mut w:f64,mut h:f64,anchor:u8,lock:bool,vertical:bool){
        let t=self.target;
        let [x,y]=t.reference(anchor);
        let [u,v]=anchor_unit(anchor);
        if lock{
            let scale=if vertical{h/t.h}else{w/t.w};
            let high=SIDE_LIMIT/t.w.max(t.h);
            let scale=scale.clamp((1./t.w.min(t.h)).min(high),high);
            w=t.w*scale;h=t.h*scale;
        }
        let w=w.clamp(1.,SIDE_LIMIT);
        let h=h.clamp(1.,SIDE_LIMIT);
        self.target=Rect{x:(x-w*u).clamp(-65536.,65536.),y:(y-h*v).clamp(-65536.,65536.),w,h};
    }
    pub fn dimension(&mut self,vertical:bool,n:f64,percent:bool){
        let t=self.target;
        let n=if percent{n*(if vertical{self.source.h}else{self.source.w})/100.}else{n};
        let (w,h)=if vertical{(t.w,n)}else{(n,t.h)};
        self.resize(w,h,self.anchor,self.linked,vertical);
    }
    pub fn drag(&mut self,handle:u8,[mut dx,mut dy]:Point,lock:bool,center:bool,snap:bool){
        if handle>8{return;}
        let round=|n:f64|if snap{n.round()}else{n};
        if handle==4{
            if lock{if dx.abs()>dy.abs(){dy=0.;}else{dx=0.;}}
            self.shift(round(dx),round(dy));return;
        }
        let t=self.target;
        let [u,v]=anchor_unit(handle);
        let factor=if center{2.}else{1.};
        let w=if u==0.5{t.w}else{round(t.w+(2.*u-1.)*dx*factor)};
        let h=if v==0.5{t.h}else{round(t.h+(2.*v-1.)*dy*factor)};
        let vertical=u==0.5||v!=0.5&&(h/t.h-1.).abs()>(w/t.w-1.).abs();
        self.resize(w,h,if center{4}else{8-handle},lock||self.linked,vertical);
    }
    pub fn changed(&self)->bool{
        let (a,b)=(self.source,self.target);
        [a.x-b.x,a.y-b.y,a.w-b.w,a.h-b.h].iter().any(|n|n.abs()>1e-6)
    }
    pub fn check(&self,setup:&Setup)->Result<()>{
        let t=self.target;
        if self.source!=setup.area(self.scope)?||self.anchor>8||!(0.0..=1.).contains(&self.amount)
            ||!(1.0..=SIDE_LIMIT).contains(&t.w)||!(1.0..=SIDE_LIMIT).contains(&t.h)
            ||!(-65536.0..=65536.).contains(&t.x)||!(-65536.0..=65536.).contains(&t.y){return Err(BAD.into());}
        if !t.intersects(setup.size){return Err("目标完全移出画布，请把缩放框移回画面".into());}
        if !setup.choices.iter().any(|c|c.0==self.guard.source){return Err("保护来源已失效".into());}
        if setup.mask&&(self.copy||self.save_channel||self.guard.skin){return Err("请在图层像素模式下使用此选项".into());}
        if setup.copy_required&&!self.copy{return Err("当前图层需要输出为缩放副本".into());}
        if self.guard.marks.len()>MAX_MARKS||self.guard.marks.iter().map(|m|m.points.len()).sum::<usize>()>MAX_POINTS{return Err(BAD.into());}
        for m in &self.guard.marks{m.validate()?;}
        Ok(())
    }
}

pub struct Preview{
    pub size:Coord,pub base:Vec<u8>,pub result:Vec<u8>,pub overlay:Vec<u8>,pub analysis:Coord,
}
pub fn preview(d:&Document,setup:&Setup,q:&State,side:u32,w:&mut Work<'_>)->Result<Preview>{
    check_source(d,setup,q)?;
    let (field,grid)=energy::analyze(d,q,true,w,&mut |_|{})?;
    raster::preview(d,q,&field,grid,side.clamp(64,1280),w)
}
fn check_source(d:&Document,setup:&Setup,q:&State)->Result<()>{
    if d.active!=setup.layer||d.dimensions()!=setup.size||d.edit_mask!=setup.mask{return Err(CHANGED.into());}
    q.check(setup)
}
pub fn apply(doc:&mut Document,setup:&Setup,q:&State,w:&mut Work<'_>,mut progress:impl FnMut(f32))->Result<()>{
    check_source(doc,setup,q)?;
    if inspect(doc,w)?.area(q.scope)?!=q.source{return Err(CHANGED.into());}
    if !q.changed()&&!q.save_channel{return Err("请先调整缩放框或选择保存保护区域".into());}
    let mut next=doc.clone();
    if q.save_channel{
        if !q.guard.active(){return Err("请先设置保护区域".into());}
        protection::save(&mut next,q,w)?;
        progress(0.08);
    }
    if q.changed(){
        let (field,_)=energy::analyze(doc,q,false,w,&mut |p|progress(0.08+p*0.48))?;
        raster::apply(&mut next,doc,q,&field,w,&mut |p|progress(0.56+p*0.43))?;
    }
    w.checkpoint()?;next.validate()?;
    *doc=next;progress(1.);Ok(())
}
