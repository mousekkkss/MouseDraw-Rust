//! Photoshop's compatibility image is planar. Composite a tile band once,
//! immediately emit red, and retain the other three planes as PackBits.
//! When the compression cache is full, the row-length table already tells
//! us exactly where each deferred band belongs. Replay just those bands
//! once for all three channels, without temporary images or file reads.
use super::*;

const CACHE_MAX:usize=96<<20;
#[cfg(test)]
mod tests;
const UNEQUAL:&str="合成图复算结果不一致，已停止写入，原文件未更改";

struct Table{bytes:Vec<u8>,entry:usize,height:usize}
impl Table{
    fn new(h:Header,b:&mut Budget<'_>)->Res<Self>{
        let entry=if h.long(){4}else{2};
        let height=h.height as usize;
        let len=height*h.channels*entry;
        b.claim(len)?;
        Ok(Self{bytes:vec![0;len],entry,height})
    }
    fn cell(&mut self,c:usize,y:u32)->&mut [u8]{
        let i=(c*self.height+y as usize)*self.entry;
        &mut self.bytes[i..i+self.entry]
    }
    fn record(&mut self,c:usize,y:u32,n:usize)->Res<()>{
        let bytes=u32::try_from(n).map_err(|_|HUGE)?.to_be_bytes();
        if self.entry==2&&n>65535{return Err(HUGE.into());}
        let cell=self.cell(c,y);
        cell.copy_from_slice(&bytes[4-cell.len()..]);
        Ok(())
    }
    fn check(&mut self,c:usize,y:u32,n:usize)->Res<()>{
        let cell=self.cell(c,y);
        let expected=cell.iter().fold(0usize,|v,&n|v*256+n as usize);
        if n!=expected{return Err(UNEQUAL.into());}
        Ok(())
    }
}
struct Line{raw:Vec<u8>,encoded:Vec<u8>,stride:usize}
impl Line{
    fn new(h:Header,b:&mut Budget<'_>)->Res<Self>{
        let n=h.width as usize*h.stride();
        b.claim(3*n)?;
        Ok(Self{raw:vec![0;n],encoded:Vec::with_capacity(2*n),stride:h.stride()})
    }
    fn clear(&mut self,v:u16){
        if self.stride==1{self.raw.fill(byte(v));}
        else if v.is_multiple_of(257){self.raw.fill(v as u8);}
        else{for pair in self.raw.chunks_exact_mut(2){pair.copy_from_slice(&v.to_be_bytes());}}
    }
    fn encode(&mut self){channels::pack(&self.raw,&mut self.encoded);}
}
struct Cache{max:usize,data:Vec<u8>}
impl Cache{
    fn add(&mut self,bytes:&[u8])->bool{
        let n=self.data.len()+bytes.len();
        if n>self.max{return false;}
        if n>self.data.capacity(){
            let capacity=n.max((self.data.capacity()*2).max(65536)).min(self.max);
            if self.data.try_reserve_exact(capacity-self.data.len()).is_err(){return false;}
        }
        self.data.extend_from_slice(bytes);true
    }
}
struct Pending{start:Option<usize>,length:[usize;3]}
impl Pending{
    fn slice<'a>(&self,slot:usize,cache:&'a Cache)->Option<&'a [u8]>{
        let start=self.start?+self.length[..slot].iter().sum::<usize>();
        Some(&cache.data[start..start+self.length[slot]])
    }
}

struct Page{offset:usize,width:usize,pixels:Vec<Color>}
struct Band{
    y:u32,
    rows:u32,
    paper:Color,
    pages:Vec<Page>,
}
fn matte(c:usize,p:Color)->u16{
    if c==3{p[3]}else{!mousedraw_canvas::mul(!p[c],p[3])}
}
impl Band{
    fn compose(doc:&Document,y:u32,rows:u32,b:&mut Budget<'_>,first:bool)->Res<Self>{
        b.ctx.checkpoint()?;
        let rows=rows.min(doc.height-y);
        let cy=y/EDGE;
        let keys=doc.content_in([0,cy],[(doc.width-1)/EDGE,cy]);
        if first{
            let n=if keys.is_empty(){1}else{rows};
            b.charge(u64::from(doc.width)*u64::from(n)*if doc.depth==Depth::Sixteen{8}else{4})?;
        }
        let mut pages=Vec::with_capacity(keys.len());
        for key in keys{
            b.ctx.checkpoint()?;
            let offset=key[0]as usize*tiles::SIDE;
            let width=tiles::SIDE.min(doc.width as usize-offset);
            let pixels=if rows==EDGE{
                mousedraw_canvas::flatten_tile(doc,key,true)
            }else{
                // Short final bands and memory-constrained runs retain only
                // the part of each tile that will actually reach the file.
                let tile=mousedraw_canvas::flatten_tile(doc,key,true);
                let begin=(y%EDGE)as usize*tiles::SIDE;
                tile[begin..begin+rows as usize*tiles::SIDE].to_vec()
            };
            pages.push(Page{offset,width,pixels});
        }
        Ok(Self{y,rows,paper:doc.paper.unwrap_or([0;4]),pages})
    }
    fn encode(&self,c:usize,scratch:&mut Line,ctx:&Context,mut emit:impl FnMut(u32,&[u8])->Res<()>)->Res<()>{
        scratch.clear(matte(c,self.paper));
        let stride=scratch.stride;
        for row in 0..self.rows{
            if row.is_multiple_of(8){ctx.checkpoint()?;}
            for page in &self.pages{
                let i=row as usize*tiles::SIDE;
                let source=&page.pixels[i..i+page.width];
                let start=stride*page.offset;
                let target=&mut scratch.raw[start..start+page.width*stride];
                if stride==1{
                    for (dst,&p) in target.iter_mut().zip(source){*dst=byte(matte(c,p));}
                }else{
                    for (pair,&p) in target.chunks_exact_mut(2).zip(source){pair.copy_from_slice(&matte(c,p).to_be_bytes());}
                }
            }
            if row==0||!self.pages.is_empty(){scratch.encode();}
            emit(self.y+row,&scratch.encoded)?;
        }
        Ok(())
    }
}
fn extra<W:Write+Seek>(w:&mut Output<W>,h:Header,table:&mut Table,line:&mut Line,c:usize,t:&Tiles,b:&mut Budget<'_>)->Res<()>{
    for first in (0..h.height).step_by(tiles::SIDE){
        let cy=first/EDGE;
        let pages=t.window([0,cy],[(h.width-1)/EDGE,cy]).collect::<Vec<_>>();
        let rows=EDGE.min(h.height-first);
        b.charge(line.raw.len()as u64*if pages.is_empty(){1}else{u64::from(rows)})?;
        line.clear(0);
        for row in 0..rows{
            if row.is_multiple_of(16){b.ctx.checkpoint()?;}
            let start=row as usize*tiles::SIDE;
            for &([cx,_],page) in &pages{
                let x=cx*EDGE;
                let n=tiles::span(x,h.width);
                let mut alpha=[0;tiles::SIDE];
                page.copy_alpha_span(start,&mut alpha[..n]);
                for (i,&a) in alpha[..n].iter().enumerate(){
                    channels::put(&mut line.raw,x as usize+i,line.stride,a);
                }
            }
            if row==0||!pages.is_empty(){line.encode();}
            table.record(c,first+row,line.encoded.len())?;
            w.put(&line.encoded)?;
        }
    }
    Ok(())
}

fn step(h:Header,b:&mut Budget<'_>)->Res<u32>{
    let cols=h.width.div_ceil(EDGE)as usize;
    // Scratch page, sparse column directory and the band itself all have
    // explicit allowances. Reserve headroom for the canvas compositor.
    b.claim(tiles::BYTES+cols*384)?;
    let row=cols*tiles::SIDE*size_of::<Color>();
    let mut rows=EDGE;
    while rows>1&&row*rows as usize>b.free/2{rows/=2;}
    let n=h.height.div_ceil(rows)as usize;
    b.claim(row*rows.min(h.height)as usize+n*size_of::<Pending>())?;
    Ok(rows)
}
pub(super) fn encode<W:Write+Seek>(w:&mut Output<W>,doc:&Document,h:Header,extras:&[(String,&Tiles)],b:&mut Budget<'_>)->Res<()>{
    run(w,doc,h,extras,b,CACHE_MAX).map(|_|())
}
fn run<W:Write+Seek>(w:&mut Output<W>,doc:&Document,h:Header,extras:&[(String,&Tiles)],b:&mut Budget<'_>,cache_cap:usize)->Res<usize>{
    let mut table=Table::new(h,b)?;
    let mut line=Line::new(h,b)?;
    let rows=step(h,b)?;
    let mut cache=Cache{max:cache_cap.min(b.free/2),data:Vec::new()};
    let mut pending=Vec::with_capacity(h.height.div_ceil(rows)as usize);
    w.u16(1)?;
    let table_position=w.pos()?;
    w.put(&table.bytes)?;
    let mut total=[0u64;3];
    let mut misses=0;
    for y in (0..h.height).step_by(rows as usize){
        let band=Band::compose(doc,y,rows,b,true)?;
        let base=cache.data.len();
        let mut item=Pending{start:Some(base),length:[0;3]};
        for c in 0..4{
            band.encode(c,&mut line,b.ctx,|y,packed|{
                table.record(c,y,packed.len())?;
                if c==0{return w.put(packed);}
                item.length[c-1]+=packed.len();
                total[c-1]+=packed.len()as u64;
                if item.start.is_some()&&!cache.add(packed){
                    item.start=None;
                    cache.data.truncate(base);
                }
                Ok(())
            })?;
        }
        if item.start.is_none(){misses+=1;}
        pending.push(item);
    }
    let green=w.pos()?;
    let blue=green+total[0];
    let alpha=blue+total[1];
    if !h.long()&&alpha+total[2]>i32::MAX as u64{return Err(HUGE.into());}
    if misses==0{
        for slot in 0..3{
            for item in &pending{
                b.ctx.checkpoint()?;
                w.put(item.slice(slot,&cache).ok_or(BAD)?)?;
            }
        }
    }else{
        let mut positions=[green,blue,alpha];
        for (index,item) in pending.iter().enumerate(){
            b.ctx.checkpoint()?;
            let band=if item.start.is_none(){Some(Band::compose(doc,index as u32*rows,rows,b,false)?)}else{None};
            for (slot,position) in positions.iter_mut().enumerate(){
                w.goto(*position)?;
                if let Some(data)=item.slice(slot,&cache){w.put(data)?;}
                else{
                    band.as_ref().ok_or(BAD)?.encode(slot+1,&mut line,b.ctx,|y,packed|{
                        table.check(slot+1,y,packed.len())?;
                        w.put(packed)
                    })?;
                }
                *position+=item.length[slot]as u64;
            }
        }
    }
    drop(cache);
    drop(pending);
    for (i,(_,tiles)) in extras.iter().enumerate(){extra(w,h,&mut table,&mut line,i+4,tiles,b)?;}
    let end=w.pos()?;
    if !h.long()&&end>i32::MAX as u64{return Err(HUGE.into());}
    w.goto(table_position)?;w.put(&table.bytes)?;w.goto(end)?;
    Ok(misses)
}
