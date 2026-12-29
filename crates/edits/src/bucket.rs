//! Region fills. Classification and topology are independent of the paint
//! operation. Selection opacity is evaluated exactly once on publication.
use super::{Blend,Color,Coord,Depth,Document,LayerId,Paint,Pass,Selection,Tiles,Work,Result,EDGE,
    SIDE,PIXELS,BYTES,FULL,CLEAR,alpha,blend_at,mul,paper,pixels,quantize,rgba16,store,writeable};
use mousedraw_canvas::{Layer,effect,tiles};
use mousedraw_selection as sel;
use serde::{Serialize,Deserialize};
mod region;
mod topology;
mod reference;
mod gesture;
mod output;
mod preview;
#[cfg(test)]
mod tests;
use gesture::Area;
use reference::Source;
use region::Grid;
pub use reference::{references,assign_references};
pub use preview::{thumbnail,example,render,Preview};

pub const MAX_POINTS:usize=32768;
pub const SAMPLE_SIZE:Coord=[464,334];
const EMPTY:&str="未找到符合条件的着色区域";
const LIMIT:&str="填充范围超过内存预算，请缩小选区或降低闭隙距离";

macro_rules! names {
    ($kind:ident,$($id:ident => $label:literal),+ $(,)?)=>{
        #[derive(Clone,Copy,Debug,PartialEq,Eq,Serialize,Deserialize)]
        #[serde(rename_all="camelCase")]
        pub enum $kind{$($id,)+}
        impl $kind{
            pub const ALL:&'static [Self]=&[$(Self::$id,)+];
            pub fn name(self)->&'static str{match self{$(Self::$id=>$label,)+}}
        }
    };
}
names!(Mode,Point=>"油漆桶",Enclose=>"围住涂抹",Missed=>"补漏笔",Lasso=>"套索涂抹",Area=>"高级填充");
names!(Reference,Visible=>"所有可见图层",Layer=>"编辑图层",Reference=>"指定参照层",Selected=>"选中的图层",Group=>"同组图层");
names!(Ink,Fg=>"前景色",Bg=>"背景色",Custom=>"指定颜色",Erase=>"透明色");
names!(Expand,Line=>"沿线稿边缘",Round=>"圆形",Rect=>"矩形");
names!(Target,ClearWhite=>"仅白色和透明",Clear=>"仅透明",Soft=>"半透明视作透明",All=>"所有颜色",
    Other=>"除透明以外",Black=>"仅黑色",NonBlack=>"除黑色以外",NotWhite=>"排除白色和透明",
    Color=>"仅指定颜色",NotColor=>"排除指定颜色",InsideClear=>"透明包围的区域",InsideBlack=>"黑色包围的区域",
    InsideWhite=>"白色或透明包围的区域",Solids=>"封闭图形（不含透明）",Silhouette=>"封闭图形（含内部透明）");
#[derive(Clone,Copy,Debug,PartialEq,Eq,Serialize,Deserialize)]
pub enum Mix{Color(Blend),Behind,Preserve}
impl Mix{
    pub fn name(self)->&'static str{
        match self{Self::Color(b)=>b.name(),Self::Behind=>"背后",Self::Preserve=>"保留透明度"}
    }
}

#[derive(Clone,Copy,Debug,PartialEq,Eq,Serialize,Deserialize)]
#[serde(default)]
pub struct Options{
    pub mode:Mode,pub reference:Reference,pub ink:Ink,pub custom:[u8;3],pub opacity:u16,pub blend:Mix,
    pub tolerance:u8,pub contiguous:bool,pub multi:bool,pub diagonal:bool,pub gap:u8,pub narrow:bool,
    pub scale:i16,pub expand:Expand,pub aa:bool,pub border:bool,pub vector:bool,pub include_path:bool,
    pub skip_draft:bool,pub skip_paper:bool,pub skip_text:bool,pub skip_locked:bool,pub skip_active:bool,
    pub target:Target,pub color:[u8;3],pub closed:bool,pub diameter:u16,pub pressure:bool,
}
impl Default for Options{
    fn default()->Self{
        Self{mode:Mode::Point,reference:Reference::Visible,ink:Ink::Fg,custom:[165,43,66],opacity:FULL,blend:Mix::Color(Blend::Normal),
            tolerance:24,contiguous:true,multi:true,diagonal:false,gap:0,narrow:true,scale:0,expand:Expand::Line,
            aa:true,border:false,vector:false,include_path:false,skip_draft:true,skip_paper:true,skip_text:false,
            skip_locked:false,skip_active:false,target:Target::ClearWhite,color:[255;3],closed:true,diameter:48,pressure:true}
    }
}
impl Options{
    pub fn valid(&self)->bool{self.gap<=64&&(-128..=128).contains(&self.scale)&&(1..=1200).contains(&self.diameter)}
    pub fn enclosed(&self)->bool{
        matches!(self.mode,Mode::Enclose|Mode::Missed)||self.mode==Mode::Area&&self.closed
    }
    pub fn gaps(&self)->bool{self.enclosed()||self.mode==Mode::Point&&self.contiguous}
    pub fn polygon(&self)->bool{matches!(self.mode,Mode::Lasso|Mode::Enclose)}
    pub fn tracks(&self)->bool{
        match self.mode{
            Mode::Point=>self.contiguous&&self.multi,
            Mode::Area=>false,
            _=>true,
        }
    }
    pub fn pigment(&self,front:Color,back:Color)->Color{
        match self.ink{Ink::Fg=>front,Ink::Bg=>back,Ink::Erase=>CLEAR,Ink::Custom=>rgb(self.custom)}
    }
}
fn rgb([r,g,b]:[u8;3])->Color{rgba16([r,g,b,255])}

#[derive(Clone,Copy,Debug,PartialEq,Serialize,Deserialize)]
pub struct Dot{pub x:f32,pub y:f32,pub pressure:f32}
impl Dot{
    pub fn at(x:f32,y:f32)->Self{Self{x,y,pressure:1.}}
    pub fn radius(&self,opt:&Options)->f32{
        (0.5*f32::from(opt.diameter)*if opt.pressure{self.pressure.max(0.07)}else{1.}).max(0.5)
    }
}
#[derive(Clone,Debug,Serialize,Deserialize)]
pub struct Request{
    pub options:Options,pub points:Vec<Dot>,pub color:Color,pub size:Coord,pub mask:bool,
}
impl Request{
    pub fn check(&self)->Result<()>{
        if !self.options.valid()||self.points.is_empty()||self.points.len()>MAX_POINTS||
            self.size.iter().any(|&v|v==0||v>mousedraw_canvas::MAX_SIDE)||
            self.points.iter().any(|p|!(-262144.0..=262144.).contains(&p.x)||!(-262144.0..=262144.).contains(&p.y)||!(0.0..=1.).contains(&p.pressure)){
            return Err("填充参数无效或路径过长".into());
        }
        if self.options.polygon()&&self.points.len()<3{return Err("请先围出要填充的区域".into());}
        if self.options.opacity==0{return Err("填充不透明度为零".into());}
        Ok(())
    }
    pub fn retarget(&mut self,size:Coord)->Result<()>{
        self.check()?;
        if self.size==size{return Ok(());}
        let sx=size[0]as f32/self.size[0]as f32;
        let sy=size[1]as f32/self.size[1]as f32;
        let scale=(sx*sy).sqrt();
        for p in &mut self.points{p.x*=sx;p.y*=sy;}
        let o=&mut self.options;
        o.diameter=(f32::from(o.diameter)*scale).round().clamp(1.,1200.) as u16;
        o.gap=(f32::from(o.gap)*scale).round().clamp(0.,64.) as u8;
        o.scale=(f32::from(o.scale)*scale).round().clamp(-128.,128.) as i16;
        self.size=size;
        self.check()
    }
}

fn work<'a>(w:&Work<'a>)->sel::Work<'a>{sel::Work::new(w.ctx,w.remaining())}

/// Obtain the geometric area without applying the active selection's soft
/// edge. Empty selection samples still act as barriers to connectivity.
pub fn region(doc:&Document,request:&Request,rows:&[LayerId],w:&mut Work<'_>)->Result<Selection>{
    request.check()?;
    if doc.dimensions()!=request.size||doc.edit_mask!=request.mask{return Err("填充目标已改变".into());}
    let o=request.options;
    let mut temporary=Work::new(w.ctx,w.remaining());
    let area=if o.mode==Mode::Lasso{
        let path=gesture::polygon(request,&temporary)?;
        output::expand(path,o,&temporary)?
    }else{
        let source=Source::new(doc,rows,None,&o,&mut temporary)?;
        let input=source.reader()?;
        if request.options.mode==Mode::Point&&doc.selection.is_none()&&source.empty()&&o.scale>=0{
            let p=request.points[0];
            if p.x<0.||p.y<0.||p.x>=doc.width as f32||p.y>=doc.height as f32{return Err(EMPTY.into());}
            return Ok(Selection::new(doc.dimensions(),FULL));
        }
        let path=if o.mode==Mode::Enclose{Some(gesture::polygon(request,&temporary)?)}else{None};
        if let Some(path)=&path{temporary.reserve(path.bytes())?;}
        let full=Area::domain(doc,request)?;
        let halo=u32::from(o.scale.unsigned_abs())+u32::from(o.gap)+4;
        let mut window=if o.mode==Mode::Point&&o.contiguous&&full.len()>512*512{
            Area::around(&request.points,full,halo+176)?
        }else{full};
        let mut mask=loop{
            let mut slab=Work::new(temporary.ctx,temporary.remaining());
            let mut grid=Grid::new(window,&mut slab)?;
            grid.prepare(doc,request,path.as_ref(),input,&slab)?;
            grid.resolve(request,&slab)?;
            if window!=full&&grid.reaches(full,halo){
                window=window.grow(full,halo.max(192).max(window.width().min(window.height())*2/3));
                continue;
            }
            break grid.finish(request,&slab)?;
        };
        if o.expand!=Expand::Line||o.scale<0{mask=output::expand(mask,o,&temporary)?;}
        if let Some(paths)=source.paths{output::include_edges(&mut mask,&paths,o.aa,&temporary)?;}
        mask
    };
    if area.bounds().is_none(){return Err(EMPTY.into());}
    w.reserve(area.bytes())?;
    Ok(area)
}

/// Publish only the completed plane. Failures and cancellation leave the
/// layer, selection, linked masks, and all other document data untouched.
pub fn fill(doc:&mut Document,request:&Request,rows:&[LayerId],w:&mut Work<'_>)->Result<()>{
    writeable(doc)?;
    let mask=region(doc,request,rows,w)?;
    output::paint(doc,&mask,request,w)
}
