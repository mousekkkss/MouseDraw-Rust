use super::*;
use std::f64::consts::PI;

/// Sampling operates on unbounded premultiplied full precision values.
/// Negative lobes are clamped only at the final conversion to RGBA16.
#[derive(Clone,Copy,PartialEq,Eq,Debug,Serialize,Deserialize,Default)]
pub enum Kernel{Nearest,Linear,Cubic,#[default]Lanczos,Area}
impl Kernel{
    pub fn name(self)->&'static str{
        match self{Self::Nearest=>"邻近",Self::Linear=>"双线性",Self::Cubic=>"双三次",Self::Lanczos=>"Lanczos 3",Self::Area=>"区域平均"}
    }
    pub(crate) fn radius(self)->f64{
        match self{Self::Nearest=>0.5,Self::Linear|Self::Area=>1.,Self::Cubic=>2.,Self::Lanczos=>3.}
    }
    pub(crate) fn value(self,v:f64)->f64{
        let x=v.abs();
        match self{
            Self::Nearest=>if x<=0.5{1.}else{0.},
            Self::Linear|Self::Area=>(1.-x).max(0.),
            Self::Cubic=>{
                if x<1.{1.+x*x*(1.5*x-2.5)}
                else if x<2.{2.-4.*x+2.5*x*x-0.5*x*x*x}
                else{0.}
            }
            Self::Lanczos if x<1e-9=>1.,
            Self::Lanczos if x>=3.=>0.,
            Self::Lanczos=>{let p=x*PI;3.*p.sin()*(p/3.).sin()/(p*p)}
        }
    }
}
struct Axis{
    spans:Vec<(u32,usize)>,
    weights:Vec<f64>,
    factor:f64,
    halo:f64,
}
impl Axis{
    fn new(orig:u32,dest:u32,kernel:Kernel,w:&mut Work<'_>)->Result<Self>{
        let factor=orig as f64 /dest as f64;
        let extent=factor.max(1.);
        let halo=kernel.radius()*extent;
        let taps=if dest==orig||kernel==Kernel::Nearest{1}else{((2.*halo).ceil() as usize+2).min(orig as usize)};
        let cap=dest as usize*taps;
        w.reserve(cap*8+(dest as usize+1)*size_of::<(u32,usize)>())?;
        let mut spans=Vec::with_capacity(dest as usize+1);
        let mut weights=Vec::with_capacity(cap);
        for i in 0..dest{
            if i%128==0{w.checkpoint()?;}
            let pos=(f64::from(i)+0.5)*factor-0.5;
            if dest==orig||kernel==Kernel::Nearest{
                spans.push(((pos+0.5).floor().clamp(0.,(orig-1) as f64) as u32,weights.len()));
                weights.push(1.);
                continue;
            }
            let start=(pos-halo).ceil().max(0.) as u32;
            let end=((pos+halo).floor() as u32+1).min(orig);
            let mark=weights.len();
            spans.push((start,mark));
            let mut total=0.;
            for j in start..end{
                let delta=f64::from(j)-pos;
                let weight=if kernel==Kernel::Area&&factor>=1.{
                    ((delta+0.5).min(factor*0.5)-(delta-0.5).max(-factor*0.5)).max(0.)
                }else{kernel.value(delta/extent)};
                weights.push(weight);
                total+=weight;
            }
            if total<=0.{return Err("采样范围无效".into());}
            for v in &mut weights[mark..]{*v/=total;}
        }
        spans.push((orig,weights.len()));
        Ok(Self{spans,weights,factor,halo})
    }
    fn taps(&self,i:u32)->impl Iterator<Item=(u32,f64)>+'_{
        let (first,start)=self.spans[i as usize];
        let stop=self.spans[i as usize+1].1;
        (first..).zip(self.weights[start..stop].iter().copied())
    }
    fn range(&self,k:u32,n:u32)->std::ops::Range<u32>{
        let a=(f64::from(k*EDGE)-self.halo)/self.factor;
        let b=(f64::from((k+1)*EDGE)+self.halo)/self.factor;
        a.floor().max(0.) as u32/EDGE..(b.ceil() as u32).min(n).div_ceil(EDGE)
    }
}
struct Grid{horizontal:Axis,vertical:Axis,size:Coord}
impl Grid{
    fn new(src:Coord,size:Coord,kernel:Kernel,w:&mut Work<'_>)->Result<Self>{
        check(src)?;check(size)?;
        let horizontal=Axis::new(src[0],size[0],kernel,w)?;
        let vertical=Axis::new(src[1],size[1],kernel,w)?;
        Ok(Self{horizontal,vertical,size})
    }
    fn candidates(&self,keys:impl Iterator<Item=Coord>,w:&mut Work<'_>)->Result<BTreeSet<Coord>>{
        let mut out=BTreeSet::new();
        for [x,y] in keys{
            for row in self.vertical.range(y,self.size[1]){
                for col in self.horizontal.range(x,self.size[0]){
                    if out.insert([col,row]){w.reserve(48)?;}
                }
            }
        }
        Ok(out)
    }
    fn page(&self,key:Coord,blank:Color,depth:Depth,w:&Work<'_>,mut get:impl FnMut(u32,u32)->Color)->Result<Vec<Color>>{
        let mut page=vec![blank;PIXELS];
        let [x0,y0]=key.map(|v|v*EDGE);
        let width=(self.size[0]-x0).min(EDGE);
        let height=(self.size[1]-y0).min(EDGE);
        for j in 0..height{
            let mut accum=[Accumulator::default();SIDE];
            for (sy,wy) in self.vertical.taps(y0+j){
                if wy==0.{continue;}
                if sy%32==0{w.checkpoint()?;}
                for i in 0..width{
                    let dst=&mut accum[i as usize];
                    for (sx,wx) in self.horizontal.taps(x0+i){
                        if wx!=0.{dst.add(get(sx,sy),wy*wx);}
                    }
                }
            }
            for i in 0..width{
                page[j as usize*SIDE+i as usize]=quantize(accum[i as usize].finish(),depth);
            }
        }
        Ok(page)
    }
    fn pixels(&self,src:&Tiles,blank:Color,depth:Depth,w:&mut Work<'_>)->Result<Tiles>{
        let mut dest=Tiles::default();
        // Adjacent horizontal taps frequently straddle a tile edge.
        // Reuse both source rows without changing accumulation order.
        let compact=orthogonal::compact(src,w);
        let mut keys=[None;2];
        let mut lines=[[[0;4];SIDE];2];
        for key in self.candidates(src.iter().map(|(k,_)|k),w)?{
            w.page()?;
            let block=self.page(key,blank,depth,w,|x,y|{
                let col=x/EDGE;
                let slot=col as usize&1;
                if keys[slot]!=Some((col,y)) {
                    if blank!=CLEAR&&src.tile([col,y/EDGE]).is_none() {
                        lines[slot].fill(blank);
                    }else{
                        src.copy_row_into(col*EDGE,y,&mut lines[slot]);
                    }
                    keys[slot]=Some((col,y));
                }
                lines[slot][(x%EDGE) as usize]
            })?;
            orthogonal::save(&mut dest,key,block,blank,compact,w)?;
        }
        Ok(dest)
    }
    fn selection(&self,s:&Selection,w:&mut Work<'_>)->Result<Selection>{
        let mut out=Selection::new(self.size,s.base());
        w.reserve(BYTES)?;
        for key in self.candidates(s.iter().map(|(k,_)|k),w)?{
            w.reserve(PIXELS*2+64)?;
            let page=self.page(key,alpha(s.base()),Depth::Sixteen,w,|x,y|alpha(s.value(x,y)))?;
            out.set_page(key,page.iter().map(|v|v[3]).collect())?;
        }
        Ok(out)
    }
}
#[derive(Clone,Copy,Default)]
pub(crate) struct Accumulator{
    covered:[f64;3],
    color:[f64;3],
    a:f64,
}
impl Accumulator{
    pub(crate) fn add(&mut self,p:Color,v:f64){
        let a=f64::from(p[3])*v;
        self.a+=a;
        for (i,&ch) in p[..3].iter().enumerate(){
            self.covered[i]+=f64::from(ch)*a;
            self.color[i]+=f64::from(ch)*v;
        }
    }
    pub(crate) fn finish(self)->Color{
        fn component(x:f64)->u16{x.round().clamp(0.,65535.) as u16}
        let mut out=alpha(component(self.a));
        for (i,ch) in out[..3].iter_mut().enumerate(){
            *ch=component(if self.a>1e-6{self.covered[i]/self.a}else{self.color[i]});
        }
        out
    }
}
pub fn resize(doc:&mut Document,size:Coord,kernel:Kernel,w:&mut Work<'_>)->Result<()>{
    if doc.dimensions()==size{return Ok(());}
    let grid=Grid::new(doc.dimensions(),size,kernel,w)?;
    let mut next=doc.clone();
    crate::transform::prepare_smart(&mut next,false,w)?;
    let transform=[size[0] as f32/doc.width as f32,0.,0.,size[1] as f32/doc.height as f32,0.,0.];
    mousedraw_canvas::history::comps::remap(&mut next,[size[0] as f64/doc.width as f64,0.,0.,size[1] as f64/doc.height as f64])?;
    mousedraw_paths::transform(&mut next,None,|[x,y]|[x*size[0] as f64/doc.width as f64,y*size[1] as f64/doc.height as f64])?;
    mousedraw_guides::transform(&mut next,None,|[x,y]|[x*size[0] as f64/doc.width as f64,y*size[1] as f64/doc.height as f64])?;
    mousedraw_measure::transform(&mut next,doc.dimensions(),size,|[x,y]|[x*size[0] as f64/doc.width as f64,y*size[1] as f64/doc.height as f64])?;
    let ratio=(size[0]as f64/doc.width as f64*size[1]as f64/doc.height as f64).sqrt();
    mousedraw_filters::perspective::Book::project(&mut next,ratio,|[x,y]|[x*size[0]as f64/doc.width as f64,y*size[1]as f64/doc.height as f64])?;
    crate::regions::transform(&mut next,size,|[x,y]|[x*size[0] as f64/doc.width as f64,y*size[1] as f64/doc.height as f64])?;
    for l in &mut next.layers{
        mousedraw_typography::transform(l,transform)?;
        let m=[size[0]as f64/doc.width as f64,0.,0.,0.,size[1]as f64/doc.height as f64,0.,0.,0.,1.];
        if !mousedraw_smart::is_smart(l)&&!crate::gradient::reproject(doc,l,size,Some(m),false,w)?{l.pixels=grid.pixels(&l.pixels,CLEAR,next.depth,w)?;}
        if let Some(m)=&mut l.mask{
            *m=grid.pixels(m,alpha(l.mask_default),Depth::Sixteen,w)?;
            l.set_mask_feather((l.mask_feather()*ratio).min(512.))?;
        }
    }
    for (key,p) in &mut next.planes{
        *p=grid.pixels(p,mousedraw_canvas::vector_mask::base_for(doc,key),Depth::Sixteen,w)?;
    }
    if let Some(s)=&mut next.selection{*s=grid.selection(s,w)?;}
    [next.width,next.height]=size;
    let op=[size[0] as f64/doc.width as f64,0.,0.,0.,size[1] as f64/doc.height as f64,0.,0.,0.,1.];
    let charge=mousedraw_smart::comps::remap_edges(&mut next,doc.dimensions(),op,w.remaining(),w.ctx)?;
    w.reserve(charge)?;
    crate::transform::replace_smart(&mut next,doc.dimensions(),op,w)?;
    next.validate()?;
    *doc=next;
    Ok(())
}
/// Bounded scratch document for interactive colour and material previews.
/// Source assets and history remain owned by the original. Keep coverage,
/// clipping and folder order intact, but never rewrite object metadata.
pub fn proxy(doc:&Document,size:Coord,kernel:Kernel,w:&mut Work<'_>)->Result<Document>{
    if size==doc.dimensions(){return Ok(doc.clone());}
    if size[0]>doc.width||size[1]>doc.height{return Err("预览不能放大原始工程".into());}
    let grid=Grid::new(doc.dimensions(),size,kernel,w)?;
    let mut next=doc.clone();
    next.planes.clear();
    let ratio=(size[0] as f64/doc.width as f64*size[1] as f64/doc.height as f64).sqrt();
    for layer in &mut next.layers{
        if !doc.effective_visible(layer.id)&&layer.id!=doc.active{
            layer.pixels=Tiles::default();
            layer.mask=None;
            continue;
        }
        layer.pixels=grid.pixels(&layer.pixels,CLEAR,Depth::Sixteen,w)?;
        if let Some(m)=&mut layer.mask{
            *m=grid.pixels(m,alpha(layer.mask_default),Depth::Sixteen,w)?;
            layer.set_mask_feather((layer.mask_feather()*ratio).min(512.))?;
        }
        if let Some((tile,base))=mousedraw_canvas::vector_mask::get(doc,layer.id){
            next.planes.insert(mousedraw_canvas::vector_mask::key(layer.id),grid.pixels(tile,alpha(base),Depth::Sixteen,w)?);
        }
    }
    if let Some(s)=&doc.selection{next.selection=Some(grid.selection(s,w)?);}
    [next.width,next.height]=size;
    Ok(next)
}
