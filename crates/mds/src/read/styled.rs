//! A stroke or shadow may draw on a tile with no paint. Keep a moving
//! neighbourhood of original pages and ask the canvas compositor to render
//! each affected destination once. Global-alignment effects require the
//! complete visible source, so decline when it cannot fit the same budget.
use super::*;
use mousedraw_canvas::{EDGE,PIXELS,flatten_tile,rgba8,style,tiles};
use std::{collections::BTreeSet,ops::Range};

pub(super) struct View<'a>{
    pub size:Coord,
    pub xs:&'a [Range<u32>],
    pub ys:&'a [Range<u32>],
    pub free:usize,
    pub budget:usize,
    pub ctx:&'a Context,
    pub halo:bool,
}

fn plane(d:&mut Document,i:usize,channel:Channel)->Result<&mut Tiles>{
    let layer=&mut d.layers[i];
    match channel{
        Channel::Paint=>Ok(&mut layer.pixels),
        Channel::Mask=>layer.mask.as_mut().ok_or_else(||INVALID.into()),
        Channel::Vector=>d.planes.get_mut(&mousedraw_canvas::vector_mask::key(layer.id)).ok_or_else(||INVALID.into()),
    }
}

struct Window<'a>{
    index:&'a [Part],
    active:BTreeSet<usize>,
    grid:Coord,
    radius:u32,
    global:bool,
    capacity:usize,
    reads:usize,
    probes:usize,
    last:Option<(Block,Arc<Tile>)>,
    mask_tiles:Option<Vec<u32>>,
}
impl Window<'_>{
    fn move_to(&mut self,input:&mut(impl Read+Seek),doc:&mut Document,c:Coord,ctx:&Context)->Result<()>{
        let [nx,ny]=self.grid;
        if self.global&&!self.active.is_empty(){return Ok(());}
        let mut next=BTreeSet::new();
        if self.global{
            if self.index.len()>self.capacity{return Err(BUDGET.into());}
            next.extend(0..self.index.len());
        }else{
            let r=self.radius;
            let left=c[0].saturating_sub(r);
            let right=(c[0]+r+1).min(nx);
            for row in c[1].saturating_sub(r)..(c[1]+r+1).min(ny){
                let first=self.index.partition_point(|part|part.0<row*nx+left);
                let end=self.index.partition_point(|part|part.0<row*nx+right);
                self.probes=self.probes.checked_sub(1+end-first).ok_or(BUDGET)?;
                if let Some(halos)=&self.mask_tiles{
                    for at in first..end{
                        let (key,i,kind,_)=self.index[at];
                        let distance=(key%nx).abs_diff(c[0]).max(row.abs_diff(c[1]));
                        if distance!=0&&(kind!=Channel::Mask||halos[i]<distance){continue;}
                        if next.len()>=self.capacity{return Err(BUDGET.into());}
                        next.insert(at);
                    }
                }else{
                    if next.len()+end-first>self.capacity{return Err(BUDGET.into());}
                    next.extend(first..end);
                }
            }
        }
        for &at in self.active.difference(&next){
            let (k,i,kind,_)=self.index[at];
            plane(doc,i,kind)?.set([k%nx,k/nx],None);
        }
        for &at in next.difference(&self.active){
            ctx.checkpoint()?;
            let (k,i,kind,b)=self.index[at];
            let tile=if let Some((prior,pixels))=&self.last&&*prior==b{
                pixels.clone()
            }else{
                self.reads=self.reads.checked_sub(1).ok_or(BUDGET)?;
                let tile=Arc::new(decode_tile(&b.read(input)?)?);
                self.last=Some((b,tile.clone()));
                tile
            };
            plane(doc,i,kind)?.set([k%nx,k/nx],Some(tile));
        }
        self.active=next;
        Ok(())
    }
}

/// Mark a conservative rectangle around each occupied source tile in
/// constant time. A prefix sum restores the union without a radius-squared
/// loop for each source or per-layer duplication on overlapping sheets.
fn footprint(index:&[Part],grid:Coord,r:u32,full:bool,ctx:&Context)->Result<Vec<i32>>{
    let [nx,ny]=grid;
    let stride=(nx+1)as usize;
    let mut map=vec![i32::from(full);stride*(ny+1)as usize];
    if full{return Ok(map);}
    let mut last=None;
    for (j,&(key,_,kind,_)) in index.iter().enumerate(){
        tick(ctx,j)?;
        if kind!=Channel::Paint||last==Some(key){continue;}
        last=Some(key);
        let x=key%nx;
        let y=key/nx;
        let x0=x.saturating_sub(r)as usize;
        let x1=(x+r+1).min(nx)as usize;
        let y0=y.saturating_sub(r)as usize*stride;
        let y1=(y+r+1).min(ny)as usize*stride;
        map[y0+x0]+=1;map[y0+x1]-=1;
        map[y1+x0]-=1;map[y1+x1]+=1;
    }
    for y in 0..ny as usize{
        let mut run=0;
        for x in 0..nx as usize{
            let at=y*stride+x;
            run+=map[at];
            let prior=if y==0{0}else{map[at-stride]};
            map[at]=run+prior;
        }
    }
    Ok(map)
}

impl View<'_>{
    pub(super) fn paint(&self,input:&mut(impl Read+Seek),doc:&mut Document,index:&[Part])->Result<Vec<u8>>{
        let grid=[self.xs.len()as u32,self.ys.len()as u32];
        let (padding,global)=doc.style_reach();
        let radius=padding.div_ceil(EDGE).min(grid[0].max(grid[1]));
        let mut full=false;
        let mut passes=0usize;
        let mut most=0usize;
        for layer in doc.layers.iter().filter(|l|l.visible&&l.opacity!=0){
            if let Some(program)=style::compiled(layer){
                full|=program.full_surface();
                passes+=program.style().items.len();
                most=most.max(program.style().items.len());
            }
        }
        let stride=grid[0]as usize+1;
        let free=self.free.checked_sub(stride*(grid[1]as usize+1)*4).ok_or(BUDGET)?;
        // Feather changes coverage but cannot introduce new paint. Read the
        // mask halo without expanding the visible paint footprint, retaining
        // only neighbours of the particular mask that needs them.
        let map=footprint(index,grid,if self.halo{0}else{radius},full,self.ctx)?;
        let affected=self.ys.iter().enumerate().filter(|(_,range)|range.start<range.end).map(|(y,_)|{
            self.xs.iter().enumerate().filter(|(x,r)|r.start<r.end&&map[y*stride+*x]>0).count()
        }).sum::<usize>();
        // Avoid unbounded work on wide surfaces or many active passes.
        // The caller can fall back to the independent embedded cover.
        let cost=affected.saturating_mul(PIXELS).saturating_mul((doc.layers.len()+passes).max(1));
        if cost>192_000_000{return Err(BUDGET.into());}
        let side=EDGE as usize+2*padding.min(640)as usize;
        let kernel=if self.halo{
            let span=(if padding>=EDGE{2*EDGE}else{EDGE})as usize;
            // The separable kernel retains only the output columns, not
            // the entire source rectangle. Include its contiguous lines.
            (span+10)*(span+2*padding as usize)*size_of::<f64>()+2*tiles::BYTES
        }else{side*side*16};
        let scratch=kernel+(5+most*3+affected.min(48))*tiles::BYTES;
        let available=free.checked_sub(scratch).ok_or(BUDGET)?;
        let mut resident=Window{
            index,active:BTreeSet::new(),grid,radius,global,
            capacity:available/(tiles::BYTES+1024),
            reads:(self.budget.saturating_mul(24)/tiles::BYTES).min(32768),
            probes:4_194_304,last:None,
            mask_tiles:self.halo.then(||doc.layers.iter().map(|l|l.mask_halo().div_ceil(EDGE)).collect()),
        };
        let [width,height]=self.size;
        let [w,h]=doc.dimensions();
        let source=|p:u32,n:u32,d:u32|(2*p+1)*d/(2*n);
        let mut pixels=vec![0;(width*height*4)as usize];
        if !full&&let Some(paper)=doc.paper{
            let rgba=rgba8(paper);
            for dst in pixels.chunks_exact_mut(4){dst.copy_from_slice(&rgba);}
        }
        for (cy,yr) in self.ys.iter().enumerate(){
            if yr.start==yr.end{continue;}
            for (cx,xr) in self.xs.iter().enumerate(){
                if xr.start==xr.end||map[cy*stride+cx]==0{continue;}
                self.ctx.checkpoint()?;
                let key=[cx as u32,cy as u32];
                resident.move_to(input,doc,key,self.ctx)?;
                let page=flatten_tile(doc,key,true);
                for y in yr.clone(){
                    let sy=source(y,height,h);
                    for x in xr.clone(){
                        let sx=source(x,width,w);
                        let value=rgba8(page[tiles::offset(sx,sy)]);
                        let at=(4*(y*width+x))as usize;
                        pixels[at..at+4].copy_from_slice(&value);
                    }
                }
            }
        }
        self.ctx.checkpoint()?;
        Ok(pixels)
    }
}
