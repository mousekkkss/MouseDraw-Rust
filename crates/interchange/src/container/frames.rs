//! Validate animation control records without decoding the other frames.
//! This checks framing, not the compressed contents of non-displayed frames.
use super::{BAD,Context,LIMIT,Read,Result,Seek,SeekFrom,err,safe_size};

fn read<const N:usize>(source:&mut impl Read)->Result<[u8;N]>{
    let mut bytes=[0;N];
    source.read_exact(&mut bytes).map_err(|_|BAD)?;
    Ok(bytes)
}
pub(super) fn small(bytes:&[u8],at:usize)->u32{
    u32::from_le_bytes([bytes[at],bytes[at+1],bytes[at+2],0])
}
fn fits([w,h]:[u32;2],[x,y]:[u32;2],[width,height]:[u32;2])->bool{
    w>0&&h>0&&w<=width&&h<=height&&x<=width-w&&y<=height-h
}

/// A WebP frame consists of a 16-byte control record and a self-contained
/// chunk stream. Reject partial bitstreams, even after the visible frame.
pub(super) fn webp(
    source:&mut (impl Read+Seek),start:u64,len:u64,canvas:[u32;2],ctx:&Context,
)->Result<()>{
    if len<24{return Err(BAD.into());}
    let h=read::<16>(source)?;
    let pos=[2*small(&h,0),2*small(&h,3)];
    let size=[small(&h,6)+1,small(&h,9)+1];
    if !fits(size,pos,canvas){return Err(BAD.into());}
    let mut at=start+16;
    let end=start+len;
    let mut alpha=false;
    let mut pixels=false;
    let mut count=0usize;
    while at<end{
        if at+8>end{return Err(BAD.into());}
        if count.is_multiple_of(64){ctx.checkpoint()?;}
        count+=1;
        if count>4096{return Err(LIMIT.into());}
        let name=read::<4>(source)?;
        let n=u64::from(u32::from_le_bytes(read::<4>(source)?));
        at+=8+n+(n&1);
        if at>end{return Err(BAD.into());}
        match &name{
            b"ALPH"=>{
                if alpha||pixels||n==0{return Err(BAD.into());}
                alpha=true;
            }
            b"VP8L"=>{
                if alpha||pixels||n<5||read::<1>(source)?!=[0x2f]{return Err(BAD.into());}
                let bits=u32::from_le_bytes(read::<4>(source)?);
                if [1+(bits&0x3fff),1+((bits>>14)&0x3fff)]!=size{return Err(BAD.into());}
                pixels=true;
            }
            b"VP8 "=>{
                if pixels||n<10{return Err(BAD.into());}
                let hdr=read::<10>(source)?;
                let side=|i:usize|u32::from(u16::from_le_bytes([hdr[i],hdr[i+1]])&0x3fff);
                if hdr[3..6]!=[0x9d,0x01,0x2a]||[side(6),side(8)]!=size{return Err(BAD.into());}
                pixels=true;
            }
            _=>{}
        }
        source.seek(SeekFrom::Start(at)).map_err(err)?;
    }
    if !pixels{return Err(BAD.into());}
    Ok(())
}

fn number(source:&mut impl Read)->Result<u32>{
    Ok(u32::from_be_bytes(read::<4>(source)?))
}
fn pair(source:&mut impl Read)->Result<[u32;2]>{Ok([number(source)?,number(source)?])}

/// The default image may be a separate poster. fcTL before IDAT means it is
/// the first animation frame. All other frames must receive fdAT data.
pub(crate) fn png(source:&mut (impl Read+Seek),len:u64,ctx:&Context)->Result<()>{
    let mut at=8u64;
    source.seek(SeekFrom::Start(at)).map_err(err)?;
    let mut canvas=[0;2];
    let mut declared=0;
    let mut frames=0;
    let mut sequence=0;
    let mut default_image=false;
    let mut image_frame=false;
    let mut data=false;
    for index in 0..262144usize{
        if index.is_multiple_of(64){ctx.checkpoint()?;}
        if at.saturating_add(12)>len{return Err(BAD.into());}
        let bytes=number(source)?;
        let kind=read::<4>(source)?;
        at=at.checked_add(12+u64::from(bytes)).ok_or(BAD)?;
        if at>len{return Err(BAD.into());}
        match &kind{
            b"IHDR"=>{
                if index!=0||bytes!=13{return Err(BAD.into());}
                canvas=pair(source)?;
                safe_size(canvas)?;
            }
            b"acTL"=>{
                if bytes!=8||declared!=0||default_image{return Err(BAD.into());}
                declared=number(source)?;
                if declared==0{return Err(BAD.into());}
            }
            b"fcTL"=>{
                if bytes!=26||frames>=declared||(frames!=0&&!data)||number(source)?!=sequence{
                    return Err(BAD.into());
                }
                sequence+=1;
                let size=pair(source)?;
                let pos=pair(source)?;
                let delay_and_ops=read::<6>(source)?;
                if !fits(size,pos,canvas)||delay_and_ops[4]>2||delay_and_ops[5]>1{return Err(BAD.into());}
                image_frame=!default_image;
                if image_frame&&size!=canvas{return Err(BAD.into());}
                data=false;
                frames+=1;
            }
            b"IDAT"=>{
                if declared==0||(frames>0&&!image_frame){return Err(BAD.into());}
                if bytes!=0{
                    default_image=true;
                    data|=image_frame;
                }
            }
            b"fdAT"=>{
                if !default_image||image_frame||frames==0||bytes<4||number(source)?!=sequence{
                    return Err(BAD.into());
                }
                sequence+=1;
                data|=bytes>4;
            }
            b"IEND"=>{
                if bytes!=0||!default_image||!data||frames!=declared{return Err(BAD.into());}
                return Ok(());
            }
            _=>{}
        }
        source.seek(SeekFrom::Start(at)).map_err(err)?;
    }
    Err(LIMIT.into())
}
