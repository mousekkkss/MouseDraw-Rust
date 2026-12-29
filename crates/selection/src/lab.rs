//! Local selection analysis. All coverage and final pixel decisions remain
//! in document space. A reduced frame only guides the scene classifiers.
use super::*;
use mousedraw_canvas::{Color,Document,Tiles,Tile,CLEAR};
use std::sync::Arc;
mod range;
mod scene;
mod matte;
mod marks;
pub use scene::{pick_object,enclosed};

#[derive(Clone,Copy,PartialEq,Eq,Debug)]
pub enum Kind{Range,Focus,Subject,Sky,Objects,Refine}
#[derive(Clone,Copy,PartialEq,Eq,Debug)]
pub enum Tone{Sampled,Red,Yellow,Green,Cyan,Blue,Magenta,Skin,Highlights,Midtones,Shadows,Luma,Opaque,Transparent}
#[derive(Clone,Copy,PartialEq,Eq,Debug)]
pub enum Detect{Auto,Alpha,Border,Subject,Selection}
#[derive(Clone,Copy,PartialEq,Eq,Debug)]
pub enum Pen{Add,Remove,Foreground,Background,Edge,Lasso,Cut}
#[derive(Clone,Debug)]
pub struct Stroke{
    pub pen:Pen,pub points:Vec<Point>,pub diameter:f32,pub hardness:f32,pub opacity:f32,
}
#[derive(Clone,Copy,Debug)]
pub struct Sample{pub point:Point,pub color:Color,pub negative:bool}
#[derive(Clone,Debug)]
pub struct Analysis{
    pub kind:Kind,pub source:Source,pub origin:Option<Input>,pub combine:Mode,pub invert:bool,pub clip:bool,
    pub tone:Tone,pub samples:Vec<Sample>,pub fuzz:f32,pub local:bool,pub reach:f32,pub low:f32,pub high:f32,
    pub focus:f32,pub auto_focus:bool,pub noise:f32,pub auto_noise:bool,pub soft:bool,
    pub subject:f32,pub center:f32,pub prefer_alpha:bool,pub largest:bool,
    pub sky:f32,pub horizon:f32,pub twilight:bool,
    pub detect:Detect,pub threshold:f32,pub cutoff:u16,pub minimum:u64,pub diagonal:bool,pub holes:bool,pub gap:f32,
    pub radius:f32,pub detail:bool,pub smart:bool,pub smooth:f32,pub feather:f32,pub contrast:f32,pub shift:f32,
    pub strokes:Vec<Stroke>,pub cleanup:f32,
}
impl Analysis{
    pub fn new(kind:Kind)->Self{
        Self{kind,source:Source::Merged,origin:None,combine:Mode::Replace,invert:false,clip:false,
            tone:Tone::Sampled,samples:vec![],fuzz:40.,local:false,reach:0.55,low:60.,high:194.,
            focus:0.5,auto_focus:true,noise:0.15,auto_noise:true,soft:true,
            subject:0.5,center:0.38,prefer_alpha:true,largest:false,sky:0.5,horizon:0.75,twilight:false,
            detect:Detect::Auto,threshold:17.,cutoff:1,minimum:1,diagonal:false,holes:false,gap:0.,
            radius:match kind{Kind::Sky|Kind::Subject=>3.,Kind::Focus=>2.,_=>0.},
            smart:true,detail:false,smooth:0.,feather:0.,contrast:0.,shift:0.,strokes:Vec::new(),cleanup:0.,
        }
    }
    fn validate(&self)->Result<()>{
        if [self.reach,self.focus,self.noise,self.subject,self.center,self.sky,self.horizon,self.contrast,self.cleanup].iter()
            .any(|v|!(0.0..=1.0).contains(v))
            ||[self.fuzz,self.low,self.high,self.threshold].iter().any(|v|!(0.0..=255.0).contains(v))
            ||[self.radius,self.smooth,self.feather,self.shift.abs(),self.gap].iter().any(|v|!(0.0..=512.0).contains(v))
            ||self.radius>128.||self.samples.len()>256||self.strokes.len()>2048
            ||self.samples.iter().flat_map(|s|s.point).any(|x|!x.is_finite())
            ||self.strokes.iter().any(|s|!(0.1..=4096.).contains(&s.diameter)||!(0.0..=1.0).contains(&s.hardness)
                ||!(0.0..=1.0).contains(&s.opacity)||s.points.len()>262144
                ||s.points.iter().flatten().any(|n|!n.is_finite()||n.abs()>1_000_000.)){
            return Err(INVALID.into());
        }
        Ok(())
    }
}
fn smooth(a:f32,b:f32,x:f32)->f32{
    if a==b{return if x>=a{1.}else{0.};}
    let u=((x-a)/(b-a)).clamp(0.,1.);
    u*u*(3.-2.*u)
}
fn coverage(p:f32)->u16{(p*65535.).round().clamp(0.,65535.) as u16}
pub fn analyze(doc:&Document,options:&Analysis,w:Work<'_>)->Result<Selection>{
    w.check()?;options.validate()?;
    let o=options;
    let mut value=match o.kind{
        Kind::Range=>range::field(doc,o,w)?,
        Kind::Focus|Kind::Subject|Kind::Sky=>scene::field(doc,o,w)?,
        Kind::Refine=>{
            let input=o.origin.unwrap_or_else(||Input::new(if doc.selection.is_some(){Source::Selection}else{Source::Layer(doc.active)},Component::Alpha));
            extract(doc,input,true,w)?
        }
        Kind::Objects=>{
            let mut m=match o.detect{
                Detect::Alpha=>extract(doc,Input::new(o.source,Component::Alpha),false,w)?,
                Detect::Selection=>doc.selection.clone().ok_or("请先建立选区")?,
                Detect::Subject=>{
                    let mut s=o.clone();s.kind=Kind::Subject;scene::field(doc,&s,w)?
                }
                Detect::Auto|Detect::Border=>enclosed(doc,o.source,None,o.threshold,o.detect==Detect::Border,w)?,
            };
            if o.gap>0. {
                m=modify(&m,Modify::Expand,o.gap,true,Corner::Round,w.reserve(m.bytes())?)?;
                m=modify(&m,Modify::Contract,o.gap,true,Corner::Round,w.reserve(m.bytes())?)?;
            }
            if o.holes{m=fill_holes(&m,w.reserve(m.bytes())?)?;}
            m
        }
    };
    if o.invert{w.reserve(value.bytes())?;value.invert();}
    let mut edge=Selection::new(doc.dimensions(),0);
    for op in &o.strokes{
        let mut m=marks::coverage_mask(doc.dimensions(),op,w.reserve(value.bytes()+edge.bytes())?)?;
        let mode=match op.pen{Pen::Remove|Pen::Cut|Pen::Background=>Mode::Subtract,_=>Mode::Add};
        if op.pen==Pen::Edge{
            edge=combine(Some(&edge),&m,Mode::Add,w.reserve(m.bytes()+edge.bytes()+value.bytes())?)?;
        }else{
            if op.pen==Pen::Foreground&&matches!(o.kind,Kind::Subject|Kind::Sky){
                let source=extract(doc,Input::new(o.source,Component::Alpha),false,w.reserve(value.bytes()+m.bytes())?)?;
                m=combine(Some(&m),&source,Mode::Intersect,w.reserve(value.bytes()+m.bytes()+source.bytes())?)?;
            }
            value=combine(Some(&value),&m,mode,w.reserve(value.bytes()+edge.bytes()+m.bytes())?)?;
        }
    }
    if o.radius>0.||edge.bytes()>0{
        value=matte::refine(doc,o,&value,&edge,w.reserve(value.bytes()+edge.bytes())?)?;
    }
    drop(edge);
    for (amount,kind) in [(o.smooth,Modify::Smooth),(o.shift.abs(),if o.shift<0.{Modify::Contract}else{Modify::Expand}),(o.feather,Modify::Feather)]{
        if amount>0.{value=modify(&value,kind,amount,false,Corner::Round,w.reserve(value.bytes())?)?;}
    }
    if o.contrast>0.{
        let gain=1./(1.-o.contrast).max(0.0001);
        value=remap(&value,|x|coverage((x as f32/65535.-0.5)*gain+0.5),w.reserve(value.bytes())?)?;
    }
    if o.clip&&o.combine!=Mode::Intersect&&let Some(current)=&doc.selection{
        value=combine(Some(current),&value,Mode::Intersect,w.reserve(value.bytes())?)?;
    }
    if o.largest&&o.kind!=Kind::Objects{
        if let Some(largest)=objects(&value,1,1,o.diagonal,true,w.reserve(value.bytes())?)?.pop(){value=largest.mask;}
    }
    combine(doc.selection.as_ref(),&value,o.combine,w.reserve(value.bytes())?)
}
fn fill_holes(mask:&Selection,w:Work<'_>)->Result<Selection>{
    let [width,height]=mask.size();
    let empty=remap(mask,|v|if v==0{FULL}else{0},w)?;
    let mut sides=Vec::with_capacity((width+height) as usize*2);
    for x in 0..width{sides.push([x,0]);sides.push([x,height-1]);}
    for y in 0..height{sides.push([0,y]);sides.push([width-1,y]);}
    let outside=connected(&empty,&sides,None,false,w.reserve(empty.bytes())?)?;
    let holes=combine(Some(&empty),&outside,Mode::Subtract,w.reserve(empty.bytes()+outside.bytes())?)?;
    combine(Some(mask),&holes,Mode::Add,w.reserve(empty.bytes()+outside.bytes()+holes.bytes())?)
}
/// Render an isolated foreground or a masked source. Optional defringing
/// estimates clean incident colors with the same neighborhood as the matte.
pub fn cutout(d:&Document,o:&Analysis,mask:&Selection,apply:bool,w:Work<'_>)->Result<Tiles>{
    o.validate()?;
    if mask.size()!=d.dimensions(){return Err(INVALID.into());}
    let src=Reader::new(d,o.source)?;
    let mut out=Tiles::default();
    let mut bytes=0;
    let mut process=|key:Coord|->Result<()>{
        w.check()?;
        let [width,height]=d.tile_size(key);
        let mut pixels=src.tile(key);
        for y in 0..height{
            for x in 0..width{
                let i=y as usize*SIDE+x as usize;
                let at=[key[0]*EDGE+x,key[1]*EDGE+y];
                let alpha=mask.value(at[0],at[1]);
                let p=&mut pixels[i];
                if o.cleanup>0.&&alpha>0&&alpha<FULL{*p=matte::clean(src,mask,at,*p,o.cleanup);}
                if apply{p[3]=mul(p[3],alpha);if p[3]==0{*p=CLEAR;}}
            }
        }
        if pixels.iter().any(|p|*p!=CLEAR){
            bytes+=tiles::BYTES;w.reserve(bytes)?;
            out.set(key,Some(Arc::new(Tile::from_pixels(pixels).unwrap())));
        }
        Ok(())
    };
    if src.base()==CLEAR{for key in src.keys(w)?{process(key)?;}}
    else{for cy in 0..d.height.div_ceil(EDGE){for cx in 0..d.width.div_ceil(EDGE){process([cx,cy])?;}}}
    Ok(out)
}
