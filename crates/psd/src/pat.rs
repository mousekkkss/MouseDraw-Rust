//! Photoshop pattern libraries. Standalone records have no outer length
//! prefix or per-record padding. PSD and ASL pattern tables have both.
use super::*;
use std::io::Cursor;
use mousedraw_fill::{Swatch,Work};
use styles::tileset;
const BAD_PAT:&str="PAT 文件不完整或图案数量超出 1 至 512 的限制";
type Preset=(Swatch,Tiles);
pub fn decode(raw:&[u8],w:&mut Work<'_>)->Result<Vec<Preset>,String>{
    let mut b=Budget::new(w.remaining(),w.context()).map_err(|e|e.0)?;
    let before=b.free;
    let items=parse(raw,&mut b).map_err(|e|e.0)?;
    w.reserve(before-b.free)?;
    Ok(items)
}
fn parse(raw:&[u8],b:&mut Budget<'_>)->Res<Vec<Preset>>{
    if raw.len()>512<<20{return Err(BAD_PAT.into());}
    let mut r=Input::new(Cursor::new(raw))?;
    if r.array::<6>()?!=*b"8BPT\0\x01"{return Err(BAD_PAT.into());}
    let n=r.u32()?;
    if !(1..=512).contains(&n){return Err(BAD_PAT.into());}
    b.claim(n as usize*768)?;
    let mut out=Vec::with_capacity(n as usize);
    for _ in 0..n{
        b.ctx.checkpoint()?;
        let (name,id,tile)=tileset::decode(&mut r,b)?;
        let mut swatch=Swatch::new(styles::clean(&name),tile.size);
        if swatch.name.is_empty(){swatch.name="图案".into();}
        if id.len()<=96&&id.bytes().all(|c|c.is_ascii_alphanumeric()||b"-_.".contains(&c)){swatch.id=id;}
        out.push((swatch,tile.pixels));
    }
    while r.remaining()>=12{
        if r.array::<4>()?!=*b"8BIM"{return Err(BAD_PAT.into());}
        r.skip(4)?;
        let count=r.u32()?;
        r.skip(u64::from(count))?;
    }
    if r.remaining()>3||r.bytes(r.remaining()as usize)?.iter().any(|n|*n!=0){return Err(BAD_PAT.into());}
    Ok(out)
}
pub fn encode(items:&[Preset],w:&mut Work<'_>)->Result<Vec<u8>,String>{
    if !(1..=512).contains(&items.len()){return Err(BAD_PAT.into());}
    let mut b=Budget::new(w.remaining(),w.context()).map_err(|e|e.0)?;
    let mut pool=tileset::Pool::default();
    pool.data.extend_from_slice(b"8BPT\0\x01");
    pool.data.extend_from_slice(&(items.len()as u32).to_be_bytes());
    for (swatch,pixels) in items{
        pool.add(swatch.size(),pixels,Some((&swatch.name,&swatch.id)),&mut b).map_err(|e|e.0)?;
    }
    let mut tree=Vec::new();
    descriptor::write(&mut tree,"null",&descriptor::Fields::from([("hierarchy".into(),descriptor::Field::List(vec![]))]));
    pool.data.try_reserve_exact(tree.len()+12).map_err(|_|BAD_PAT)?;
    pool.data.extend_from_slice(b"8BIMphry");
    pool.data.extend_from_slice(&(tree.len()as u32).to_be_bytes());
    pool.data.extend_from_slice(&tree);
    w.reserve(pool.data.capacity())?;
    Ok(pool.data)
}
#[cfg(test)]
mod tests{
    use super::*;
    #[test]
    fn compressed_and_raw_planes_share_one_record_without_truncating_the_next(){
        let ctx=Context::standalone();
        let mut w=Work::new(&ctx,24<<20);
        let mut source=Tiles::default();
        let size=[131,79];
        for y in 0..size[1]{
            for x in 0..size[0]{
                let n=(x+size[0]*y)as u16;
                source.row_mut(x,y,size[0])[0]=[0,n.wrapping_mul(1771),65535,if y%2==0{0}else{65535}];
            }
        }
        let item=(Swatch::new("RLE".into(),size),source.clone());
        let raw=encode(&[item.clone(),item],&mut w).unwrap();
        assert!(raw.len()<size[0]as usize*size[1]as usize*9);
        let decoded=decode(&raw,&mut w).unwrap();
        assert_eq!(decoded.len(),2);
        for (_,pixels) in decoded{
            for y in 0..size[1]{for x in 0..size[0]{
                assert_eq!(pixels.pixel(x,y),source.pixel(x,y));
            }}
        }
    }
    #[test]
    fn adjacent_unaligned_patterns_alpha_and_hidden_color(){
        let ctx=Context::standalone();
        let mut w=Work::new(&ctx,24<<20);
        let mut pixels=Tiles::default();
        let sample=[7,65534,3184,0];
        pixels.row_mut(1,1,3)[0]=sample;
        pixels.row_mut(2,1,3)[0]=[99,1002,6132,54321];
        let a=Swatch::new("测试".into(),[3,2]);
        let b=Swatch::new("Second".into(),[3,2]);
        let raw=encode(&[(a,pixels.clone()),(b,pixels)],&mut w).unwrap();
        assert_eq!(&raw[..14],b"8BPT\0\x01\0\0\0\x02\0\0\0\x01");
        let items=decode(&raw,&mut w).unwrap();
        assert_eq!(items.len(),2);
        assert_eq!(items[0].0.name,"测试");
        assert_eq!(items[1].0.name,"Second");
        assert_ne!(items[0].0.id,items[1].0.id);
        assert_eq!(items[0].1.pixel(1,1),sample);
        assert_eq!(items[1].1.pixel(2,1),[99,1002,6132,54321]);
        assert!(decode(&raw[..raw.len()/2],&mut w).is_err());
        assert!(decode(&raw,&mut Work::new(&ctx,64)).is_err());
    }
}
