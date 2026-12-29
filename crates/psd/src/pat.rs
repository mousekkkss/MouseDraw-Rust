//! Photoshop pattern libraries. Standalone records have no outer length
//! prefix or per-record padding. PSD and ASL pattern tables have both.
use super::*;
use std::io::Cursor;
use mousedraw_fill::{Swatch,Work};
use styles::tileset;
const BAD_PAT:&str="PAT 文件不完整或图案数量超出 1 至 512 的限制";
pub type Preset=(Swatch,Tiles);
pub fn decode(raw:&[u8],w:&mut Work<'_>)->Result<Vec<Preset>,String>{
    decode_with_warnings(raw,w).map(|(items,_)|items)
}
pub fn decode_with_warnings(raw:&[u8],w:&mut Work<'_>)->Result<(Vec<Preset>,Vec<String>),String>{
    let mut b=Budget::new(w.remaining(),w.context()).map_err(|e|e.0)?;
    let before=b.free;
    let items=parse(raw,&mut b).map_err(|e|e.0)?;
    w.reserve(before-b.free)?;
    Ok((items,b.warnings))
}
fn gimp(raw:&[u8],b:&mut Budget<'_>)->Res<Preset>{
    let mut r=Input::new(Cursor::new(raw))?;
    let offset=r.u32()?;
    if !(24..=65536).contains(&offset)||r.u32()?!=1{return Err(BAD_PAT.into());}
    let width=r.u32()?;let height=r.u32()?;let n=r.u32()?;
    let area=u64::from(width)*u64::from(height);
    if width.max(height)>16384||!(1..=16*1024*1024).contains(&area)||!(1..=4).contains(&n)
        ||u64::from(offset)+area*u64::from(n)!=raw.len()as u64||r.array::<4>()?!=*b"GPAT"{
        return Err(BAD_PAT.into());
    }
    let mut name=styles::clean(&String::from_utf8_lossy(&raw[24..offset as usize]));
    if name.is_empty(){name="图案".into();}
    let depth=n as usize;
    b.charge(area*8)?;
    let size=width.div_ceil(tiles::EDGE)as usize*height.div_ceil(tiles::EDGE)as usize;
    b.claim(768+size*(tiles::BYTES+512))?;
    let mut pixels=Tiles::default();
    for (y,line) in raw[offset as usize..].chunks_exact(depth*width as usize).enumerate(){
        b.ctx.checkpoint()?;
        for x in (0..width).step_by(tiles::SIDE){
            let target=pixels.row_mut(x,y as u32,width);
            for (pixel,sample) in target.iter_mut().zip(line[x as usize*depth..].chunks_exact(depth)){
                let rgb=if depth<3{[sample[0];3]}else{[sample[0],sample[1],sample[2]]};
                let a=if depth.is_multiple_of(2){sample[depth-1]}else{255};
                *pixel=[word(rgb[0]),word(rgb[1]),word(rgb[2]),word(a)];
            }
        }
    }
    Ok((Swatch::new(name,[width,height]),pixels))
}
fn parse(raw:&[u8],b:&mut Budget<'_>)->Res<Vec<Preset>>{
    if raw.len()>512<<20{return Err(BAD_PAT.into());}
    if !raw.starts_with(b"8BPT")&&raw.get(20..24)==Some(b"GPAT"){return Ok(vec![gimp(raw,b)?]);}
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
    fn native(mode:u32,depth:u16,channels:&[&[u8]],width:u16)->Vec<u8>{
        let mut raw=b"8BPT\0\x01\0\0\0\x01\0\0\0\x01".to_vec();
        raw.extend_from_slice(&mode.to_be_bytes());
        raw.extend_from_slice(&1u16.to_be_bytes());raw.extend_from_slice(&width.to_be_bytes());
        raw.extend_from_slice(b"\0\0\0\0\x01x");
        if mode==2{
            let mut palette=[0u8;768];palette[3..6].copy_from_slice(&[191,244,45]);
            raw.extend_from_slice(&palette);raw.extend_from_slice(&[0;4]);
        }
        raw.extend_from_slice(&3u32.to_be_bytes());
        let rect=[0u32,0,1,u32::from(width)].into_iter().flat_map(u32::to_be_bytes).collect::<Vec<_>>();
        let mut vm=rect.clone();
        vm.extend_from_slice(&(channels.len()as u32).to_be_bytes());
        for source in channels{
            vm.extend_from_slice(&1u32.to_be_bytes());
            vm.extend_from_slice(&(23+source.len()as u32).to_be_bytes());
            vm.extend_from_slice(&u32::from(depth).to_be_bytes());
            vm.extend_from_slice(&rect);vm.extend_from_slice(&depth.to_be_bytes());
            vm.push(0);vm.extend_from_slice(source);
        }
        vm.extend_from_slice(&[0;8]);
        raw.extend_from_slice(&(vm.len()as u32).to_be_bytes());raw.extend_from_slice(&vm);
        raw
    }
    #[test]
    fn foreign_pattern_color_models_are_bounded_and_warnings_are_returned(){
        let ctx=Context::standalone();let mut w=Work::new(&ctx,32<<20);
        let raw=native(2,8,&[&[1]],1);
        assert_eq!(decode(&raw,&mut w).unwrap()[0].1.pixel(0,0),[word(191),word(244),word(45),ONE]);
        let raw=native(4,8,&[&[255],&[0],&[0],&[85]],1);
        let (items,warnings)=decode_with_warnings(&raw,&mut w).unwrap();
        assert!(!warnings.is_empty());
        assert_eq!(items[0].1.pixel(0,0),[word(85),0,0,ONE]);
        let raw=native(9,8,&[&[255],&[128],&[128]],1);
        assert_eq!(decode(&raw,&mut w).unwrap()[0].1.pixel(0,0),[ONE;4]);
        let raw=native(0,1,&[&[0b01010000]],3);
        let pixels=decode(&raw,&mut w).unwrap().remove(0).1;
        assert_eq!(pixels.pixel(0,0),[ONE;4]);
        assert_eq!(pixels.pixel(1,0),[0,0,0,ONE]);
        let raw=native(1,32,&[&0.5f32.to_be_bytes()],1);
        assert_eq!(decode(&raw,&mut w).unwrap()[0].1.pixel(0,0),[32768,32768,32768,ONE]);
        let mut raw=[26u32,1,2,1,2].into_iter().flat_map(u32::to_be_bytes).collect::<Vec<_>>();
        raw.extend_from_slice(b"GPATG\0\x01\xaa\xff\0");
        let items=decode(&raw,&mut w).unwrap();
        assert_eq!(items[0].0.name,"G");
        assert_eq!(items[0].1.pixel(0,0),[257,257,257,word(170)]);
        assert_eq!(items[0].1.pixel(1,0),[ONE,ONE,ONE,0]);
        assert!(decode(&raw[..raw.len()-1],&mut w).is_err());
    }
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
