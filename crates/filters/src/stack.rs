use crate::{Focus,Recipe,from_key};
use mousedraw_canvas::{Blend,Document,Layer,LayerId,Selection,Tile,Tiles,effect,tiles};
use serde::{Serialize,Deserialize};
use serde_json::Value;
use std::sync::Arc;

pub const STEPS:usize=24;
const INVALID:&str="可编辑滤镜数据异常，已保留原图和可见结果";
const UNKNOWN:&str="滤镜组含有当前版本尚不能重算的效果，已保留原始数据";
const LIMIT:usize=8<<20;

#[derive(Clone)]
pub enum Mask {
    Coverage(Selection),
    Luma(Tiles),
    Plane(Tiles,u16),
}
impl Mask {
    pub fn base(&self)->u16 {
        match self{ Self::Coverage(s)=>s.base(),Self::Luma(_)=>0,Self::Plane(_,base)=>*base }
    }
    pub fn pages(&self)->usize {
        match self{Self::Coverage(s)=>s.bytes()/(mousedraw_canvas::PIXELS*2),Self::Luma(t)|Self::Plane(t,_)=>t.len()}
    }
    pub fn value(&self,x:u32,y:u32)->u16 {
        match self{ Self::Coverage(s)=>s.value(x,y),Self::Luma(t)=>Self::luma(t.pixel(x,y)),
            Self::Plane(t,base)=>t.tile(tiles::coord(x,y)).map_or(*base,|p|p.pixels()[tiles::offset(x,y)][3]) }
    }
    pub(crate) fn luma(p:[u16;4])->u16{
        let linear=2126.*p[0] as f64+7152.*p[1] as f64+722.*p[2] as f64;
        mousedraw_tone::word(linear*p[3] as f64/(65535.*10000.))
    }
    pub fn tiles(&self)->Tiles {
        match self{
            Self::Plane(t,_)=>t.clone(),
            Self::Luma(t)=>{
                let mut result=Tiles::default();
                for (k,page) in t.iter(){
                    let values=page.pixels().iter().map(|&p|[0,0,0,Self::luma(p)]).collect();
                    let tile=Tile::from_pixels(values).expect("luma page size");
                    result.set(k,Some(Arc::new(tile)))
                }
                result
            }
            Self::Coverage(s)=>{
                let mut t=Tiles::default();
                for (key,vals) in s.iter(){
                    let p=Tile::from_pixels(vals.iter().map(|&v|[0,0,0,v]).collect()).expect("selection page size");
                    t.set(key,Some(Arc::new(p)));
                }
                t
            }
        }
    }
    pub fn selection(&self,size:[u32;2])->Result<Selection,String>{
        match self {
            Self::Coverage(s) if s.size()==size=>Ok(s.clone()),
            Self::Coverage(_)=>Err(INVALID.into()),
            Self::Luma(_)=>Self::Plane(self.tiles(),0).selection(size),
            Self::Plane(t,base)=>{
                let mut s=Selection::new(size,*base);
                for (key,page) in t.iter(){
                    s.set_page(key,page.pixels().iter().map(|c|c[3]).collect())?;
                }
                Ok(s)
            }
        }
    }
}
#[derive(Debug,Clone,Serialize,Deserialize,PartialEq)]
pub enum Op{ Grade(crate::Grade), Liquify(Arc<crate::liquify::Liquify>), Develop(Arc<crate::Develop>), Matting(crate::Matting), Gallery(Arc<crate::Gallery>), Filter(Recipe), Automatic(mousedraw_tone::Automatic), Tone(Arc<mousedraw_tone::Adjustment>) }
impl Op{
    pub fn name(&self)->&'static str{
        match self{Self::Grade(_)=>"调色",Self::Liquify(_)=>"液化",Self::Develop(_)=>"Camera Raw 显影",Self::Matting(m)=>m.mode.name(),Self::Gallery(g)=>g.name(),Self::Tone(a)=>a.name(), Self::Automatic(mode)=>match mode {mousedraw_tone::Automatic::Tone=>"自动色调",mousedraw_tone::Automatic::Contrast=>"自动对比度",mousedraw_tone::Automatic::Color=>"自动颜色",mousedraw_tone::Automatic::Desaturate=>"去色"},Self::Filter(r)=>crate::definition(r.code).map_or("未知滤镜",|d|d.name) }
    }
    pub fn validate(&self)->Result<(),String>{
        match self{Self::Grade(g)=>g.validate(),Self::Liquify(m)=>m.validate(),Self::Develop(d)=>d.validate(),Self::Matting(m)=>m.validate(),Self::Gallery(g)=>g.validate(),Self::Filter(r)=>r.validate(),Self::Automatic(_)=>Ok(()),Self::Tone(a)=>a.validate()}
    }
}
#[derive(Clone)]
pub struct Step{
    pub op:Op,pub enabled:bool,pub opacity:u16,pub blend:Blend,
    pub focus:Option<Focus>,
    pub mask:Option<Mask>,pub mask_enabled:bool,pub depth:Option<Mask>,
}
impl Step{
    pub fn new(op:Op,selection:Option<&Selection>)->Self{
        Self{op,focus:None,enabled:true,opacity:65535,blend:Blend::Normal,mask:selection.cloned().map(Mask::Coverage),
            mask_enabled:true,depth:None}
    }
    pub fn validate(&self)->Result<(),String>{
        self.op.validate()?;
        if let Some(f)=self.focus{
            f.validate()?;
            if matches!(self.op,Op::Liquify(_)){return Err("液化请使用冻结蒙版".into());}
        }
        Ok(())
    }
    pub fn active(&self)->bool{self.enabled&&self.opacity>0}
}
#[derive(Serialize,Deserialize)]
struct Record {
    #[serde(default,skip_serializing_if="Option::is_none")]
    focus:Option<Focus>,
    op:Op,enabled:bool,opacity:u16,blend:Blend,mask:Option<u16>,mask_enabled:bool,depth:Option<u16>
}

#[derive(Clone)]
pub struct Stack {pub base:Tiles,pub steps:Vec<Step>,pub editing:bool}
impl Stack{
    pub fn read(d:&Document,id:LayerId)->Result<Option<Self>,String>{
        let l=d.layer(id).ok_or(INVALID)?;
        if let Some(data)=l.metadata.get(effect::STACK){
            if data.len()>LIMIT{return Err(INVALID.into())}
            let records:Vec<Record>=serde_json::from_str(data).map_err(|_|UNKNOWN)?;
            if !(1..=STEPS).contains(&records.len()){return Err(INVALID.into())}
            let load=|key:&str|d.planes.get(key).cloned().ok_or(INVALID.to_string());
            let base=load(&effect::source_key(id))?;
            let mut steps=Vec::with_capacity(records.len());
            for (i,r) in records.into_iter().enumerate(){
                let mask=if let Some(v)=r.mask{Some(Mask::Plane(load(&effect::mask_key(id,i))?,v))}else{None};
                let depth=if let Some(v)=r.depth{Some(Mask::Plane(load(&effect::depth_key(id,i))?,v))}else{None};
                let step=Step{op:r.op,focus:r.focus,enabled:r.enabled,opacity:r.opacity,blend:r.blend,mask,depth,mask_enabled:r.mask_enabled};
                step.validate()?;
                steps.push(step);
            }
            return Ok(Some(Self{base,steps,editing:effect::editing(l)}))
        }
        if effect::has_stack(l){return old_stack(d,l).map(Some)}
        Ok(None)
    }
    pub fn source(&self,l:&Layer)->Tiles{if self.editing{l.pixels.clone()}else{self.base.clone()}}
    pub fn store(&self,d:&mut Document,id:LayerId)->Result<(),String>{
        if self.steps.len()>STEPS{return Err("一个图层最多可应用 24 项可编辑滤镜".into())}
        let mut records=Vec::with_capacity(self.steps.len());
        for s in &self.steps{
            s.validate()?;
            records.push(Record{op:s.op.clone(),focus:s.focus,enabled:s.enabled,opacity:s.opacity,blend:s.blend,
                mask:s.mask.as_ref().map(Mask::base),depth:s.depth.as_ref().map(Mask::base),mask_enabled:s.mask_enabled});
        }
        let text=serde_json::to_string(&records).map_err(|e|e.to_string())?;
        if text.len()>LIMIT{return Err(INVALID.into())}
        clear(d,id)?;
        if self.steps.is_empty(){return Ok(())}
        let mut n=d.planes.len()+1;
        for s in &self.steps{n+=usize::from(s.mask.is_some())+usize::from(s.depth.is_some())}
        if n>4096{return Err("滤镜源图和蒙版数量超过工程容量".into())}
        d.planes.insert(effect::source_key(id),self.base.clone());
        for (i,s) in self.steps.iter().enumerate(){
            if let Some(m)=&s.mask{d.planes.insert(effect::mask_key(id,i),m.tiles());}
            if let Some(m)=&s.depth{d.planes.insert(effect::depth_key(id,i),m.tiles());}
        }
        let l=d.layer_mut(id).ok_or(INVALID)?;
        l.metadata.insert(effect::STACK.into(),text.into());
        if self.editing{l.metadata.insert(effect::SOURCE_EDIT.into(),"true".into());}
        Ok(())
    }
}
fn legacy_name(n:&Value)->Result<String,String>{
    n.as_u64().map(|i|format!("mds1.plane.{i}")).ok_or(INVALID.into())
}
fn color(v:&Value,fallback:[u8;3])->[u8;3]{
    let Some(s)=v.as_str().and_then(|s|s.strip_prefix('#')) else{return fallback};
    if s.len()!=6||!s.is_ascii(){return fallback}
    u32::from_str_radix(s,16).map(|n|[(n>>16) as u8,(n>>8) as u8,n as u8]).unwrap_or(fallback)
}
fn old_stack(d:&Document,l:&Layer)->Result<Stack,String>{
    let raw=l.metadata.get(effect::OLD_ROW).ok_or(INVALID)?;
    if raw.len()>LIMIT{return Err(UNKNOWN.into())}
    let row:Value=serde_json::from_str(raw).map_err(|_|INVALID)?;
    let load=|v:&Value|d.planes.get(&legacy_name(v)?).cloned().ok_or(INVALID.to_string());
    let base=load(&row["filterBase"])?;
    let list=row["filters"].as_array().ok_or(INVALID)?;
    if !(1..=STEPS).contains(&list.len()){return Err(INVALID.into())}
    let mut steps=vec![];
    for f in list{
        let key=f["id"].as_str().ok_or(INVALID)?;
        let op=if key=="liquify"{
            let model:crate::liquify::Liquify=serde_json::from_value(f["liquify"].clone()).map_err(|_|INVALID)?;
            model.validate()?;
            Op::Liquify(Arc::new(model))
        }else if matches!(key,"blurGallery"|"lensBlur"){
            let v=&f["gallery"];
            if v["version"]!=1||!v["mode"].is_string(){return Err(UNKNOWN.into())}
            let g:crate::Gallery=serde_json::from_value(v.clone()).map_err(|_|UNKNOWN)?;
            if (g.mode==crate::Mode::Lens)!=(key=="lensBlur"){return Err(INVALID.into())}
            g.validate()?;
            Op::Gallery(Arc::new(g))
        }else{
            let def=from_key(key).ok_or(UNKNOWN)?;
            let mut r=def.defaults(color(&f["fg"],[0;3]),color(&f["bg"],[255;3]));
            let values=f["values"].as_array().ok_or(INVALID)?;
            for ((x,p),v) in r.values.iter_mut().zip(def.params).zip(values){
                *x=v.as_f64().ok_or(INVALID)?.clamp(p.low,p.high)
            }
            Op::Filter(r)
        };
        let mut step=Step::new(op,None);
        step.opacity=mousedraw_tone::word(f["opacity"].as_f64().unwrap_or(1.)*65535.);
        step.enabled=f["enabled"]!=false;
        step.mask_enabled=f["maskEnabled"]!=false;
        if let Some(name)=f["blend"].as_str(){step.blend=Blend::from_code(name).ok_or(UNKNOWN)?}
        if !f["mask"].is_null(){step.mask=Some(Mask::Plane(load(&f["mask"])?,0))}
        if !f["depthMap"].is_null(){step.depth=Some(Mask::Plane(load(&f["depthMap"])?,0))}
        steps.push(step)
    }
    Ok(Stack{base,steps,editing:false})
}
pub(crate) fn clear(d:&mut Document,id:LayerId)->Result<(),String>{
    let key=effect::plane_prefix(id);
    d.planes.retain(|name,_|!name.starts_with(&key));
    let l=d.layer_mut(id).ok_or(INVALID)?;
    l.metadata.remove(effect::STACK);l.metadata.remove(effect::SOURCE_EDIT);
    let Some(legacy)=l.metadata.get(effect::OLD_ROW).cloned()else{return Ok(())};
    if !legacy.contains("filterBase"){return Ok(())}
    let mut row:Value=serde_json::from_str(&legacy).map_err(|_|INVALID)?;
    if row["filterBase"].is_null(){return Ok(())}
    let mut retired=vec![legacy_name(&row["filterBase"])?];
    for s in row["filters"].as_array().ok_or(INVALID)?{
        for f in ["mask","depthMap"]{if !s[f].is_null(){retired.push(legacy_name(&s[f])?)}}
    }
    let map=row.as_object_mut().ok_or(INVALID)?;
    for k in ["filterBase","filters","editingSource"]{map.remove(k);}
    l.metadata.insert(effect::OLD_ROW.into(),row.to_string().into());
    if !d.layers.iter().any(|other|other.id!=id&&other.metadata.get(effect::OLD_ROW)==Some(&legacy)){
        for name in retired{d.planes.remove(&name);}
    }
    Ok(())
}
