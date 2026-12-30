//! The legacy cache of a transformed layer can extend beyond the canvas.
//! Outer strips use independent MDS block grids, with all high bytes
//! followed by all low bytes. Work only on typed, non-overlapping records.
use super::*;
use mousedraw_canvas::{Color,Depth,Tiles,MAX_SIDE,tiles};
use std::collections::BTreeMap;
use std::collections::BTreeSet;
mod transfer;
mod edges;
pub(super) use transfer::Rebase;

const MISALIGNED:&str="旧版画布外像素与当前尺寸或位深不符。请先取回未修改的旧工程";
const INVALID_MARGIN:&str="旧版画布外像素的位置、块长或附件用途无效。未更改原件";

fn number(name:&str)->Result<usize>{
    let n=name.parse::<usize>().map_err(|_|INVALID_MARGIN)?;
    if n>=1024||n.to_string()!=name{return Err(INVALID_MARGIN.into());}
    Ok(n)
}

#[derive(Clone,Copy,PartialEq,Eq,PartialOrd,Ord)]
struct Area{x:i32,y:i32,w:usize,h:usize}
impl Area{
    fn right(self)->i32{self.x+self.w as i32}
    fn bottom(self)->i32{self.y+self.h as i32}
    fn overlaps(self,b:Area)->bool{
        self.x<b.right()&&b.x<self.right()&&self.y<b.bottom()&&b.y<self.bottom()
    }
    fn read(record:&Value)->Result<Self>{
        let xy=|v:&Value|v.as_i64().filter(|n|n.unsigned_abs()<=10_000_000)
            .map(|n|n as i32).ok_or(INVALID_MARGIN);
        let (w,h)=(count(&record["w"])?,count(&record["h"])?);
        dims(w,h)?;
        Ok(Self{x:xy(&record["x"])?,y:xy(&record["y"])?,w,h})
    }
}

struct Strip{rect:Area,slot:usize,record:Value}
struct Blocks{offsets:Vec<usize>,data:Arc<[u8]>,size:[usize;2]}
impl Blocks{
    fn decode(&self,cell:usize,w:usize,h:usize)->Result<codec::Bytes>{
        let a=*self.offsets.get(cell).ok_or(INVALID_MARGIN)?;
        let b=*self.offsets.get(cell+1).ok_or(INVALID_MARGIN)?;
        codec::decode(self.data.get(a..b).ok_or(INVALID_MARGIN)?,w,h)
    }
}

/// Inspect the old file directory once, independently of the number of
/// linked copies. Only strip attachments are retained. Never follow a path.
#[derive(Default)]
pub struct Margins{
    rows:BTreeMap<usize,Vec<Strip>>,
    assets:BTreeMap<usize,Blocks>,
}

impl Margins{
    pub fn read(d:&Document,budget:usize,ctx:&Context)->Result<Self>{
        Self::parse(d,&mut Budget(budget),ctx)
    }

    pub(super) fn parse(d:&Document,b:&mut Budget,ctx:&Context)->Result<Self>{
        Self::inspect(d,b,ctx,None)
    }

    fn inspect(d:&Document,b:&mut Budget,ctx:&Context,retire:Option<&mut BTreeSet<usize>>)->Result<Self>{
        ctx.checkpoint()?;
        let mut out=Self::default();
        let Some(raw)=d.metadata.get(manifest::ROOT)else{return Ok(out);};
        if raw.len()>HEAD_LIMIT{return Err(RANGE.into());}
        if !raw.contains("\"margins\"")&&!raw.contains("\\u"){return Ok(out);}
        let mut root=directory(d,b,ctx)?;
        let Some(mut strips)=root.as_object_mut().ok_or(DAMAGED)?.remove("margins").filter(|v|!v.is_null())else{return Ok(out);};
        let groups=strips.as_object_mut().ok_or(INVALID_MARGIN)?;
        if groups.is_empty(){return Ok(out);}
        if groups.len()>1024{return Err(INVALID_MARGIN.into());}
        if root["width"]!=d.width||root["height"]!=d.height
            ||(root["depth"]==16)!=(d.depth==Depth::Sixteen){
            let Some(slots)=retire else{return Err(MISALIGNED.into());};
            b.spend(groups.len()*96)?;
            for name in groups.keys(){slots.insert(number(name)?);}
            return Ok(out);
        }
        let canvas=Area{x:0,y:0,w:d.width as usize,h:d.height as usize};
        dims(canvas.w,canvas.h)?;
        let mut shapes=BTreeMap::new();
        let factor=if d.depth==Depth::Sixteen{2}else{1};
        for (name,pieces) in groups{
            ctx.checkpoint()?;
            let n=number(name)?;
            let entries=pieces.as_array_mut().filter(|v|(1..=4).contains(&v.len())).ok_or(INVALID_MARGIN)?;
            b.spend(256+entries.len()*64)?;
            let mut row:Vec<Strip>=Vec::with_capacity(entries.len());
            for value in entries{
                let slot=count(&value["attachment"])?;
                let rect=Area::read(value)?;
                let size=[rect.w,rect.h];
                if slot>=2048||rect.overlaps(canvas)||row.iter().any(|s|s.rect.overlaps(rect))
                    ||shapes.insert(slot,size).is_some_and(|prior|prior!=size){
                    return Err(INVALID_MARGIN.into());
                }
                value.as_object_mut().ok_or(INVALID_MARGIN)?.remove("attachment");
                row.push(Strip{rect,slot,record:value.take()});
            }
            row.sort_by_key(|s|s.rect);
            out.rows.insert(n,row);
        }
        // Other margin rows can share the same grid. Crop archives, profile
        // data, pictures and editable originals must never alias that grid.
        let slots=shapes.keys().copied().collect::<Vec<_>>();
        exclusive(root,d,&slots,b,ctx)?;
        let parts=layers::index(d,b)?;
        for (slot,[w,h]) in shapes{
            ctx.checkpoint()?;
            let lengths=parts.get(slot).filter(|v|v.len()==factor*grid(w,h)).ok_or(INVALID_MARGIN)?;
            b.spend(256+lengths.len()*size_of::<usize>())?;
            let data=d.assets.get(&assets::key(slot)).ok_or(INVALID_MARGIN)?.clone();
            let mut offsets=Vec::with_capacity(lengths.len()+1);
            offsets.push(0usize);
            let mut at=0usize;
            for &n in lengths{
                at=at.checked_add(n).ok_or(INVALID_MARGIN)?;
                offsets.push(at);
            }
            if at!=data.len(){return Err(INVALID_MARGIN.into());}
            out.assets.insert(slot,Blocks{data,offsets,size:[w,h]});
        }
        Ok(out)
    }

    /// Equal canvas pixels are insufficient if the off-canvas strips differ.
    /// Compare compressed bytes and block boundaries, including hidden RGB.
    pub fn same(&self,id:usize,other:&Self,next:usize,work:&mut usize,ctx:&Context)->Result<bool>{
        ctx.checkpoint()?;
        let a=self.rows.get(&id).map_or(&[][..],Vec::as_slice);
        let b=other.rows.get(&next).map_or(&[][..],Vec::as_slice);
        if a.len()!=b.len(){return Ok(false);}
        for (a,b) in a.iter().zip(b){
            if a.rect!=b.rect||a.record!=b.record{return Ok(false);}
            let left=self.assets.get(&a.slot).ok_or(INVALID_MARGIN)?;
            let right=other.assets.get(&b.slot).ok_or(INVALID_MARGIN)?;
            if left.offsets!=right.offsets{return Ok(false);}
            if Arc::ptr_eq(&left.data,&right.data){continue;}
            for (x,y) in left.data.chunks(256<<10).zip(right.data.chunks(256<<10)){
                ctx.checkpoint()?;
                *work=work.checked_sub(x.len()).ok_or(BUDGET)?;
                if x!=y{return Ok(false);}
            }
        }
        Ok(true)
    }
}

pub struct Expanded{
    pub pixels:Tiles,
    pub size:[u32;2],
    /// Location of child pixel (0, 0) in the original parent source cache.
    pub origin:[i32;2],
    pub retained:usize,
}

impl Expanded{
    fn emit(&mut self,x:i32,y:i32,mut row:&[Color],b:&mut Budget)->Result<()>{
        let mut x=u32::try_from(x-self.origin[0]).map_err(|_|INVALID_MARGIN)?;
        let y=u32::try_from(y-self.origin[1]).map_err(|_|INVALID_MARGIN)?;
        if y>=self.size[1]||x>self.size[0]||row.len()>(self.size[0]-x)as usize{return Err(INVALID_MARGIN.into());}
        while !row.is_empty(){
            let len=tiles::span(x,self.size[0]).min(row.len());
            let (span,rest)=row.split_at(len);
            if span.iter().any(|&p|p!=tiles::CLEAR){
                if self.pixels.tile(tiles::coord(x,y)).is_none(){
                    b.spend(tiles::BYTES+512)?;
                    self.retained+=tiles::BYTES+512;
                }
                self.pixels.row_mut(x,y,self.size[0])[..len].copy_from_slice(span);
            }
            x+=len as u32;
            row=rest;
        }
        Ok(())
    }

    fn add(&mut self,rect:Area,blocks:&Blocks,b:&mut Budget,ctx:&Context)->Result<()>{
        visit(rect,blocks,ctx,|x,y,row|self.emit(x,y,row,b))
    }
}

// Both old cache expansion and a geometry edit read the same independent
// blocks. A wide exterior never requires allocating its entire rectangle.
fn visit(rect:Area,blocks:&Blocks,ctx:&Context,mut emit:impl FnMut(i32,i32,&[Color])->Result<()>)->Result<()>{
        let cells=grid(rect.w,rect.h);
        let deep=blocks.offsets.len()==2*cells+1;
        let columns=rect.w.div_ceil(SIDE);
        let mut line=[[0u16;4];SIDE];
        for cell in 0..cells{
            ctx.checkpoint()?;
            let x=cell%columns*SIDE;
            let y=cell/columns*SIDE;
            let w=(rect.w-x).min(SIDE);
            let h=(rect.h-y).min(SIDE);
            let high=blocks.decode(cell,w,h)?;
            let low=deep.then(||blocks.decode(cell+cells,w,h)).transpose()?;
            let low=low.as_ref().unwrap_or(&high);
            for j in 0..h{
                for (i,p) in line[..w].iter_mut().enumerate(){
                    let a=high.at(j*w+i);
                    let z=low.at(j*w+i);
                    *p=std::array::from_fn(|c|u16::from_be_bytes([a[c],z[c]]));
                }
                emit(rect.x+x as i32,rect.y+(y+j)as i32,&line[..w])?;
            }
        }
        Ok(())
}

fn interior(src:&Tiles,size:[u32;2],ctx:&Context,mut emit:impl FnMut(i32,i32,&[Color])->Result<()>)->Result<()>{
    for ([cx,cy],page) in src.iter(){
        ctx.checkpoint()?;
        if cx>=size[0].div_ceil(tiles::EDGE)||cy>=size[1].div_ceil(tiles::EDGE){return Err(INVALID_MARGIN.into());}
        let (x,y)=(cx*tiles::EDGE,cy*tiles::EDGE);
        let w=(size[0]-x).min(tiles::EDGE)as usize;
        for j in 0..(size[1]-y).min(tiles::EDGE){
            let row=&page.row(j as usize)[..w];
            let Some(first)=row.iter().position(|&p|p!=tiles::CLEAR)else{continue;};
            let last=row.iter().rposition(|&p|p!=tiles::CLEAR).ok_or(INVALID_MARGIN)?;
            emit(x as i32+first as i32,(y+j)as i32,&row[first..=last])?;
        }
    }
    Ok(())
}

/// Return the smallest canvas containing every stored margin and all actual
/// RGBA (even under alpha zero). A source without margins stays shared.
pub fn expand_plane(d:&Document,index:usize,cap:usize,ctx:&Context)->Result<Expanded>{
    let input=d.planes.get(&manifest::plane_key(index)).ok_or(MISSING)?;
    let mut free=Budget(cap);
    let book=Margins::parse(d,&mut free,ctx)?;
    let Some(parts)=book.rows.get(&index)else{
        return Ok(Expanded{pixels:input.clone(),size:d.dimensions(),origin:[0,0],retained:0});
    };
    free.spend(3*MAX_BLOCK+8192)?;
    let mut left=i32::MAX;
    let mut top=i32::MAX;
    let mut right=i32::MIN;
    let mut bottom=i32::MIN;
    let mut work=(cap as u64).saturating_mul(4).min(assets::DESKTOP_PIXELS);
    for item in parts{
        let a=item.rect;
        left=left.min(a.x);top=top.min(a.y);
        right=right.max(a.right());bottom=bottom.max(a.bottom());
        work=work.checked_sub((a.w*a.h)as u64).ok_or(BUDGET)?;
    }
    if work<(input.len()as u64).saturating_mul(tiles::PIXELS as u64){return Err(BUDGET.into());}
    interior(input,d.dimensions(),ctx,|x,y,row|{
        left=left.min(x);top=top.min(y);
        right=right.max(x+row.len()as i32);bottom=bottom.max(y+1);
        Ok(())
    })?;
    let size=[(right-left)as u32,(bottom-top)as u32];
    if size.iter().any(|n|!(1..=MAX_SIDE).contains(n)){
        return Err("旧版画布外内容的范围过大，已保留原稿".into());
    }
    let mut out=Expanded{pixels:Tiles::default(),size,origin:[left,top],retained:0};
    interior(input,d.dimensions(),ctx,|x,y,row|out.emit(x,y,row,&mut free))?;
    for item in parts{
        out.add(item.rect,book.assets.get(&item.slot).ok_or(INVALID_MARGIN)?,&mut free,ctx)?;
    }
    ctx.checkpoint()?;
    Ok(out)
}
