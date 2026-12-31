//! Small proof images use exact area overlap with associated alpha. Each
//! preview session owns one immutable source and one cached stack prefix.
use crate::{Job,Mask,Step,Quality,MEMORY,render};
use mousedraw_canvas::{Color,Coord,Depth,Document,Selection,Tiles,EDGE,SIDE,CLEAR,sample_span,rgba8};
use mousedraw_tone::word;
use mousedraw_workset::Context;

pub struct Proof{
    pub size:Coord,
    pub before:Vec<[u8;4]>,
    pub after:Vec<[u8;4]>,
}
pub fn size(source:Coord,limit:u32)->Coord{
    let max=source[0].max(source[1]);
    let n=limit.clamp(1,1536).min(max);
    source.map(|v|((v*n+max/2)/max).max(1))
}
fn fragments(pos:u32,src:u32,dst:u32)->[(u32,f64);2]{
    let start=u64::from(pos)*u64::from(dst);
    let index=(start/src as u64) as u32;
    let first=dst.min(src-(start%src as u64) as u32);
    [(index,first as f64),(index+1,(dst-first) as f64)]
}
struct Reduction{
    size:Coord,
    original:Coord,
    area:Vec<[f64;4]>,
}
impl Reduction{
    fn new(original:Coord,size:Coord)->Self{
        Self{size,original,area:vec![[0.;4];(size[0]*size[1]) as usize]}
    }
    fn row(&mut self,x:u32,y:u32,line:&[Color]){
        let rows=fragments(y,self.original[1],self.size[1]);
        for (j,&p) in line.iter().enumerate(){
            if p[3]==0{continue}
            let cols=fragments(x+j as u32,self.original[0],self.size[0]);
            for (v,dy) in rows{
                if dy==0.{break}
                for (u,dx) in cols{
                    if dx==0.{break}
                    let k=&mut self.area[(v*self.size[0]+u) as usize];
                    let weight=dx*dy*p[3] as f64;
                    k[3]+=weight;
                    for i in 0..3{k[i]+=weight*p[i] as f64}
                }
            }
        }
    }
    fn finish(self)->Tiles{
        let mut out=Tiles::default();
        let footprint=self.original[0] as f64*self.original[1] as f64;
        for (y,row) in self.area.chunks_exact(self.size[0] as usize).enumerate(){
            for (col,part) in row.chunks(SIDE).enumerate(){
                if part.iter().all(|p|p[3]==0.){continue}
                let t=out.row_mut(col as u32*EDGE,y as u32,self.size[0]);
                for (dest,p) in t.iter_mut().zip(part){
                    let a=word(p[3]/footprint);
                    if a>0{*dest=[word(p[0]/p[3]),word(p[1]/p[3]),word(p[2]/p[3]),a]}
                }
            }
        }
        out
    }
}
pub(crate) fn shrink(d:&Document,j:&Job,target:Coord,ctx:&Context)->Result<Tiles,String>{
    if d.dimensions()==target{return render::source(d,j,ctx)}
    let mut reduction=Reduction::new(d.dimensions(),target);
    let mut line=[CLEAR;SIDE];
    let mut read=|key:Coord|->Result<(),String>{
        ctx.checkpoint()?;
        let [w,h]=render::valid(d.dimensions(),key);
        let x=key[0]*EDGE;
        for k in 0..h{
            let y=key[1]*EDGE+k as u32;
            if j.visible{
                sample_span(d,x,y,false,&mut line[..w]);reduction.row(x,y,&line[..w]);
            }else if j.target_mask {
                let mut alpha=[d.active_layer().mask_default;SIDE];
                if let Some(t)=j.source.tile(key){t.copy_alpha_span(k*SIDE,&mut alpha[..w]);}
                for (p,&v) in line[..w].iter_mut().zip(&alpha){*p=[v,v,v,65535];}
                reduction.row(x,y,&line[..w]);
            }else{
                reduction.row(x,y,j.source.scan_row(x,y,d.width,&mut line));
            }
        }
        Ok(())
    };
    if j.visible{
        for key in d.content_coords(){read(key)?}
    }else if j.target_mask{
        for y in 0..d.height.div_ceil(EDGE){for x in 0..d.width.div_ceil(EDGE){read([x,y])?}}
    }else{
        for (key,_) in j.source.iter(){read(key)?}
    }
    Ok(reduction.finish())
}
fn shrink_mask(m:&Mask,from:Coord,to:Coord,ctx:&Context)->Result<Mask,String>{
    if from==to{return Ok(m.clone())}
    let mut a=vec![0.;(to[0]*to[1]) as usize];
    let base=m.base() as f64;
    let mut page=|key:Coord,at:&dyn Fn(usize)->u16|->Result<(),String>{
        ctx.checkpoint()?;
        let [w,h]=render::valid(from,key);
        for j in 0..h{
            let ys=fragments(key[1]*EDGE+j as u32,from[1],to[1]);
            for i in 0..w{
                let delta=at(j*SIDE+i) as f64-base;
                if delta==0.{continue}
                let xs=fragments(key[0]*EDGE+i as u32,from[0],to[0]);
                for (y,h) in ys{
                    if h==0.{break}
                    for (x,w) in xs{
                        if w==0.{break}
                        a[(y*to[0]+x) as usize]+=w*h*delta;
                    }
                }
            }
        }
        Ok(())
    };
    match m {
        Mask::Coverage(s)=>for (k,v) in s.iter(){page(k,&|i|v[i])?},
        Mask::Luma(t)=>for (k,v) in t.iter(){page(k,&|i|Mask::luma(v.pixel(i)))?},
        Mask::Plane(t,_)=>for (k,v) in t.iter(){page(k,&|i|v.pixel(i)[3])?}
    }
    let area=from[0] as f64*from[1] as f64;
    let mut reduced=Selection::new(to,m.base());
    for (y,line) in a.chunks_exact(to[0] as usize).enumerate(){
        for (x,vals) in line.chunks(SIDE).enumerate(){
            if vals.iter().all(|v|*v==0.){continue}
            let row=reduced.row_mut(x as u32*EDGE,y as u32);
            for (dst,&v) in row.iter_mut().zip(vals){
                *dst=word(base+v/area)
            }
        }
    }
    Ok(Mask::Coverage(reduced))
}
fn display(size:Coord,t:&Tiles)->Vec<[u8;4]>{display_as(size,t,None)}
fn display_as(size:Coord,t:&Tiles,table:Option<&crate::icc::Lut>)->Vec<[u8;4]>{
    let mut out=Vec::with_capacity((size[0]*size[1]) as usize);
    for y in 0..size[1]{
        for x in (0..size[0]).step_by(SIDE){
            let mut scratch=[CLEAR;SIDE];
            out.extend(t.scan_row(x,y,size[0],&mut scratch).iter().copied().map(|p|rgba8(crate::icc::lookup(table,p))))
        }
    }
    out
}
fn same_mask(a:&Option<Mask>,b:&Option<Mask>)->bool{
    match (a,b){
        (None,None)=>true,
        (Some(Mask::Coverage(s)),Some(Mask::Coverage(t)))=>s.same(t),
        (Some(Mask::Luma(x)),Some(Mask::Luma(y)))=>x.same(y),
        (Some(Mask::Plane(x,u)),Some(Mask::Plane(y,v)))=>u==v&&x.same(y),
        _=>false
    }
}
fn same_effect(a:&Step,b:&Step)->bool{
    a.focus==b.focus&&a.enabled==b.enabled&&a.opacity==b.opacity&&a.blend==b.blend&&a.mask_enabled==b.mask_enabled&&same_mask(&a.mask,&b.mask)&&same_mask(&a.depth,&b.depth)
}
fn same_step(a:&Step,b:&Step)->bool{same_effect(a,b)&&a.op==b.op}
#[derive(Clone)]
pub struct Preview{
    extent:Coord,target:Coord,
    layer:u64,visible:bool,mask:bool,source:Tiles,
    original:Tiles,
    study:Option<std::sync::Arc<crate::DevelopStudy>>,
    prefix:Vec<Step>,
    cached:Tiles,
    deformation:Option<(Step,Tiles)>,
}
impl Preview{
    pub fn build(d:&Document,j:&Job,limit:u32,budget:usize,ctx:&Context)->Result<Self,String>{
        if j.working_bytes(d,Quality::Preview(limit))?>budget{return Err(MEMORY.into())}
        let target=size(d.dimensions(),limit);
        let original=shrink(d,j,target,ctx)?;
        Ok(Self{extent:d.dimensions(),target,layer:j.layer,visible:j.visible,mask:j.target_mask,
            source:j.source.clone(),cached:original.clone(),original,study:None,prefix:vec![],deformation:None})
    }
    /// The workbench discards this session on a tab or revision change.
    pub fn accepts(&self,j:&Job)->bool{
        self.layer==j.layer&&self.mask==j.target_mask&&self.visible==j.visible&&self.source.same(&j.source)
    }
    pub fn gallery_overlay(&self,step:&Step,depth:bool,ctx:&Context)->Result<Proof,String>{
        let mut reduced=step.clone();
        reduced.depth=step.depth.as_ref().map(|m|shrink_mask(m,self.extent,self.target,ctx)).transpose()?;
        let map=crate::gallery_map(&reduced,self.target,depth,ctx)?;
        let mut after=Vec::with_capacity((self.target[0]*self.target[1]) as usize);
        for y in 0..self.target[1]{
            for x in 0..self.target[0]{
                let v=((map.pixel(x,y)[3] as u32+128)/257) as u8;
                after.push([v,v,v,255])
            }
        }
        Ok(Proof{size:self.target,before:display(self.target,&self.original),after})
    }
    pub fn render(&mut self,j:&Job,edited:usize,ctx:&Context)->Result<Proof,String>{
        self.render_mask(j,edited,None,ctx)
    }
    pub fn study(&self)->Option<&crate::DevelopStudy>{self.study.as_deref()}
    pub fn sample(&self,uv:[f32;2])->Option<([u8;3],[f64;2])>{
        crate::study::sample(&self.cached,self.target,uv)
    }
    pub fn render_mask(&mut self,j:&Job,edited:usize,overlay:Option<usize>,ctx:&Context)->Result<Proof,String>{
        self.render_display(j,edited,overlay,None,ctx)
    }
    pub fn render_display(&mut self,j:&Job,edited:usize,overlay:Option<usize>,table:Option<&crate::icc::Lut>,ctx:&Context)->Result<Proof,String>{
        ctx.checkpoint()?;
        if !self.accepts(j)||j.steps.len()>crate::STEPS{return Err(super::CHANGED.into())}
        let prefix=edited.min(j.steps.len());
        let reuse=self.prefix.len()==prefix&&self.prefix.iter().zip(&j.steps).all(|(a,b)|same_step(a,b));
        if !reuse||j.steps.get(prefix).is_none_or(|s|!matches!(s.op,crate::Op::Liquify(_))){self.deformation=None;}
        let start=if reuse{prefix}else{0};
        let mut image=if reuse{self.cached.clone()}else{self.original.clone()};
        let ratio=self.target[0].max(self.target[1]) as f64/self.extent[0].max(self.extent[1]) as f64;
        for (i,s) in j.steps.iter().enumerate().skip(start){
            if i==prefix{
                self.prefix=j.steps[..prefix].to_vec();self.cached=image.clone();
            }
            let mut step=s.clone();
            step.validate()?;
            step.mask=s.mask.as_ref().filter(|_|s.mask_enabled).map(|m|shrink_mask(m,self.extent,self.target,ctx)).transpose()?;
            step.depth=s.depth.as_ref().map(|m|shrink_mask(m,self.extent,self.target,ctx)).transpose()?;
            let active=if let Some(Mask::Coverage(s))=&step.mask{Some(s)}else{None};
            if i==prefix&&let crate::Op::Liquify(model)=&step.op{
                let prior=self.deformation.as_ref().and_then(|(old,tiles)|{
                    let crate::Op::Liquify(p)=&old.op else{return None};
                    if p.edge==model.edge&&p.quality==model.quality&&same_effect(s,old){
                        p.grid().map(|g|(g,tiles))
                    }else{None}
                });
                image=crate::liquify::render(&image,self.target,Depth::Sixteen,&step,model,prior,ctx)?;
                self.deformation=Some((s.clone(),image.clone()));
            }else{
                image=render::run(&image,self.target,Depth::Sixteen,&step,ratio,active,ctx)?;
            }
        }
        if prefix==j.steps.len(){self.prefix=j.steps.clone();self.cached=image.clone();}
        ctx.checkpoint()?;
        self.study=if j.steps.get(edited).is_some_and(|s|matches!(s.op,crate::Op::Develop(_))){
            Some(crate::study::analyze(&self.cached,&image,self.target,ctx)?)
        }else{None};
        if let Some(i)=overlay&&let Some(s)=j.steps.get(edited)&&let crate::Op::Develop(d)=&s.op&&let Some(mask)=d.masks.get(i){
            image=crate::spatial::develop_overlay(&self.cached,&image,self.target,mask,ctx)?;
        }
        let source=if j.steps.get(edited).is_some_and(|s|matches!(s.op,crate::Op::Develop(_)|crate::Op::Liquify(_))){&self.cached}else{&self.original};
        Ok(Proof{size:self.target,before:display_as(self.target,source,table),after:display_as(self.target,&image,table)})
    }
}
/// Reapply a layer stack to a freshly rendered fill at proxy resolution.
/// Preserve RGBA16 up to the actual display conversion.
pub fn preview_base(d:&Document,id:u64,mut pixels:Tiles,size:Coord,budget:usize,ctx:&Context)->Result<Tiles,String>{
    let Some(stack)=crate::Stack::read(d,id)?else{return Ok(pixels);};
    let limit=size[0].max(size[1]);
    if size!=self::size(d.dimensions(),limit)||Job::stack(d,&stack).working_bytes(d,Quality::Preview(limit))?>budget{
        return Err(MEMORY.into());
    }
    let factor=limit as f64/d.width.max(d.height)as f64;
    for s in &stack.steps{
        ctx.checkpoint()?;
        if !s.active(){continue;}
        let mut step=s.clone();
        step.validate()?;
        step.mask=step.mask.as_ref().filter(|_|s.mask_enabled).map(|v|shrink_mask(v,d.dimensions(),size,ctx)).transpose()?;
        step.depth=step.depth.as_ref().map(|v|shrink_mask(v,d.dimensions(),size,ctx)).transpose()?;
        let mask=if let Some(Mask::Coverage(s))=&step.mask{Some(s)}else{None};
        pixels=render::run(&pixels,size,Depth::Sixteen,&step,factor,mask,ctx)?;
    }
    Ok(pixels)
}
