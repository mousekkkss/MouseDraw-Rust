//! Lossless, undoable document crop. Keep at most one immutable archive.
//! Integer crops have a known translation into it, so "Reveal all" can join
//! the current edits to the hidden border without resurrecting cleared layers.
use super::*;
use super::geometry::Layout;
use mousedraw_mds as mds;
use serde::{Serialize,Deserialize};
#[cfg(test)]mod tests;
mod frame;
pub use frame::Frame;
pub use mousedraw_smart::CROP_SOURCE as SOURCE;
const PIX:&str="mousedraw.crop.pixels";
const MASK:&str="mousedraw.crop.mask";
const INVALID:&str="原稿数据不完整，工程保持不变";
#[derive(Serialize,Deserialize,Clone,Copy)]
struct Entry{
    /// Top left of the current image in the coordinate system of the archive.
    offset:Option<[i32;2]>,
}
fn entry(d:&Document)->Option<Entry>{
    serde_json::from_str(d.metadata.get(SOURCE)?).ok()
}
pub fn can_reveal(d:&Document)->bool{d.assets.contains_key(SOURCE)&&entry(d).is_some_and(|v|v.offset.is_some())}
fn native(d:&Document)->bool{d.assets.contains_key(SOURCE)}
pub fn can_restore(d:&Document)->bool{native(d)||mousedraw_smart::has_legacy_crop(d)}
pub fn forget(d:&mut Document){
    d.assets.remove(SOURCE);d.metadata.remove(SOURCE);
    for l in &mut d.layers{l.forget_exterior(false);l.forget_exterior(true);}
}
fn estimate(d:&Document)->usize{
    let used=d.stored_tiles().saturating_mul(BYTES+256)
        .saturating_add(d.selection.as_ref().map_or(0,Selection::bytes));
    let used=d.assets.values().fold(used,|n,v|n.saturating_add(v.len()));
    d.metadata.values().chain(d.layers.iter().flat_map(|l|l.metadata.values()))
        .fold(used,|n,v|n.saturating_add(v.len()))
}
fn snapshot(doc:&Document,work:&mut Work<'_>)->Result<Arc<[u8]>>{
    let budget=work.remaining();
    if estimate(doc)>budget{return Err("当前内存不足以安全保留完整原稿，请先另存或提高内存预算".into());}
    let bytes=mds::encode_embedded(doc,budget/2,work.ctx)?;
    work.reserve(bytes.len())?;
    Ok(bytes.into())
}
fn open(doc:&Document,work:&mut Work<'_>)->Result<Document>{
    if !can_restore(doc){return Err("当前没有保留的裁剪原稿".into());}
    let restored=mousedraw_smart::recover_crop(doc,work.remaining(),work.ctx)?;
    work.reserve(estimate(&restored))?;
    Ok(restored)
}
/// Restore replaces the current state, but the enclosing editor keeps an undo entry.
pub fn restore(doc:&mut Document,work:&mut Work<'_>)->Result<()>{
    *doc=open(doc,work)?;Ok(())
}
fn join(current:&mut Tiles,other:&Tiles,bases:[Color;2],size:Coord,old:[i32;4],keep:[i32;4],work:&mut Work<'_>)->Result<()>{
    let intersect=|[x0,y0,x1,y1]:[i32;4],x:i32,y:i32|x>=x0&&x<x1&&y>=y0&&y<y1;
    let pages:Box<dyn Iterator<Item=Coord>+'_>=if bases[0]!=bases[1]{Box::new(keys(size))}
        else{Box::new(other.iter().map(|(k,_)|k))};
    for key in pages{
        work.checkpoint()?;
        let [x,y]=key.map(|n|(n*EDGE) as i32);
        let [r,b]=[(x+EDGE as i32).min(size[0] as i32),(y+EDGE as i32).min(size[1] as i32)];
        if r<=old[0]||x>=old[2]||b<=old[1]||y>=old[3]||
            (x>=keep[0]&&y>=keep[1]&&r<=keep[2]&&b<=keep[3]){continue;}
        if bases[0]==bases[1]&&(x>=keep[2]||r<=keep[0]||y>=keep[3]||b<=keep[1]){
            work.reserve(96)?;
            current.set(key,other.tile(key).cloned());continue;
        }
        work.page()?;
        let mut block=current.tile(key).map_or_else(||vec![bases[0];PIXELS],|v|v.pixels().to_vec());
        let tile=other.tile(key);
        for j in y..b{
            for i in x..r{
                if intersect(keep,i,j)||!intersect(old,i,j){continue;}
                let n=(j-y) as usize*SIDE+(i-x) as usize;
                block[n]=tile.map_or(bases[1],|p|p.pixels()[n]);
            }
        }
        store(current,key,block,bases[0]);
    }
    Ok(())
}
fn complete(doc:&Document,work:&mut Work<'_>)->Result<(Document,[i32;2])>{
    if !can_reveal(doc){return Err("当前工程没有可直接展开的隐藏区域".into());}
    let [dx,dy]=entry(doc).and_then(|v|v.offset).ok_or("当前工程没有可直接展开的隐藏区域")?;
    if dx.unsigned_abs()>65536||dy.unsigned_abs()>65536{return Err(INVALID.into());}
    let original=open(doc,work)?;
    let ox=(-dx).max(0);
    let oy=(-dy).max(0);
    let (x,y)=(dx+ox,dy+oy);
    let old=[ox,oy,ox+original.width as i32,oy+original.height as i32];
    let keep=[x,y,x+doc.width as i32,y+doc.height as i32];
    let size=[old[2].max(keep[2]) as u32,old[3].max(keep[3]) as u32];
    if size.iter().any(|&n|n>mousedraw_canvas::MAX_SIDE){return Err("展开后的画布超出最大尺寸".into());}
    let mut full=doc.clone();
    let archived=Layout::canvas(original.dimensions(),size,[ox,oy]);
    if doc.dimensions()!=size||x!=0||y!=0{
        Layout::canvas(doc.dimensions(),size,[x,y]).apply(&mut full,work)?;
    }
    for layer in &mut full.layers{
        let source=|key:&str|layer.metadata.get(key).and_then(|v|v.parse().ok()).and_then(|id|original.layer(id));
        if let Some(l)=source(PIX){
            let p=archived.tiles(&l.pixels,CLEAR,work)?;
            join(&mut layer.pixels,&p,[CLEAR;2],size,old,keep,work)?;
        }
        if let Some(l)=source(MASK)&&let Some(hidden)=&l.mask&&let Some(live)=&mut layer.mask{
            let p=archived.tiles(hidden,alpha(l.mask_default),work)?;
            join(live,&p,[alpha(layer.mask_default),alpha(l.mask_default)],size,old,keep,work)?;
        }
    }
    for (name,live) in &mut full.planes{
        if let Some(saved)=original.planes.get(name){
            let bases=[doc,&original].map(|d|mousedraw_canvas::vector_mask::base_for(d,name));
            let p=archived.tiles(saved,bases[1],work)?;
            join(live,&p,bases,size,old,keep,work)?;
        }
    }
    forget(&mut full);
    full.validate()?;
    Ok((full,[x,y]))
}
pub fn reveal(doc:&mut Document,work:&mut Work<'_>)->Result<()>{
    *doc=complete(doc,work)?.0;Ok(())
}
fn record(doc:&mut Document,data:Arc<[u8]>,offset:Option<[i32;2]>)->Result<()>{
    doc.assets.insert(SOURCE.into(),data);
    doc.metadata.insert(SOURCE.into(),serde_json::to_string(&Entry{offset}).map_err(|e|e.to_string())?.into());
    Ok(())
}
/// Non-integer transforms may be reverted to their intact embedded source,
/// but no longer have a pixel-aligned border that can safely be stitched.
pub fn preserve_for_warp(doc:&mut Document,work:&mut Work<'_>)->Result<()>{
    if native(doc)&&!can_reveal(doc){return Ok(());}
    let bytes=if can_reveal(doc){snapshot(&complete(doc,work)?.0,work)?}else{snapshot(doc,work)?};
    forget(doc);
    record(doc,bytes,None)
}
pub fn reframe(doc:&mut Document,size:Coord,offset:[i32;2],preserve:bool,work:&mut Work<'_>)->Result<()>{
    if doc.dimensions()==size&&offset==[0;2]{return Err("裁剪框与画布相同".into());}
    let mut at=offset;
    let mut next=if preserve&&can_reveal(doc){
        let (full,delta)=complete(doc,work)?;
        at=[at[0].saturating_sub(delta[0]),at[1].saturating_sub(delta[1])];
        full
    }else{doc.clone()};
    let initial=next.dimensions();
    let plan=Layout::canvas(initial,size,at);
    if size.iter().any(|&n|n==0||n>mousedraw_canvas::MAX_SIDE)
        ||at.iter().any(|v|v.unsigned_abs()>2*mousedraw_canvas::MAX_SIDE){return Err("裁剪尺寸或位置无效".into());}
    let lost=(0..2).any(|i|at[i]<0||at[i]+initial[i] as i32>size[i] as i32);
    if !preserve{forget(&mut next);}
    // Legacy crop snapshots have independent layer identities. Preserve the
    // edited state in its own native archive before any subsequent crop.
    else if lost&&!native(&next){
        let original=snapshot(&next,work)?;
        for l in &mut next.layers{
            l.metadata.insert(PIX.into(),l.id.to_string().into());
            if l.mask.is_some(){l.metadata.insert(MASK.into(),l.id.to_string().into());}
        }
        record(&mut next,original,Some(at.map(|v|-v)))?;
    }
    if initial!=size||at!=[0;2]{plan.apply(&mut next,work)?;}
    *doc=next;
    Ok(())
}

#[derive(Clone,Copy,Debug,PartialEq,Eq,Default)]
pub enum Reference{#[default]Transparent,First,Last}
#[derive(Clone,Copy,Debug,PartialEq,Eq)]
pub struct Trim{
    pub reference:Reference,pub threshold:u8,pub current:bool,
    pub sides:[bool;4],pub padding:u32,
}
impl Default for Trim{
    fn default()->Self{Self{reference:Reference::Transparent,threshold:0,current:false,sides:[true;4],padding:0}}
}
impl Trim{
    pub fn detect(self,d:&Document,work:&Work<'_>)->Result<[u32;4]>{
        let [width,height]=d.dimensions();
        let layer=&d.active_layer().pixels;
        let key=if self.reference==Reference::Transparent{CLEAR}else{
            let [x,y]=if self.reference==Reference::Last{[width-1,height-1]}else{[0;2]};
            if self.current{layer.pixel(x,y)}else{mousedraw_canvas::sample(d,x,y,false)}
        };
        let limit=u16::from(self.threshold.min(254))*257;
        let keep=|p:Color|if key[3]==0{p[3]>limit}else{p.iter().zip(key).any(|(&a,b)|a.abs_diff(b)>limit)};
        let mut bounds=[width,height,0,0];
        let known=if self.current{layer.iter().map(|(k,_)|k).collect()}else{d.content_coords()};
        let all=keep(CLEAR);
        let iter:Box<dyn Iterator<Item=Coord>>=if all{Box::new(keys([width,height]))}else{Box::new(known.iter().copied().collect::<Vec<_>>().into_iter())};
        for k in iter{
            work.checkpoint()?;
            let [x,y]=k.map(|n|n*EDGE);
            let [w,h]=d.tile_size(k);
            if x>=bounds[0]&&y>=bounds[1]&&x+w<=bounds[2]&&y+h<=bounds[3]{continue;}
            if !known.contains(&k){
                if all{bounds=[bounds[0].min(x),bounds[1].min(y),bounds[2].max(x+w),bounds[3].max(y+h)];}
                continue;
            }
            let composite;
            let block=if self.current{
                let Some(tile)=layer.tile(k)else{continue;};
                tile.pixels()
            }else{
                composite=flatten_tile(d,k,false);&composite
            };
            for row in 0..h{
                let span=&block[row as usize*SIDE..row as usize*SIDE+w as usize];
                if let Some(l)=span.iter().position(|p|keep(*p)){
                    let r=span.iter().rposition(|p|keep(*p)).unwrap_or(l);
                    bounds=[bounds[0].min(x+l as u32),bounds[1].min(y+row),bounds[2].max(x+r as u32+1),bounds[3].max(y+row+1)];
                }
            }
        }
        let [l,t,r,b]=bounds;
        if r<=l||b<=t{return Err("未检测到要保留的内容，请更换修边基准或降低容差".into());}
        let [top,right,bottom,left]=self.sides;
        Ok([if left{l.saturating_sub(self.padding)}else{0},if top{t.saturating_sub(self.padding)}else{0},
            if right{r.saturating_add(self.padding).min(width)}else{width},if bottom{b.saturating_add(self.padding).min(height)}else{height}])
    }
}
