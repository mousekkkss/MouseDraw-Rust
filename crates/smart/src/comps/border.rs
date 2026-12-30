//! Reversible displacement. Off-page spans are kept in immutable attachments
//! shared by copies, rather than extending a dense surface to a distant point.
use super::*;
use canvas::{EDGE,SIDE,CLEAR};
use model::{EDGE_PREFIX,strips};
const RANGE:&str="图层移出画布的像素超过可保留范围，未修改原稿";
const CORRUPT:&str="图层画布外的像素记录损坏，未移动图层";

struct Map{
    size:Coord,
    base:Color,
    tiles:Tiles,
    writes:BTreeSet<Coord>,
    edge:Vec<u8>,
    free:usize,
    wide:bool,
}
impl Map{
    fn new(size:Coord,base:Color,tiles:Tiles,free:usize,wide:bool)->Self{
        Self{size,base,tiles,writes:BTreeSet::new(),edge:Vec::new(),free,wide}
    }
    fn reserve(&mut self,n:usize)->Result<()>{
        self.free=self.free.checked_sub(n).ok_or(RANGE)?;
        Ok(())
    }
    fn outside(&mut self,x:i32,y:i32,src:&[Color])->Result<()>{
        let Some(first)=src.iter().position(|p|*p!=self.base)else{return Ok(());};
        let last=src.iter().rposition(|p|*p!=self.base).ok_or(CORRUPT)?;
        let row=&src[first..=last];
        let x=x+first as i32;
        if x.unsigned_abs()>30_000_000||y.unsigned_abs()>30_000_000||row.len()>SIDE{return Err(RANGE.into());}
        let n=10+8*row.len();
        if self.edge.len()+n+12>strips::MAX{return Err(RANGE.into());}
        self.reserve(3*n)?;
        strips::append(&mut self.edge,self.size,x,y,row)
    }
    fn emit(&mut self,x:i32,y:i32,src:&[Color])->Result<()>{
        if src.is_empty(){return Ok(());}
        let [width,height]=self.size;
        if y<0||y>=height as i32||x>=width as i32||x+src.len() as i32<=0{
            return self.outside(x,y,src);
        }
        let mut i=(-x).max(0) as usize;
        if i>0{self.outside(x,y,&src[..i])?;}
        let mut dx=(x+i as i32) as u32;
        let dy=y as u32;
        while i<src.len()&&dx<width{
            let n=tiles::span(dx,width).min(src.len()-i);
            let span=&src[i..i+n];
            if span.iter().any(|v|*v!=self.base){
                if self.writes.insert(tiles::coord(dx,dy)){self.reserve(PAGE)?;}
                let dst=&mut self.tiles.row_mut_with(dx,dy,width,self.base)[..n];
                if self.wide{dst.copy_from_slice(span);}
                else{for (p,v) in dst.iter_mut().zip(span){*p=canvas::rgba16(canvas::rgba8(*v));}}
            }
            i+=n;dx+=n as u32;
        }
        if i<src.len(){self.outside(dx as i32,y,&src[i..])?;}
        Ok(())
    }
    fn source(&mut self,input:&Tiles,[dx,dy]:[i32;2],ctx:&Context)->Result<()>{
        for ([tx,ty],page) in input.iter(){
            ctx.checkpoint()?;
            let x=tx*EDGE;
            let y=ty*EDGE;
            let width=self.size[0].saturating_sub(x).min(EDGE) as usize;
            let rows=self.size[1].saturating_sub(y).min(EDGE);
            if width==0||rows==0{return Err(CORRUPT.into());}
            for j in 0..rows{
                let pos=j as usize*SIDE;
                self.emit(x as i32+dx,(y+j) as i32+dy,page.span(pos,width))?;
            }
        }
        Ok(())
    }
    fn finish(self,d:&mut Document,id:u64,key:&str,free:&mut usize,ctx:&Context)->Result<Tiles>{
        if self.edge.is_empty(){d.layer_mut(id).ok_or(MISS)?.metadata.remove(key);}
        else{
            let digest=hash(&self.edge,ctx)?;
            let slot=format!("{EDGE_PREFIX}{digest}");
            if let Some(existing)=d.assets.get(&slot){
                // Unreferenced attachment names can come from another
                // application. Reuse an existing edge only on exact equality.
                if existing.len()!=self.edge.len(){return Err(CORRUPT.into());}
                for (a,b) in existing.chunks(256<<10).zip(self.edge.chunks(256<<10)){
                    ctx.checkpoint()?;
                    if a!=b{return Err(CORRUPT.into());}
                }
            }
            d.layer_mut(id).ok_or(MISS)?.metadata.insert(key.into(),format!("\"{digest}\"").into());
            d.assets.entry(slot).or_insert_with(||self.edge.into());
        }
        *free=self.free;
        Ok(self.tiles)
    }
}
fn hash(bytes:&[u8],ctx:&Context)->Result<String>{
    let mut h=Sha256::new();
    for piece in bytes.chunks(256<<10){ctx.checkpoint()?;h.update(piece);}
    Ok(format!("{:x}",h.finalize()))
}
fn decode(d:&Document,id:u64,key:&str,size:Coord,ctx:&Context,mut emit:impl FnMut(i32,i32,&[Color])->Result<()>)->Result<()>{
    let Some(v)=d.layer(id).ok_or(MISS)?.metadata.get(key)else{return Ok(());};
    if v.len()!=66{return Err(CORRUPT.into());}
    let digest:String=serde_json::from_str(v).map_err(|_|CORRUPT)?;
    if digest.len()!=64||!digest.bytes().all(|b|b.is_ascii_hexdigit()){return Err(CORRUPT.into());}
    let src=d.assets.get(&format!("{EDGE_PREFIX}{digest}")).ok_or(CORRUPT)?;
    if src.len()>strips::MAX||hash(src,ctx)?!=digest{return Err(CORRUPT.into());}
    let mut row=[CLEAR;SIDE];
    let mut check=0;
    strips::visit(src,size,|span|{
        if check==0{ctx.checkpoint()?;check=256;}
        check-=1;
        for (pixel,part) in row.iter_mut().zip(span.bytes.chunks_exact(8)){
            *pixel=std::array::from_fn(|j|u16::from_le_bytes([part[j*2],part[j*2+1]]));
        }
        emit(span.x,span.y,&row[..span.width()])
    })
}
pub(super) struct Plane<'a>{
    pub layer:u64,pub role:&'a str,pub data:&'a Tiles,pub base:Color,
}
pub(super) fn shift(d:&mut Document,p:Plane<'_>,delta:[i32;2],free:&mut usize,ctx:&Context)->Result<Tiles>{
    if delta==[0,0]{return Ok(p.data.clone());}
    if delta.iter().any(|v|v.unsigned_abs()>20_000_000){return Err(RANGE.into());}
    let key=format!("{EDGE_PREFIX}{}",p.role);
    let size=d.dimensions();
    let wide=d.depth==Depth::Sixteen||p.role!="pixels";
    let mut out=Map::new(size,p.base,Tiles::default(),*free,wide);
    out.source(p.data,delta,ctx)?;
    decode(d,p.layer,&key,size,ctx,|x,y,row|out.emit(x+delta[0],y+delta[1],row))?;
    out.finish(d,p.layer,&key,free,ctx)
}

mod warp;
pub(super) use warp::{canvas_edges,layer_edges};
