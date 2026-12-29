//! Compact strips shared between native geometry and Photoshop channels.
//! Coordinates are signed. Samples always use straight RGBA16 little endian.
use crate::{Color,Coord,SIDE};
const BAD:&str="图层画布外的像素记录损坏，未移动图层";
pub const MAX:usize=256<<20;
pub struct Span<'a>{pub x:i32,pub y:i32,pub bytes:&'a [u8]}
impl Span<'_>{
    pub fn width(&self)->usize{self.bytes.len()/8}
    pub fn color(&self,n:usize)->Option<Color>{
        let start=n.checked_mul(8)?;
        let p=self.bytes.get(start..start.checked_add(8)?)?;
        Some(std::array::from_fn(|i|u16::from_le_bytes([p[i*2],p[i*2+1]])))
    }
}
fn valid(x:i32,y:i32,n:usize,size:Coord)->bool{
    (1..=SIDE).contains(&n)&&x.unsigned_abs()<=30_000_000&&y.unsigned_abs()<=30_000_000
        &&(y<0||y>=size[1]as i32||x>=size[0]as i32||x+n as i32<=0)
}
pub fn append(out:&mut Vec<u8>,size:Coord,x:i32,y:i32,row:&[Color])->Result<(),String>{
    let header=if out.is_empty(){12}else{0};
    if !valid(x,y,row.len(),size)||out.len()+10+row.len()*8+header>MAX{
        return Err(BAD.into());
    }
    if out.is_empty(){
        out.extend_from_slice(b"MCE1");
        for v in size{out.extend_from_slice(&v.to_le_bytes());}
    }
    out.extend_from_slice(&x.to_le_bytes());
    out.extend_from_slice(&y.to_le_bytes());
    out.extend_from_slice(&(row.len() as u16).to_le_bytes());
    for &p in row{for n in p{out.extend_from_slice(&n.to_le_bytes());}}
    Ok(())
}
pub fn visit<'a>(raw:&'a [u8],size:Coord,mut emit:impl FnMut(Span<'a>)->Result<(),String>)->Result<(),String>{
    if !(12..=MAX).contains(&raw.len())||!raw.starts_with(b"MCE1"){return Err(BAD.into());}
    for (n,b) in size.into_iter().zip(raw[4..12].chunks_exact(4)){
        if n.to_le_bytes()!=b{return Err(BAD.into());}
    }
    let mut rest=&raw[12..];
    while !rest.is_empty(){
        let h=rest.get(..10).ok_or(BAD)?;
        let x=i32::from_le_bytes(h[..4].try_into().map_err(|_|BAD)?);
        let y=i32::from_le_bytes(h[4..8].try_into().map_err(|_|BAD)?);
        let n=u16::from_le_bytes([h[8],h[9]]) as usize;
        if !valid(x,y,n,size){return Err(BAD.into());}
        let bytes=rest.get(10..10+8*n).ok_or(BAD)?;
        emit(Span{x,y,bytes})?;
        rest=&rest[10+8*n..];
    }
    Ok(())
}
