//! Render from the immutable step source. A dirty block contributes only
//! destination pages touched by its bilinear cells, including the one-cell
//! support on the negative side. Undo includes blocks that became identity.
use super::*;
use std::collections::BTreeSet;
use mousedraw_tone::word;

impl Grid{
    fn regions<'a>(&'a self,size:Coord,before:Option<&'a Grid>)->impl Iterator<Item=[u32;4]>+'a{
        self.blocks.iter().enumerate().filter_map(move|(i,p)|{
            let previous=before.map(|g|&g.blocks[i]);
            if previous.is_some_and(|q|Arc::ptr_eq(p,q))||p.active==0&&previous.is_none_or(|q|q.active==0){return None}
            let [x,y]=[i%self.stride*BLOCK,i/self.stride*BLOCK];
            let span=|a:usize,d:usize,n:u32|{
                let scale=n as f64/(d-1)as f64;
                let lo=(a.saturating_sub(1)as f64*scale).floor()as u32;
                let hi=(((a+BLOCK).min(d-1)as f64*scale).ceil()as u32).min(n);
                [lo/EDGE,hi.div_ceil(EDGE)]
            };
            let [l,r]=span(x,self.cols,size[0]);let [t,b]=span(y,self.rows,size[1]);
            Some([l,t,r,b])
        })
    }
    pub(super) fn estimate(&self,size:Coord)->u64{
        self.regions(size,None).map(|[l,t,r,b]|u64::from(r-l)*u64::from(b-t)).sum()
    }
}
fn weights(t:f64,cubic:bool)->[f64;4]{
    if !cubic{return [0.,1.-t,t,0.]}
    let u=t*t;
    [-0.5*t*(1.-t)*(1.-t),1.+u*(1.5*t-2.5),t*(0.5+t*(2.-1.5*t)),0.5*u*(t-1.)]
}
pub(crate) struct SourcePixels<'a>{
    input:&'a Tiles,size:Coord,edge:Edge,cubic:bool,
}
impl<'a> SourcePixels<'a>{
    pub(crate) fn clamped(input:&'a Tiles,size:Coord,cubic:bool)->Self{Self{input,size,cubic,edge:Edge::Clamp}}
    fn index(&self,x:i64,y:i64)->Option<Coord>{
        let [w,h]=self.size.map(i64::from);
        if x>=0&&y>=0&&x<w&&y<h{return Some([x as u32,y as u32])}
        if self.edge==Edge::Clamp{Some([x.clamp(0,w-1)as u32,y.clamp(0,h-1)as u32])}else{None}
    }
    pub(crate) fn sample(&self,mut u:f64,mut v:f64)->Color{
        if self.edge==Edge::Clamp{u=u.clamp(0.,(self.size[0]-1)as f64);v=v.clamp(0.,(self.size[1]-1)as f64);}
        let x=u.floor()as i64;let y=v.floor()as i64;
        let dx=u-x as f64;let dy=v-y as f64;
        if dx==0.&&dy==0.{return self.index(x,y).map_or(CLEAR,|[x,y]|self.input.pixel(x,y))}
        let wx=weights(dx,self.cubic);let wy=weights(dy,self.cubic);
        let mut sum=[0f64;4];
        let fast=x>=1&&y>=1&&x+2<self.size[0]as i64&&y+2<self.size[1]as i64
            &&(x-1)/EDGE as i64==(x+2)/EDGE as i64&&(y-1)/EDGE as i64==(y+2)/EDGE as i64;
        let local=if fast{self.input.tile(tiles::coord(x as u32,y as u32))}else{None};
        if fast&&local.is_none(){return CLEAR}
        for (j,sy) in wy.into_iter().enumerate(){
            if sy==0.{continue}
            let by=y+j as i64-1;
            for (i,sx)in wx.into_iter().enumerate(){
                if sx==0.{continue}
                let bx=x+i as i64-1;
                let p=if let Some(page)=local{page.pixel(tiles::offset(bx as u32,by as u32))}
                    else if let Some([cx,cy])=self.index(bx,by){self.input.pixel(cx,cy)}else{continue};
                let a=sx*sy*p[3]as f64;
                sum[3]+=a;
                for k in 0..3{sum[k]+=a*p[k]as f64;}
            }
        }
        if sum[3]<0.5{
            if let Some([cx,cy])=self.index(u.round()as i64,v.round()as i64){
                let neighbor=self.input.pixel(cx,cy);if neighbor[3]==0{return neighbor}
            }
            return CLEAR
        }
        [word(sum[0]/sum[3]),word(sum[1]/sum[3]),word(sum[2]/sum[3]),word(sum[3])]
    }
}
pub(crate) fn render(input:&Tiles,size:Coord,depth:Depth,step:&Step,model:&Liquify,prior:Option<(&Grid,&Tiles)>,ctx:&Context)->Result<Tiles,String>{
    if !step.active(){return Ok(input.clone())}
    let map=model.resolve()?;
    let previous=prior.filter(|(grid,_)|grid.shape()==map.shape());
    let mut image=previous.map_or_else(||input.clone(),|(_,cached)|cached.clone());
    let mut pages=BTreeSet::new();
    for [left,top,right,bottom]in map.regions(size,previous.map(|(g,_)|g)){
        for y in top..bottom{for x in left..right{pages.insert([x,y]);}}
    }
    let source=SourcePixels{input,size,edge:model.edge,cubic:model.quality==Quality::Cubic};
    let mask=step.mask.as_ref().filter(|_|step.mask_enabled);
    let [width,height]=size.map(f64::from);
    for key in pages{
        ctx.checkpoint()?;
        let [w,h]=crate::render::valid(size,key);
        let original=input.tile(key);
        let mut page:Option<Vec<Color>>=None;
        for j in 0..h{
            if j%16==0{ctx.checkpoint()?}
            let y=key[1]*EDGE+j as u32;
            for i in 0..w{
                let x=key[0]*EDGE+i as u32;
                let opacity=mask.map_or(step.opacity,|m|mul(m.value(x,y),step.opacity));
                if opacity==0{continue}
                let [dx,dy,_]=map.sample([(x as f64+0.5)/width,(y as f64+0.5)/height]);
                if dx==0.&&dy==0.{continue}
                let index=j*SIDE+i;
                let base=original.map_or(CLEAR,|p|p.pixel(index));
                let q=source.sample(x as f64+dx*width,y as f64+dy*height);
                let mut pixel=crate::render::mix(base,q,opacity,step.blend,x,y,size[0]);
                if depth==Depth::Eight{pixel=rgba16(rgba8(pixel));}
                if pixel!=base{
                    let v=page.get_or_insert_with(||original.map_or_else(||vec![CLEAR;PIXELS],|t|t.read_pixels().into_owned()));
                    v[index]=pixel;
                }
            }
        }
        if let Some(data)=page{
            if data.iter().all(|p|*p==CLEAR){image.set(key,None)}
            else{image.set(key,Tile::from_pixels(data).map(Arc::new))}
        }else if previous.is_some(){image.set(key,original.cloned());}
    }
    Ok(image)
}
