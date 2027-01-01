//! Classic, little-endian TIFF. Independent Deflate strips and horizontal
//! differences keep memory bounded to a band, including the alpha plane.
use super::*;
use flate2::{Compression,write::ZlibEncoder};
use std::io::SeekFrom;
const LARGE:&str="TIFF 文件超过 4 GiB，请缩小输出尺寸";
fn position<W:Seek>(w:&mut W)->Result<u32>{u32::try_from(w.stream_position().map_err(err)?).map_err(|_|LARGE.into())}
fn align<W:Seek+Write>(w:&mut W)->Result<u32>{
    if position(w)?%2!=0{w.write_all(&[0]).map_err(err)?;}
    position(w)
}
fn blob<W:Seek+Write>(w:&mut W,values:&[u8])->Result<u32>{
    if values.len()<=4{
        let mut bytes=[0;4];bytes[..values.len()].copy_from_slice(values);return Ok(u32::from_le_bytes(bytes));
    }
    let p=align(w)?;w.write_all(values).map_err(err)?;Ok(p)
}
pub(super) fn write<W:Write+Seek>(mut sink:W,doc:&Document,s:&Settings,budget:usize,ctx:&Context)->Result<()>{
    let [w,h]=dimensions(doc,s,ctx)?;
    let rows=(262144/w).clamp(1,32);
    let cap=budget.checked_sub(w as usize*rows as usize*16+(2<<20)).ok_or(LIMIT)?;
    let prepared=render::prepare(doc,s,cap,ctx)?;
    let n=h.div_ceil(rows);
    let mut offsets=render::buffer(n as usize*4)?;
    let mut lengths=render::buffer(n as usize*4)?;
    let mut strip=render::buffer(w as usize*rows as usize*8)?;
    ctx.checkpoint()?;
    sink.write_all(b"II*\0\0\0\0\0").map_err(err)?;
    render::prepared_rows(prepared,|y,line|{
        let mut prior=[0;4];
        for &pixel in line{
            for i in 0..4{
                strip.extend_from_slice(&pixel[i].wrapping_sub(prior[i]).to_le_bytes());
            }
            prior=pixel;
        }
        if (y+1)%rows==0||y+1==h{
            let start=position(&mut sink)?;
            let mut z=ZlibEncoder::new(&mut sink,Compression::fast());
            z.write_all(&strip).map_err(err)?;
            z.finish().map_err(err)?;
            offsets.extend_from_slice(&start.to_le_bytes());
            lengths.extend_from_slice(&(position(&mut sink)?-start).to_le_bytes());
            strip.clear();
        }
        Ok(())
    })?;
    let bits=blob(&mut sink,&[16,0,16,0,16,0,16,0])?;
    let starts=blob(&mut sink,&offsets)?;
    let sizes=blob(&mut sink,&lengths)?;
    let res=align(&mut sink)?;
    sink.write_all(&((doc.dpi*1000.).round().max(1.) as u32).to_le_bytes()).map_err(err)?;
    sink.write_all(&1000u32.to_le_bytes()).map_err(err)?;
    let mut tags:Vec<(u16,u16,u32,u32)>=vec![
        (256,4,1,w),(257,4,1,h),(258,3,4,bits),(259,3,1,8),(262,3,1,2),
        (273,4,n,starts),(274,3,1,1),(277,3,1,4),(278,4,1,rows),(279,4,n,sizes),
        (282,5,1,res),(283,5,1,res),(284,3,1,1),(296,3,1,2),(317,3,1,2),(338,3,1,2),
    ];
    let xmp=formats::metadata(s);
    if !xmp.is_empty(){tags.push((700,1,xmp.len() as u32,blob(&mut sink,xmp.as_bytes())?));}
    let icc=render::profile(doc,s)?;
    if !icc.is_empty(){tags.push((34675,7,icc.len() as u32,blob(&mut sink,&icc)?));}
    let start=align(&mut sink)?;
    sink.write_all(&(tags.len() as u16).to_le_bytes()).map_err(err)?;
    for (tag,kind,count,data) in tags{
        sink.write_all(&tag.to_le_bytes()).map_err(err)?;
        sink.write_all(&kind.to_le_bytes()).map_err(err)?;
        sink.write_all(&count.to_le_bytes()).map_err(err)?;
        sink.write_all(&data.to_le_bytes()).map_err(err)?;
    }
    sink.write_all(&0u32.to_le_bytes()).map_err(err)?;
    position(&mut sink)?;
    sink.seek(SeekFrom::Start(4)).map_err(err)?;
    sink.write_all(&start.to_le_bytes()).map_err(err)?;
    sink.seek(SeekFrom::End(0)).map_err(err)?;
    sink.flush().map_err(err)
}
