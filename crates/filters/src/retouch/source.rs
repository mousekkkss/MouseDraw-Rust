//! Immutable sampling windows. A composite only materializes tiles that
//! the inverse brush transform actually reaches.
use super::*;
use std::collections::{BTreeMap,VecDeque};
use mousedraw_canvas::{Tile,flatten_tile};

#[derive(Clone,Copy,Default,Debug,PartialEq,Eq)]
pub enum Range{#[default] Current,Below,All}
impl Range{
    pub fn name(self)->&'static str{match self{Self::Current=>"当前图层",Self::Below=>"当前及下方图层",Self::All=>"所有可见图层"}}
}
#[derive(Clone)]
enum Source{
    Plane{pixels:Tiles,mask:Option<u16>},
    Composite(Document)
}
#[derive(Clone)]
pub struct Reference{
    source:Source,
    pub size:Coord,
    tiled:bool,
}
impl Reference{
    pub fn from_doc(doc:&Document,id:u64,mask:bool,range:Range,ignore_adjust:bool)->Result<Self,String>{
        let layer=doc.layer(id).ok_or("原取样图层已移除，请重新取样")?;
        let source=if mask{
            Source::Plane{pixels:layer.mask.clone().ok_or("取样蒙版不存在")?,mask:Some(layer.mask_default)}
        }else if range==Range::Current{
            if layer.group||effect::adjustment(layer){return Err("当前图层没有可单独取样的像素".into())}
            Source::Plane{pixels:layer.pixels.clone(),mask:None}
        }else{
            let mut snapshot=doc.clone();
            let mut higher=false;
            for layer in &mut snapshot.layers{
                if (higher&&range==Range::Below&&!layer.group)||(ignore_adjust&&effect::adjustment(layer)){layer.visible=false}
                if layer.id==id{higher=true}
            }
            Source::Composite(snapshot)
        };
        Ok(Self{source,size:doc.dimensions(),tiled:false})
    }
    pub fn pattern(pixels:Tiles,size:Coord)->Result<Self,String>{
        if !size.iter().all(|v|(1..=65536).contains(v)){return Err("图案尺寸无效".into())}
        Ok(Self{source:Source::Plane{pixels,mask:None},size,tiled:true})
    }
    /// Identity sampling of a contiguous input segment. This avoids tile
    /// reconstruction and per-channel lookups during local repair.
    pub fn row(&self,mut x:u32,y:u32,mut out:&mut [Color]){
        out.fill(CLEAR);
        if y>=self.size[1]{return}
        if let Source::Composite(doc)=&self.source{
            mousedraw_canvas::sample_span(doc,x,y,false,out);
            return
        }
        let Source::Plane{pixels,mask}=&self.source else{return};
        while x<self.size[0]&&!out.is_empty(){
            let n=tiles::span(x,self.size[0]).min(out.len());
            let (dst,rest)=out.split_at_mut(n);
            if let Some(default)=mask{
                if let Some(t)=pixels.tile(tiles::coord(x,y)){
                    for (v,src) in dst.iter_mut().zip(&t.pixels()[tiles::offset(x,y)..]){
                        let a=src[3];*v=[a,a,a,65535];
                    }
                }else{dst.fill([*default,*default,*default,65535])}
            }else{dst.copy_from_slice(&pixels.row(x,y,self.size[0])[..n])}
            x+=n as u32;out=rest;
        }
    }
    pub fn bytes(&self)->usize{
        let count=match &self.source{
            Source::Plane{pixels,..}=>pixels.len(),
            Source::Composite(doc)=>doc.layers.iter().fold(0usize,|n,l|n.saturating_add(l.pixels.len()).saturating_add(l.mask.as_ref().map_or(0,Tiles::len))),
        };
        count.saturating_mul(tiles::BYTES)
    }
}
#[derive(Clone,Copy,Debug,PartialEq)]
pub struct Map{
    pub source:[f64;2],pub target:[f64;2],pub offset:[f64;2],
    pub scale:[f64;2],pub flip:[bool;2],pub angle:f64,
}
impl Default for Map{
    fn default()->Self{Self{source:[0.;2],target:[0.;2],offset:[0.;2],scale:[1.;2],flip:[false;2],angle:0.}}
}
impl Map{
    fn transform(self)->Result<[f64;6],String>{
        if self.source.iter().chain(&self.target).chain(&self.offset).any(|v|!v.is_finite()||v.abs()>1e7)
            ||self.scale.iter().any(|v|!(0.01..=64.).contains(v))||!self.angle.is_finite(){return Err("取样位置、角度或缩放无效".into())}
        let [u,v]=[0,1].map(|k|if self.flip[k]{-1./self.scale[k]}else{1./self.scale[k]});
        let (s,c)=self.angle.to_radians().sin_cos();
        let [x,y]=[0,1].map(|k|self.target[k]+self.offset[k]);
        Ok([c*u,s*u,-s*v,c*v,self.source[0]-u*(x*c+y*s),self.source[1]-v*(y*c-x*s)])
    }
    pub fn at(self,xy:[f64;2])->Option<[f64;2]>{
        let [a,b,c,d,u,v]=self.transform().ok()?;
        Some([a*xy[0]+b*xy[1]+u,c*xy[0]+d*xy[1]+v])
    }
}

pub struct Sampler{
    reference:Reference,
    cache:BTreeMap<Coord,Tile>,
    order:VecDeque<Coord>,
    matrix:[f64;6],
    smooth:bool,
    sparse:bool,
}
impl Sampler{
    pub fn new(reference:Reference,map:Map,smooth:bool)->Result<Self,String>{
        Ok(Self{reference,cache:Default::default(),order:Default::default(),matrix:map.transform()?,smooth,sparse:map.scale.iter().any(|n|*n<0.25)})
    }
    /// Disjoint samples (small on-screen cursors, extreme downscales) must
    /// not flatten a 128² image for every probe.
    pub fn sparse(mut self)->Self{self.sparse=true;self}
    fn point(&mut self,x:i64,y:i64)->Color{
        let [w,h]=self.reference.size.map(i64::from);
        let (x,y)=if self.reference.tiled{(x.rem_euclid(w),y.rem_euclid(h))}
            else if x>=0&&x<w&&y>=0&&y<h{(x,y)}else{return CLEAR};
        let (x,y)=(x as u32,y as u32);
        let key=tiles::coord(x,y);
        match &self.reference.source{
            Source::Plane{pixels,mask:None}=>pixels.pixel(x,y),
            Source::Plane{pixels,mask:Some(default)}=>{
                let v=pixels.tile(key).map_or(*default,|p|p.pixels()[tiles::offset(x,y)][3]);
                [v,v,v,65535]
            }
            Source::Composite(doc)=>{
                if self.sparse{
                    let mut p=CLEAR;mousedraw_canvas::sample_span(doc,x,y,false,std::slice::from_mut(&mut p));return p
                }
                if let Some(t)=self.cache.get(&key){return t.pixels()[tiles::offset(x,y)]}
                if self.order.len()>=24&&let Some(old)=self.order.pop_front(){self.cache.remove(&old);}
                let tile=Tile::from_pixels(flatten_tile(doc,key,false)).expect("full composite page");
                let v=tile.pixels()[tiles::offset(x,y)];
                self.order.push_back(key);self.cache.insert(key,tile);v
            }
        }
    }
    pub fn get(&mut self,x:f64,y:f64)->Color{
        let [a,b,c,d,u,v]=self.matrix;
        let x0=(x+0.5)*a+(y+0.5)*b+u-0.5;
        let y0=(x+0.5)*c+(y+0.5)*d+v-0.5;
        if !self.smooth||x0.fract()==0.&&y0.fract()==0.{return self.point(x0.round() as i64,y0.round() as i64)}
        let i=x0.floor() as i64;let j=y0.floor() as i64;
        let dx=x0-i as f64;let dy=y0-j as f64;
        let mut total=[0.;4];
        for (cx,cy,w) in [(i,j,(1.-dx)*(1.-dy)),(i+1,j,dx*(1.-dy)),(i,j+1,(1.-dx)*dy),(i+1,j+1,dx*dy)]{
            if w==0.{continue}
            let p=self.point(cx,cy);let alpha=w*p[3] as f64;
            for k in 0..3{total[k]+=alpha*p[k] as f64}
            total[3]+=alpha;
        }
        let a=word(total[3]);
        if a==0{return CLEAR}
        let [r,g,b]=[0,1,2].map(|k|word(total[k]/total[3]));
        [r,g,b,a]
    }
}
