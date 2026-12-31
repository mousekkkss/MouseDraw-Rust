//! Coordinate changes are performed on all project planes, including hidden
//! layers, linked masks and saved channels. Snapped mappings never resample.
use super::*;
use mousedraw_canvas::{MAX_SIDE,tiles};
use serde::{Serialize,Deserialize};
use std::collections::BTreeMap;
mod scale;
mod orthogonal;
pub(crate) use scale::Accumulator;
pub use scale::{Kernel,resize,proxy};
#[cfg(test)]mod tests;
#[cfg(test)]mod originals;

#[derive(Debug,Clone,Copy,PartialEq,Eq,Serialize,Deserialize)]
pub enum Basis{Upright,FlipX,FlipY,Clockwise,Counterclockwise,Half}
impl Basis{
    pub fn size(self,[w,h]:Coord)->Coord{
        if matches!(self,Self::Clockwise|Self::Counterclockwise){[h,w]}else{[w,h]}
    }
    fn inverse(self)->Self{
        match self{Self::Clockwise=>Self::Counterclockwise,Self::Counterclockwise=>Self::Clockwise,_=>self}
    }
    fn point(self,[w,h]:Coord,[x,y]:Coord)->Coord{
        match self{
            Self::Upright=>[x,y],
            Self::FlipX=>[w-1-x,y],
            Self::FlipY=>[x,h-1-y],
            Self::Clockwise=>[h-1-y,x],
            Self::Counterclockwise=>[y,w-1-x],
            Self::Half=>[w-1-x,h-1-y],
        }
    }
}
#[derive(Debug,Clone,Copy,PartialEq,Eq,Serialize,Deserialize)]
pub struct Layout{
    pub source:Coord,
    pub basis:Basis,
    /// Location of the oriented image's top-left corner in the new image.
    pub offset:[i32;2],
    pub size:Coord,
}
fn check(size:Coord)->Result<()>{
    if size.iter().any(|v|!(1..=MAX_SIDE).contains(v)){return Err(format!("画布尺寸范围为 1 至 {MAX_SIDE} px"));}
    Ok(())
}
impl Layout{
    /// SVG/typography boundary convention uses width, not the last pixel index.
    pub fn matrix(self)->[f32;6]{
        let [w,h]=self.source.map(|n|n as f32);
        let [x,y]=self.offset.map(|n|n as f32);
        match self.basis{
            Basis::Upright=>[1.,0.,0.,1.,x,y],
            Basis::FlipX=>[-1.,0.,0.,1.,w+x,y],
            Basis::FlipY=>[1.,0.,0.,-1.,x,h+y],
            Basis::Half=>[-1.,0.,0.,-1.,w+x,h+y],
            Basis::Clockwise=>[0.,1.,-1.,0.,h+x,y],
            Basis::Counterclockwise=>[0.,-1.,1.,0.,x,w+y],
        }
    }
    pub fn turn(size:Coord,basis:Basis)->Self{
        Self{source:size,basis,offset:[0;2],size:basis.size(size)}
    }
    pub fn canvas(source:Coord,size:Coord,offset:[i32;2])->Self{
        Self{source,size,offset,basis:Basis::Upright}
    }
    pub fn crop(source:Coord,[x0,y0,x1,y1]:[i32;4])->Result<Self>{
        let len=|a:i32,b:i32|i64::from(b)-i64::from(a);
        let size=[len(x0,x1),len(y0,y1)];
        if size.iter().any(|v|!(1..=i64::from(MAX_SIDE)).contains(v)){
            return Err("裁剪框大小无效".into());
        }
        let out=Self::canvas(source,size.map(|v|v as u32),[x0.saturating_neg(),y0.saturating_neg()]);
        out.validate()?;
        Ok(out)
    }
    fn validate(self)->Result<()>{
        check(self.source)?;
        check(self.size)?;
        if self.offset.iter().any(|v|v.unsigned_abs()>MAX_SIDE*4){
            return Err("画布偏移过大".into());
        }
        Ok(())
    }
    fn id(self)->bool{self.basis==Basis::Upright&&self.size==self.source&&self.offset==[0,0]}
    fn expands(self)->bool{
        let size=self.basis.size(self.source);
        (0..2).any(|a|self.offset[a]>0||self.offset[a]+(size[a] as i32)<self.size[a] as i32)
    }
    pub fn from_destination(self,[x,y]:Coord)->Option<Coord>{
        let old=self.basis.size(self.source);
        let xy=[x.wrapping_sub_signed(self.offset[0]),y.wrapping_sub_signed(self.offset[1])];
        if xy[0]>=old[0]||xy[1]>=old[1]{return None;}
        Some(self.basis.inverse().point(old,xy))
    }
    /// Transform the sparse index once. A single source tile can overlap at
    /// most four destination tiles, even on non-multiple canvas dimensions.
    fn pages(self,keys:impl Iterator<Item=Coord>,w:&mut Work<'_>)->Result<BTreeSet<Coord>>{
        let mut out=BTreeSet::new();
        for key in keys{
            let lo=key.map(|n|n*EDGE);
            if lo[0]>=self.source[0]||lo[1]>=self.source[1]{continue;}
            let hi=[(lo[0]+EDGE).min(self.source[0])-1,(lo[1]+EDGE).min(self.source[1])-1];
            let a=self.basis.point(self.source,lo);
            let b=self.basis.point(self.source,hi);
            let left=|i:usize|(a[i].min(b[i]) as i32+self.offset[i]).max(0) as u32/EDGE;
            let right=|i:usize|((a[i].max(b[i]) as i32+1+self.offset[i]).max(0) as u32).min(self.size[i]).div_ceil(EDGE);
            for y in left(1)..right(1){
                for x in left(0)..right(0){
                    if out.insert([x,y]){w.reserve(48)?;}
                }
            }
        }
        Ok(out)
    }
    fn indices(self,key:Coord,mut cb:impl FnMut(usize,Coord)){
        let [x0,y0]=key.map(|n|n*EDGE);
        let x1=self.size[0].min(x0+EDGE);
        let y1=self.size[1].min(y0+EDGE);
        for y in y0..y1{
            let row=(y-y0) as usize*SIDE;
            for x in x0..x1{
                if let Some(p)=self.from_destination([x,y]){cb(row+(x-x0) as usize,p);}
            }
        }
    }
    pub fn tiles(self,src:&Tiles,blank:Color,w:&mut Work<'_>)->Result<Tiles>{
        self.validate()?;
        if self.id(){return Ok(src.clone());}
        let mut out=Tiles::default();
        let compact=orthogonal::compact(src,w);
        let aligned=self.basis==Basis::Upright&&self.offset.iter().all(|i|i%EDGE as i32==0);
        let mut cache=BTreeMap::new();
        for key in self.pages(src.iter().map(|(k,_)|k),w)?{
            let [x0,y0]=key.map(|v|v*EDGE);
            if x0+EDGE<=self.size[0]&&y0+EDGE<=self.size[1]
                && let Some([sx,sy])=self.from_destination([x0,y0]){
                let input=tiles::coord(sx,sy);
                if (input[0]+1)*EDGE<=self.source[0]&&(input[1]+1)*EDGE<=self.source[1]
                    && let Some(tile)=src.tile(input){
                    if aligned{
                        w.reserve(96)?;
                        out.set(key,Some(tile.clone()));
                        continue;
                    }
                    if let Some(p)=self.from_destination([x0+EDGE-1,y0+EDGE-1])
                        && tiles::coord(p[0],p[1])==input{
                        let id=Arc::as_ptr(tile);
                        if let Some(prior)=cache.get(&id){
                            w.reserve(96)?;
                            out.set(key,Some(Arc::clone(prior)));
                            continue;
                        }
                        w.page()?;
                        let mut block=vec![blank;PIXELS];
                        self.fill(key,src,&mut block);
                        let result=orthogonal::finish(block,compact,w)?;
                        cache.insert(id,result.clone());
                        out.set(key,Some(result));
                        continue;
                    }
                }
            }
            w.page()?;
            let mut block=vec![blank;PIXELS];
            self.fill(key,src,&mut block);
            orthogonal::save(&mut out,key,block,blank,compact,w)?;
        }
        Ok(out)
    }
    pub fn selection(self,src:&Selection,w:&mut Work<'_>)->Result<Selection>{
        self.validate()?;
        if src.size()!=self.source{return Err("选区尺寸与变换源不符".into());}
        if self.id(){return Ok(src.clone());}
        let extra=src.base()>0&&self.expands();
        let base=if extra{0}else{src.base()};
        let mut out=Selection::new(self.size,base);
        let keys=if extra{self.pages(keys(self.source),w)?}else{self.pages(src.iter().map(|(key,_)|key),w)?};
        for key in keys{
            w.reserve(PIXELS*2+48)?;
            let mut p=vec![base;PIXELS];
            self.indices(key,|i,[x,y]|p[i]=src.value(x,y));
            out.set_page(key,p)?;
        }
        Ok(out)
    }
    pub fn apply(self,doc:&mut Document,w:&mut Work<'_>)->Result<()>{
        self.validate()?;
        if self.source!=doc.dimensions(){return Err("画布尺寸已发生变化".into());}
        if self.id(){return Err("画布尺寸未变化".into());}
        let mut next=doc.clone();
        crate::transform::prepare_smart(&mut next,false,w)?;
        let [a,b,c,d,tx,ty]=self.matrix().map(f64::from);
        mousedraw_canvas::history::comps::remap(&mut next,[a,b,c,d])?;
        mousedraw_paths::transform(&mut next,None,|[x,y]|[a*x+c*y+tx,b*x+d*y+ty])?;
        mousedraw_guides::transform(&mut next,None,|[x,y]|[a*x+c*y+tx,b*x+d*y+ty])?;
        mousedraw_measure::transform(&mut next,self.source,self.size,|[x,y]|[a*x+c*y+tx,b*x+d*y+ty])?;
        mousedraw_filters::perspective::Book::project(&mut next,(a*d-b*c).abs().sqrt(),|[x,y]|[a*x+c*y+tx,b*x+d*y+ty])?;
        crate::regions::transform(&mut next,self.size,|[x,y]|[a*x+c*y+tx,b*x+d*y+ty])?;
        for layer in &mut next.layers{
            mousedraw_typography::transform(layer,self.matrix())?;
            if !mousedraw_smart::is_smart(layer)&&!crate::gradient::reproject(doc,layer,self.size,Some([a,c,tx,b,d,ty,0.,0.,1.]),false,w)?{layer.pixels=self.tiles(&layer.pixels,CLEAR,w)?;}
            if let Some(v)=&mut layer.mask{*v=self.tiles(v,alpha(layer.mask_default),w)?;}
        }
        for (key,plane) in &mut next.planes{
            *plane=self.tiles(plane,mousedraw_canvas::vector_mask::base_for(doc,key),w)?;
        }
        if let Some(s)=&mut next.selection{
            *s=self.selection(s,w)?;
            if s.bounds().is_none(){next.selection=None;}
        }
        [next.width,next.height]=self.size;
        let charge=mousedraw_smart::comps::remap_edges(&mut next,self.source,[a,c,tx,b,d,ty,0.,0.,1.],w.remaining(),w.ctx)?;
        w.reserve(charge)?;
        crate::transform::replace_smart(&mut next,self.source,[a,c,tx,b,d,ty,0.,0.,1.],w)?;
        next.validate()?;
        *doc=next;
        Ok(())
    }
}
/// Change channel depth only on paint and composite data. A16 auxiliary
/// selections, masks and embedded files remain lossless.
pub fn change_depth(doc:&mut Document,depth:Depth,w:&mut Work<'_>)->Result<()>{
    if doc.depth==depth{return Err("当前已是所选通道位深".into());}
    if depth==Depth::Sixteen&&!mousedraw_smart::needs_canvas(doc){
        w.checkpoint()?;
        doc.depth=depth;
        return Ok(());
    }
    let mut next=doc.clone();
    crate::transform::prepare_smart(&mut next,true,w)?;
    if depth==Depth::Eight{
        let mut converted=BTreeMap::new();
        for l in &mut next.layers{
            let mut dest=Tiles::default();
            for (key,page) in l.pixels.iter(){
                let id=Arc::as_ptr(page);
                if let Some(prev)=converted.get(&id){
                    w.reserve(96)?;
                    dest.set(key,Some(Arc::clone(prev)));
                    continue;
                }
                let mut scratch=[[0;4];SIDE];
                if (0..SIDE).all(|y|page.scan(y*SIDE,&mut scratch).iter().all(|p|p.iter().all(|v|v%257==0))){
                    w.reserve(96)?;
                    dest.set(key,Some(page.clone()));
                    continue;
                }
                w.page()?;
                let mut opaque=Vec::with_capacity(PIXELS);
                for y in 0..SIDE {
                    opaque.extend(page.scan(y*SIDE,&mut scratch).iter().map(|&p|quantize(p,depth)));
                }
                let result=orthogonal::finish(opaque,w.ctx.prefer_compact_tiles() || page.buffer_bytes()<BYTES,w)?;
                converted.insert(id,result.clone());
                dest.set(key,Some(result));
            }
            l.pixels=dest;
        }
        next.paper=doc.paper.map(|p|quantize(p,depth));
    }
    next.depth=depth;
    w.checkpoint()?;
    *doc=next;
    Ok(())
}

pub fn bounds(tiles:&Tiles,size:Coord,w:&Work<'_>)->Result<Option<[u32;4]>>{
    let [mut l,mut t]=size;
    let (mut r,mut b)=(0,0);
    for ([cx,cy],page) in tiles.iter(){
        w.checkpoint()?;
        let (x0,y0)=(cx*EDGE,cy*EDGE);
        let n=size[0].saturating_sub(x0).min(EDGE) as usize;
        if n==0||(x0>=l&&y0>=t&&x0+EDGE<=r&&y0+EDGE<=b){continue;}
        for y in y0..(y0+EDGE).min(size[1]){
            let i=(y-y0) as usize*SIDE;
            let mut scratch=[[0;4];SIDE];
            let row=page.scan(i,&mut scratch[..n]);
            if let Some(index)=row.iter().position(|c|c[3]>0){
                l=l.min(x0+index as u32);
                r=r.max(x0+1+row.iter().rposition(|c|c[3]>0).unwrap_or(index) as u32);
                t=t.min(y);b=b.max(y+1);
            }
        }
    }
    Ok((r>l&&b>t).then_some([l,t,r,b]))
}
