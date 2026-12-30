use super::*;
use mousedraw_canvas::{Coord,SIDE,tiles::coord};
use std::collections::{BTreeSet,VecDeque};

const BUSY:&str="请先结束当前笔画";
const IDLE:&str="尚未开始混合笔画";
const BAD:&str="混合画笔输入无效";
const RED:Color=[65535,48*257,89*257,65535];
const PAGE_COST:usize=PAGE+16384;

#[derive(Clone,Copy,Debug,PartialEq)]
pub struct Pen {
    pub size:f32,
    pub hardness:f32,
    pub opacity:f32,
    pub pressure:bool,
    pub erase:bool,
}
impl Default for Pen {
    fn default()->Self{Self{size:64.,hardness:0.8,opacity:1.,pressure:true,erase:false}}
}

#[derive(Clone)]
struct Snapshot {
    pixels:Tiles,
    working:usize,
    cost:usize,
}
#[derive(Clone)]
struct Stroke {
    pen:Pen,
    last:Option<[f32;2]>,
    touched:BTreeSet<Coord>,
    before:Snapshot,
}

/// The two source images are immutable snapshots supplied by the caller.
/// The work budget covers detached image pages and local undo/redo. A failed
/// input packet restores the entire pending stroke, not just its last dab.
#[derive(Clone)]
pub struct Mixer {
    base:Plane,
    source:Plane,
    current:Plane,
    original:Tiles,
    depth:Depth,
    protecting:bool,
    budget:usize,
    working:usize,
    history:usize,
    past:VecDeque<Snapshot>,
    future:Vec<Snapshot>,
    stroke:Option<Stroke>,
}
impl Mixer {
    pub fn new(base:Plane,source:Plane,depth:Depth,budget:usize)->Result<Self>{
        base.check()?;
        source.check()?;
        if cross(base.area,source.area).is_none(){return Err("混合来源与底稿没有重叠区域".into());}
        left(budget,PAGE_COST)?;
        Ok(Self{current:base.clone(),original:base.pixels.clone(),base,source,depth,protecting:false,
            budget,working:0,history:0,past:VecDeque::new(),future:Vec::new(),stroke:None})
    }
    pub fn protect(base:Plane,mask:Option<&Mask>,depth:Depth,budget:usize,ctx:&Context)->Result<Self>{
        ctx.checkpoint()?;
        let mut me=Self::new(base.clone(),base,depth,budget)?;
        me.protecting=true;
        let area=me.base.area;
        me.current=if let Some(m)=mask{
            let old=scene::Matte::read(&m.data,m.area,false,budget,ctx)?;
            let reserved=size_of_area(m.area)?;
            let room=left(budget,(reserved[0]*reserved[1])as usize*2)?;
            plane::generate(area,room,ctx,|x,y|{
                let a=old.at(x,y);
                if a==0{CLEAR}else{quantize([RED[0],RED[1],RED[2],a],depth)}
            })?
        }else{Plane{area,pixels:Tiles::default()}};
        me.original=me.current.pixels.clone();
        me.budget=left(budget,me.current.bytes())?;
        left(me.budget,PAGE_COST)?;
        Ok(me)
    }
    pub fn set_source(&mut self,source:Plane)->Result<()>{
        self.idle()?;
        if self.protecting{return Err("保护区域编辑不切换混合来源".into());}
        source.check()?;
        if cross(self.base.area,source.area).is_none(){return Err("混合来源与底稿没有重叠区域".into());}
        self.source=source;
        Ok(())
    }
    pub fn plane(&self)->&Plane{&self.current}
    pub fn source(&self)->&Plane{&self.source}
    pub fn base(&self)->&Plane{&self.base}
    pub fn size(&self)->[u32;2]{self.current.size()}
    pub fn changed(&self)->bool{!self.original.same(&self.current.pixels)}
    pub fn active(&self)->bool{self.stroke.is_some()}
    pub fn can_undo(&self)->bool{!self.active()&&!self.past.is_empty()}
    pub fn can_redo(&self)->bool{!self.active()&&!self.future.is_empty()}
    pub fn history_bytes(&self)->usize{self.history}
    fn idle(&self)->Result<()>{if self.active(){Err(BUSY.into())}else{Ok(())}}
    pub fn begin(&mut self,pen:Pen)->Result<()>{
        self.idle()?;
        if !(1.0..=384.).contains(&pen.size)||!(0.0..=1.).contains(&pen.hardness)
            ||!(0.0..=1.).contains(&pen.opacity){return Err(BAD.into());}
        let before=Snapshot{pixels:self.current.pixels.clone(),working:self.working,cost:0};
        self.stroke=Some(Stroke{pen,before,last:None,touched:BTreeSet::new()});
        Ok(())
    }

    /// Coordinates are absolute document pixels. Zero pressure is the old
    /// mouse/no-sensor value. A real lift ends the stroke without a new dab.
    pub fn point(&mut self,x:f32,y:f32,pressure:f32)->Result<Option<Area>>{
        self.point_inner(x,y,pressure,None)
    }
    pub fn point_with_context(&mut self,x:f32,y:f32,pressure:f32,ctx:&Context)->Result<Option<Area>>{
        self.point_inner(x,y,pressure,Some(ctx))
    }
    fn point_inner(&mut self,x:f32,y:f32,pressure:f32,ctx:Option<&Context>)->Result<Option<Area>>{
        let mut s=self.stroke.take().ok_or(IDLE)?;
        let result=(||{
            if !x.is_finite()||!y.is_finite()||x.abs()>131072.||y.abs()>131072.||!pressure.is_finite(){
                return Err(BAD.into());
            }
            let [x0,y0]=s.last.unwrap_or([x,y]);
            let gain=if s.pen.pressure && pressure>0.{0.16+0.84*pressure.min(1.)}else{1.};
            let radius=(s.pen.size*gain*0.5).max(0.6);
            let steps=((x-x0).hypot(y-y0)/(s.pen.size*gain*0.12).max(0.8)).ceil().max(1.) as u32;
            if steps>65536{return Err("混合画笔的相邻输入距离过大".into());}
            let mut dirty=None;
            for i in 1..=steps{
                if let Some(ctx)=ctx && (i-1)%16==0{ctx.checkpoint()?;}
                let q=i as f32/steps as f32;
                let p=if i==steps{[x,y]}else{[x0+(x-x0)*q,y0+(y-y0)*q]};
                if let Some(r)=self.dab(&mut s,p,radius)?{dirty=Some(join(dirty,r));}
            }
            s.last=Some([x,y]);
            if let Some(ctx)=ctx{ctx.checkpoint()?;}
            Ok(dirty)
        })();
        if result.is_err(){
            self.current.pixels=s.before.pixels;
            self.working=s.before.working;
        }else{self.stroke=Some(s);}
        result
    }

    fn dab(&mut self,s:&mut Stroke,[cx,cy]:[f32;2],r:f32)->Result<Option<Area>>{
        let pen=s.pen;
        if pen.opacity==0.{return Ok(None);}
        let lo=(cx-r).floor()as i32;
        let top=(cy-r).floor()as i32;
        let bounds=[lo,top,(cx+r).ceil()as i32-lo,(cy+r).ceil()as i32-top];
        let Some(area)=cross(self.current.area,bounds)else{return Ok(None);};
        let src=if pen.erase||self.protecting{&self.base}else{&self.source};
        let Some([x0,y0,w,h])=cross(src.area,area)else{return Ok(None);};
        let [left,up,width,_]=self.current.area;
        let inner=r*pen.hardness.min(0.99);
        let opacity=pen.opacity;
        let mut patch=[CLEAR;SIDE];
        let mut changed=false;
        for py in y0..y0+h{
            let y=(py-up)as u32;
            let dy=py as f32+0.5-cy;
            let d2=dy*dy;
            if d2>=r*r{continue;}
            let mut px=x0;
            while px<x0+w{
                let x=(px-left)as u32;
                let old=self.current.pixels.row(x,y,width as u32);
                let data=src.pixels.row((px-src.area[0])as u32,(py-src.area[1])as u32,src.area[2]as u32);
                let n=old.len().min(data.len()).min((x0+w-px)as usize);
                let mut any=false;
                for (i,out) in patch[..n].iter_mut().enumerate(){
                    let prev=old[i];
                    let dx=(px+i as i32)as f32+0.5-cx;
                    let squared=dx*dx+d2;
                    if squared>=r*r{*out=prev;continue;}
                    let strength=if squared<=inner*inner{opacity}else{opacity*(r-squared.sqrt())/(r-inner)};
                    let coverage=unit(strength);
                    let next=if self.protecting {
                        if pen.erase{mix(prev,CLEAR,coverage)}else{over(prev,RED,coverage,false)}
                    }else{mix(prev,data[i],coverage)};
                    *out=if next==prev{prev}else{quantize(next,self.depth)};
                    any|=*out!=prev;
                }
                if any{
                    let key=coord(x,y);
                    if s.touched.insert(key){
                        s.before.cost=s.before.cost.checked_add(PAGE_COST).ok_or(BUDGET)?;
                        let used=self.history.saturating_add(s.before.working).saturating_add(s.before.cost);
                        crate::left(self.budget,used)?;
                        let shared=match (s.before.pixels.tile(key),self.original.tile(key)){
                            (None,_)=>true,
                            (Some(a),Some(b))=>Arc::ptr_eq(a,b),
                            _=>false,
                        };
                        if shared{self.working+=PAGE_COST;}
                    }
                    self.current.pixels.row_mut(x,y,width as u32)[..n].copy_from_slice(&patch[..n]);
                    changed=true;
                }
                px+=n as i32;
            }
        }
        Ok(changed.then_some([x0,y0,w,h]))
    }
    fn remember(&mut self,s:Snapshot){
        for old in self.future.drain(..){self.history-=old.cost;}
        self.history+=s.cost;
        self.past.push_back(s);
        let reserve=self.working.saturating_add(PAGE_COST);
        let available=self.budget.saturating_sub(reserve).min(64<<20);
        while self.past.len()>1 && self.history>available{
            self.history-=self.past.pop_front().unwrap().cost;
        }
    }
    pub fn end(&mut self)->bool{
        let Some(s)=self.stroke.take()else{return false;};
        if s.touched.is_empty(){return false;}
        self.current.pixels.prune(&s.touched);
        for c in &s.touched{
            if self.current.pixels.tile(*c).is_none(){self.working=self.working.saturating_sub(PAGE_COST);}
        }
        self.remember(s.before);
        true
    }
    pub fn cancel(&mut self){
        if let Some(s)=self.stroke.take(){
            self.current.pixels=s.before.pixels;
            self.working=s.before.working;
        }
    }
    fn swap(&mut self,mut snapshot:Snapshot)->Snapshot{
        std::mem::swap(&mut self.current.pixels,&mut snapshot.pixels);
        std::mem::swap(&mut self.working,&mut snapshot.working);
        snapshot
    }
    pub fn undo(&mut self)->bool{
        if self.active(){return false;}
        let Some(old)=self.past.pop_back()else{return false;};
        let prev=self.swap(old);
        self.future.push(prev);
        true
    }
    pub fn redo(&mut self)->bool{
        if self.active(){return false;}
        let Some(old)=self.future.pop()else{return false;};
        let prev=self.swap(old);
        self.past.push_back(prev);
        true
    }
    pub fn clear(&mut self)->Result<bool>{
        self.idle()?;
        let next=if self.protecting{
            if self.current.pixels.is_empty(){return Ok(false);}
            Tiles::default()
        }else{
            if !self.changed(){return Ok(false);}
            self.original.clone()
        };
        let cost=self.working.max(512);
        let pixels=std::mem::replace(&mut self.current.pixels,next);
        let working=std::mem::take(&mut self.working);
        self.remember(Snapshot{pixels,working,cost});
        Ok(true)
    }
    /// Save a fresh candidate. The supplied template is never modified and
    /// image metadata or file references are not copied from it.
    pub fn candidate(&self,template:Option<&Candidate>,budget:usize,ctx:&Context)->Result<Candidate>{
        self.idle()?;
        if self.protecting{return Err("保护区域不能保存为混合候选".into());}
        let data=self.current.png(self.depth,budget,ctx)?;
        let mut c=Candidate::new(data,self.current.area);
        c.source="mixed".into();
        if let Some(t)=template{
            for key in ["model","seed","steps","strength","noise","prompt","negative","sampler","scale"]{
                let v=&t.params[key];
                if v.is_number()||v.is_boolean()||v.as_str().is_some_and(|s|s.len()<=32768){
                    c.params[key]=v.clone();
                }
            }
        }
        let [w,h]=self.size();
        c.params["width"]=w.into();
        c.params["height"]=h.into();
        Ok(c)
    }
    pub fn protection(&self,enabled:bool,budget:usize,ctx:&Context)->Result<Option<(Mask,Mask)>>{
        self.idle()?;
        if !self.protecting{return Err("当前工作区未编辑保护区域".into());}
        ctx.checkpoint()?;
        if self.current.pixels.is_empty(){return Ok(None);}
        let data=self.current.png(self.depth,budget,ctx)?;
        let image=self.base.png(self.depth,left(budget,data.len())?,ctx)?;
        let mut m=Mask::new(data,self.current.area);
        m.enabled=enabled;
        Ok(Some((m,Mask::new(image,self.base.area))))
    }
}

fn join(before:Option<Area>,b:Area)->Area{
    let Some(a)=before else{return b;};
    let x=a[0].min(b[0]);
    let y=a[1].min(b[1]);
    [x,y,(a[0]+a[2]).max(b[0]+b[2])-x,(a[1]+a[3]).max(b[1]+b[3])-y]
}
