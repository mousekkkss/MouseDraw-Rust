//! A retained bit means "use the user's complete RGBA value". In particular,
//! alpha zero is a deliberate erasure, not a missing value.
use super::*;
use mousedraw_canvas::{Coord,PIXELS,tiles::{coord,offset}};
use std::collections::{BTreeMap,BTreeSet};

const WORDS:usize=PIXELS/64;
type Bits=[u64;WORDS];
#[derive(Clone)]
pub struct Edits {
    size:[u32;2],
    rect:Area,
    values:Tiles,
    pages:Arc<BTreeMap<Coord,Box<Bits>>>,
}

fn remap(r:Area,from:[u32;2],to:[u32;2])->Result<Area>{
    inside(r,from)?;
    let mut result=[0;4];
    for i in [0,1]{
        let pos=|v:i32|((v as u64*to[i]as u64+u64::from(from[i]/2))/from[i]as u64)as i32;
        let start=pos(r[i]).min(to[i]as i32-1);
        result[i]=start;
        result[i+2]=(pos(r[i]+r[i+2])-start).max(1);
    }
    Ok(result)
}
fn check_png(data:&[u8],r:Area,ctx:&Context)->Result<()>{
    let info=mousedraw_refine::image_info_with_context(data,ctx)?;
    if info.mime!="image/png"||info.size!=size_of_area(r)?{return Err("链接底片与记录的裁片尺寸不符".into());}
    Ok(())
}
impl Edits {
    pub fn area(&self)->Area{self.rect}
    pub fn size(&self)->[u32;2]{self.size}
    pub fn detect(current:&Tiles,size:[u32;2],link:&Link,budget:usize,ctx:&Context)->Result<Option<Self>>{
        ctx.checkpoint()?;
        checked_size(size)?;
        checked_size(link.size)?;
        let [w,h]=size;
        if !current.within(w.div_ceil(EDGE),h.div_ceil(EDGE)){return Err(BOUNDS.into());}
        let area=remap(link.area,link.size,size)?;
        check_png(&link.data,link.area,ctx)?;
        let previous=Plane::decode(&link.data,area,budget,ctx)?;
        let mut room=left(budget,previous.bytes())?;
        // Remembered edit masks are binary. Nearest sampling prevents a
        // document resize from silently growing the protected region.
        let prior=if let Some(m)=&link.paint{
            let dst=remap(m.area,link.size,size)?;
            check_png(&m.data,m.area,ctx)?;
            let raw=Plane::decode(&m.data,m.area,room,ctx)?;
            room=left(room,raw.bytes())?;
            Some((raw,dst))
        }else{None};
        let count=w.div_ceil(EDGE) as usize*h.div_ceil(EDGE) as usize;
        room=left(room,count*96)?;
        let mut inspect:BTreeSet<Coord>=current.iter().map(|(k,_)|k).collect();
        let mut include=|[x,y,w,h]:Area|{
            let [l,t]=coord(x as u32,y as u32);
            let [r,b]=coord((x+w-1)as u32,(y+h-1)as u32);
            for j in t..=b{for i in l..=r{inspect.insert([i,j]);}}
        };
        include(area);
        if let Some((_,r))=&prior{include(*r);}
        let mut lo=size;
        let mut hi=[0,0];
        let mut pages=BTreeMap::new();
        for key in inspect{
            ctx.checkpoint()?;
            let [x0,y0]=key.map(|n|n*EDGE);
            let mut words=[0u64;WORDS];
            for y in y0..(y0+EDGE).min(h){
                let row=current.row(x0,y,w);
                for (i,c) in row.iter().enumerate(){
                    let x=x0+i as u32;
                    let marked=prior.as_ref().is_some_and(|(mask,r)|{
                        let dx=x as i32-r[0];
                        let dy=y as i32-r[1];
                        if dx<0||dy<0||dx>=r[2]||dy>=r[3]{return false;}
                        let [u,v]=mask.size();
                        let sx=(2*dx as u32+1)*u/(2*r[2]as u32);
                        let sy=(2*dy as u32+1)*v/(2*r[3]as u32);
                        mask.pixels.pixel(sx,sy)[3]>0
                    });
                    if !marked&&*c==previous.sample(x as i32,y as i32){continue;}
                    lo[0]=lo[0].min(x);lo[1]=lo[1].min(y);
                    hi[0]=hi[0].max(x+1);hi[1]=hi[1].max(y+1);
                    let bit=offset(x,y);
                    words[bit/64]|=1u64<<(bit%64);
                }
            }
            if words.iter().any(|&n|n!=0){
                room=left(room,size_of::<Bits>()+128)?;
                pages.insert(key,Box::new(words));
            }
        }
        ctx.checkpoint()?;
        if pages.is_empty(){return Ok(None);}
        let rect=[lo[0]as i32,lo[1]as i32,(hi[0]-lo[0])as i32,(hi[1]-lo[1])as i32];
        Ok(Some(Self{size,rect,values:current.clone(),pages:Arc::new(pages)}))
    }
    #[inline]
    pub fn color(&self,x:i32,y:i32)->Option<Color>{
        let [x,y]=[x as u32,y as u32];
        if x>=self.size[0]||y>=self.size[1]{return None;}
        let bits=self.pages.get(&coord(x,y))?;
        let index=offset(x,y);
        (bits[index/64]&(1u64<<(index%64))!=0).then(||self.values.pixel(x,y))
    }

    /// Only the intersection with target is changed. For a linked document
    /// layer pass a full-size target to retain marks beyond the new crop.
    pub fn apply(&self,target:&mut Plane,budget:usize,ctx:&Context)->Result<()>{
        ctx.checkpoint()?;
        let [w,_]=target.check()?;
        let Some([x0,y0,width,height])=cross(target.area,self.rect)else{return Ok(());};
        let mut room=left(budget,target.pixels.len().saturating_mul(96))?;
        let mut next=target.pixels.clone();
        let mut dirty=BTreeSet::new();
        for (&[u,v],page) in self.pages.iter(){
            ctx.checkpoint()?;
            for (word,&raw) in page.iter().enumerate(){
                let mut bits=raw;
                while bits!=0{
                    let pos=(64*word) as u32+bits.trailing_zeros();
                    bits&=bits-1;
                    let px=(u*EDGE+pos%EDGE) as i32;
                    let py=(v*EDGE+pos/EDGE) as i32;
                    if px<x0||py<y0||px>=x0+width||py>=y0+height{continue;}
                    let x=(px-target.area[0])as u32;
                    let y=(py-target.area[1])as u32;
                    let value=self.values.pixel(px as u32,py as u32);
                    if next.pixel(x,y)==value{continue;}
                    if dirty.insert(coord(x,y)){room=left(room,PAGE)?;}
                    next.row_mut(x,y,w)[0]=value;
                }
            }
        }
        next.prune(&dirty);
        ctx.checkpoint()?;
        target.pixels=next;
        Ok(())
    }

    pub fn mask(&self,budget:usize,ctx:&Context)->Result<Mask>{
        let size=size_of_area(self.rect)?;
        let bytes=plane::encode(size,Depth::Eight,budget,ctx,|x,y|{
            if self.color(self.rect[0]+x as i32,self.rect[1]+y as i32).is_some(){[65535;4]}else{CLEAR}
        })?;
        Ok(Mask::new(bytes,self.rect))
    }
}
