//! Incremental retouching. Each session reads from one immutable document,
//! emits only touched pages and preserves pointer order between worker batches.
use mousedraw_canvas::{Blend,Brush,Color,Coord,Depth,Document,InkPoint,Tool,Tiles,Tile,Change,blend_at,
    effect,interpolate,mul,rgba8,rgba16,tiles,CLEAR,EDGE,SIDE,PIXELS};
use mousedraw_ink::{Dab,PaintMode,PreviewSampler,Stroke,Surface};
use mousedraw_tone::{word,MAX};
use mousedraw_workset::Context;
use std::{collections::BTreeSet,sync::Arc};
mod source;
mod dab;
pub mod repair;
pub use source::{Map,Range,Reference,Sampler};
const LIMIT:&str="修饰笔迹超出本次内存预算，请分成较短的笔迹";
const NO_SOURCE:&str="按 Alt 点按画布或使用取样按钮选取来源";
const SCRATCH:usize=15<<20;

#[derive(Clone,Copy,Debug,PartialEq,Eq)]
pub enum Kind{Clone,Pattern,Dodge,Burn,Blur,Sharpen,Push,Spot,Heal}
impl Kind{
    pub fn command(code:u16)->Option<Self>{
        Some(match code{275=>Self::Clone,346=>Self::Pattern,277=>Self::Dodge,278=>Self::Burn,
            344=>Self::Blur,345=>Self::Sharpen,283=>Self::Push,279=>Self::Spot,280=>Self::Heal,_=>return None})
    }
    pub fn label(self)->&'static str{
        match self{Self::Clone=>"仿制图章",Self::Pattern=>"图案图章",Self::Dodge=>"减淡",Self::Burn=>"加深",
            Self::Blur=>"模糊",Self::Sharpen=>"锐化",Self::Push=>"液化推移",Self::Spot=>"污点修复画笔",Self::Heal=>"修复画笔"}
    }
    pub fn stamp(self)->bool{matches!(self,Self::Clone|Self::Pattern)}
}
#[derive(Clone)]
pub struct Recipe{
    pub kind:Kind,
    pub brush:Brush,
    pub strength:f32,
    pub blend:Blend,
    pub map:Map,
    pub smooth:bool,
    pub impression:bool,
    pub seed:u64,
    pub repair:repair::Repair,
    pub preview_opacity:u16,
}
impl Recipe{
    pub fn new(kind:Kind,brush:Brush)->Self{
        Self{kind,brush,strength:1.,blend:Blend::Normal,map:Map::default(),smooth:true,impression:false,seed:1,repair:repair::Repair::default(),preview_opacity:49151}
    }
}
pub fn editable(doc:&Document)->Result<(),String>{
    let l=doc.active_layer();
    if !doc.editable(l.id){return Err("请先解锁并显示目标图层".into())}
    if doc.edit_mask{
        if l.mask.is_none(){return Err("未找到目标蒙版".into())}
    }else if l.group||l.lock_pixels||effect::protected(l){
        return Err("请选择可修改的像素图层或蒙版".into())
    }
    Ok(())
}

struct Field{
    size:Coord,tiles:Tiles,dirty:BTreeSet<Coord>,
    allocated:usize,capacity:usize,over:bool,
    scratch:Box<[Color;SIDE]>,
}
impl Field{
    fn new(size:Coord,capacity:usize)->Self{
        Self{size,tiles:Tiles::default(),dirty:BTreeSet::new(),allocated:0,capacity,over:false,scratch:Box::new([CLEAR;SIDE])}
    }
}
impl Surface for Field{
    fn size(&self)->Coord{self.size}
    fn row(&self,x:u32,y:u32)->&[Color]{self.tiles.row(x,y,self.size[0])}
    fn row_mut(&mut self,x:u32,y:u32)->&mut [Color]{
        let key=tiles::coord(x,y);
        if self.tiles.tile(key).is_none(){
            if self.allocated>=self.capacity{
                self.over=true;
                let n=((EDGE-x%EDGE).min(self.size[0]-x)) as usize;
                self.scratch[..n].fill(CLEAR);
                return &mut self.scratch[..n]
            }
            self.allocated+=1
        }
        self.dirty.insert(key);
        self.tiles.row_mut(x,y,self.size[0])
    }
    fn has_baseline(&self)->bool{true}
    fn reset_to_baseline(&mut self){
        self.dirty.extend(self.tiles.iter().map(|(key,_)|key));
        self.tiles=Tiles::default();self.allocated=0;
    }
}
fn set_page(out:&mut Tiles,original:&Tiles,key:Coord,pixels:Vec<Color>,empty:Color){
    if pixels.iter().all(|&p|p==empty){out.set(key,None)}
    else if let Some(p)=original.tile(key)&&p.matches_pixels(&pixels){out.set(key,Some(p.clone()))}
    else{out.set(key,Some(Arc::new(Tile::from_pixels(pixels).expect("retouch page"))))}
}
struct Target{
    doc:Document,base:Tiles,work:Tiles,output:Tiles,
    empty:Color,lock:bool,
    touched:BTreeSet<Coord>,dirty:BTreeSet<Coord>,capacity:usize,
}
impl Target{
    fn new(doc:Document,capacity:usize)->Result<Self,String>{
        editable(&doc)?;
        let layer=doc.active_layer();
        let lock=!doc.edit_mask&&layer.alpha_lock;
        let base=if doc.edit_mask{layer.mask.clone().ok_or("无蒙版")?}else{layer.pixels.clone()};
        let empty=if doc.edit_mask{[0,0,0,layer.mask_default]}else{CLEAR};
        Ok(Self{doc,work:base.clone(),output:base.clone(),base,empty,lock,touched:Default::default(),dirty:Default::default(),capacity})
    }
    fn mark(&mut self,key:Coord)->Result<(),String>{
        self.touched.insert(key);
        if self.touched.len()>self.capacity{return Err(LIMIT.into())}
        self.dirty.insert(key);Ok(())
    }
    fn publish(&mut self,ctx:&Context)->Result<Change,String>{
        let mut changes=Change::None;
        let selection=self.doc.selection.as_ref();
        for key in std::mem::take(&mut self.dirty){
            ctx.checkpoint()?;
            let src=self.work.tile(key);
            let dst=self.base.tile(key);
            if self.doc.depth==Depth::Sixteen&&!self.lock&&selection.is_none(){
                self.output.set(key,src.cloned())
            }else{
                let [w,h]=self.doc.tile_size(key);
                let mut result=dst.map_or_else(||vec![self.empty;PIXELS],|p|p.read_pixels().into_owned());
                for y in 0..h{
                    let span=selection.map(|s|s.row(key[0]*EDGE,key[1]*EDGE+y));
                    for x in 0..w as usize{
                        let k=y as usize*SIDE+x;
                        let old=result[k];
                        let mut p=src.map_or(self.empty,|t|t.pixel(k));
                        if p==old{continue}
                        if self.lock{
                            if p[3]==0||old[3]==0{continue}
                            p[3]=old[3]
                        }
                        if let Some(mask)=span{
                            if mask[x]==0{continue}
                            p=interpolate(old,p,mask[x])
                        }
                        result[k]=if self.doc.depth==Depth::Eight{rgba16(rgba8(p))}else{p}
                    }
                }
                set_page(&mut self.output,&self.base,key,result,self.empty)
            }
            changes.mark(key);
        }
        Ok(changes)
    }
    fn visible(&self)->Document{
        let mut d=self.doc.clone();
        if d.edit_mask{d.active_mut().mask=Some(self.output.clone())}
        else{d.active_mut().pixels=self.output.clone()}
        d
    }
    fn modified(&self)->bool{
        self.touched.iter().any(|&key|{
            let a=self.base.tile(key);let b=self.output.tile(key);
            match (a,b){
                (None,None)=>false,(Some(x),Some(y))=>!Arc::ptr_eq(x,y)&&!x.same_pixels(y),
                (Some(t),None)|(None,Some(t))=>t.rows().flatten().any(|p|*p!=self.empty),
            }
        })
    }
}

struct Stamp{
    ink:Option<Stroke>,coverage:Field,source:Sampler,blend:Blend,impression:bool,
}
impl Stamp{
    fn next(&mut self,points:&[InkPoint],up:Option<InkPoint>,target:&mut Target,ctx:&Context)->Result<(),String>{
        let mut scratch=Vec::new();
        for &point in points{
            ctx.checkpoint()?;
            self.ink.as_mut().ok_or("仿制笔触已经结束")?.push_into(point,&mut self.coverage,&mut scratch);
            scratch.clear();
            if self.coverage.over{return Err(LIMIT.into())}
        }
        if let Some(p)=up&&let Some(ink)=self.ink.take(){
            ink.finish_at(p,&mut self.coverage);
            if self.coverage.over{return Err(LIMIT.into())}
        }
        for key in std::mem::take(&mut self.coverage.dirty){
            ctx.checkpoint()?;
            target.mark(key)?;
            let original=target.base.tile(key);
            let Some(mask)=self.coverage.tiles.tile(key)else{
                target.work.set(key,original.cloned());continue
            };
            let mut pixels=original.map_or_else(||vec![target.empty;PIXELS],|p|p.read_pixels().into_owned());
            let [w,h]=target.doc.tile_size(key);
            for y in 0..h{
                if y&15==0{ctx.checkpoint()?}
                let gy=key[1]*EDGE+y;
                for x in 0..w{
                    let k=y as usize*SIDE+x as usize;
                    let opacity=mask.pixel(k)[3];if opacity==0{continue}
                    let gx=key[0]*EDGE+x;
                    let mut p=self.source.get(gx as f64,gy as f64);
                    if p[3]==0{continue}
                    let old=pixels[k];
                    if self.impression&&old[3]>0{
                        let proxy=blend_at(old,[p[0],p[1],p[2],65535],65535,Blend::Color,gx,gy);
                        p[..3].copy_from_slice(&proxy[..3]);
                    }
                    pixels[k]=if target.doc.edit_mask{
                        let v=word(0.30*p[0] as f64+0.59*p[1] as f64+0.11*p[2] as f64);
                        let f=mul(opacity,p[3]) as f64/MAX;
                        [0,0,0,word(f*v as f64+(1.-f)*old[3] as f64)]
                    }else if target.lock{
                        if old[3]==0{old}else{
                            let mut q=blend_at([old[0],old[1],old[2],65535],p,opacity,self.blend,gx,gy);
                            q[3]=old[3];q
                        }
                    }else{blend_at(old,p,opacity,self.blend,gx,gy)}
                }
            }
            set_page(&mut target.work,&target.base,key,pixels,target.empty);
        }
        Ok(())
    }
}
enum Paint{Stamp(Box<Stamp>),Local(Box<dab::Local>),Repair(Box<repair::RepairStroke>)}
pub struct Session{
    target:Target,paint:Paint,kind:Kind,done:bool,
}
impl Session{
    pub fn new(doc:Document,recipe:Recipe,source:Option<Reference>,budget:usize)->Result<Self,String>{
        if !recipe.strength.is_finite()||!recipe.brush.size.is_finite(){return Err("修饰画笔参数无效".into())}
        let capacity=(budget.saturating_sub(SCRATCH))/(4*tiles::BYTES);
        if capacity==0{return Err(LIMIT.into())}
        let target=Target::new(doc,capacity)?;
        let size=target.doc.dimensions();let kind=recipe.kind;
        let mut brush=recipe.brush;
        brush.size=brush.size.clamp(1.,1200.);
        brush.paint_mode=PaintMode::default();
        brush.wetness=0.;brush.color_pickup=0.;brush.drag=0.;brush.dilution=0.;brush.pigment_load=1.;
        let paint=if kind.stamp(){
            let sampler=Sampler::new(source.ok_or(NO_SOURCE)?,recipe.map,recipe.smooth)?;
            let ink=Stroke::new(brush,Tool::Brush,[65535;4],recipe.seed);
            Paint::Stamp(Box::new(Stamp{ink:Some(ink),source:sampler,blend:recipe.blend,impression:recipe.impression,
                coverage:Field::new(size,capacity)}))
        }else if matches!(kind,Kind::Spot|Kind::Heal){
            let mut options=recipe.repair;
            if kind==Kind::Heal{options.method=repair::Method::Manual;}
            Paint::Repair(Box::new(repair::RepairStroke::new(brush,options,source,(size,capacity,budget),recipe.seed,recipe.preview_opacity)))
        }else{
            Paint::Local(Box::new(dab::Local::new(kind,brush,size,recipe.seed,recipe.strength.clamp(0.,1.))))
        };
        Ok(Self{target,paint,kind,done:false})
    }
    pub fn advance(&mut self,points:&[InkPoint],up:Option<InkPoint>,ctx:&Context)->Result<Change,String>{
        if self.done{return Err("修饰笔触已经结束".into())}
        ctx.checkpoint()?;
        match &mut self.paint{
            Paint::Stamp(stamp)=>stamp.next(points,up,&mut self.target,ctx)?,
            Paint::Local(local)=>local.next(points,up,&mut self.target,ctx)?,
            Paint::Repair(stroke)=>{
                let changes=stroke.next(points,up,&mut self.target,ctx)?;
                self.done=up.is_some();return Ok(changes)
            }
        }
        self.done=up.is_some();
        self.target.publish(ctx)
    }
    pub fn preview(&self)->Document{self.target.visible()}
    pub fn touched(&self)->&BTreeSet<Coord>{&self.target.touched}
    pub fn name(&self)->&'static str{self.kind.label()}
    pub fn finish(self)->Result<Document,String>{
        if !self.done{return Err("笔触尚未结束".into())}
        if !self.target.modified(){return Err("修饰范围内没有可修改的像素".into())}
        Ok(self.target.visible())
    }
}
#[cfg(test)]
mod tests;
