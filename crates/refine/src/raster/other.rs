use super::*;

fn u24(d:&[u8],i:usize)->u32{u32::from_le_bytes([d[i],d[i+1],d[i+2],0])}
pub(super) fn webp(d:&[u8],plan:&mut Strips,ctx:&Context)->Result<ImageInfo>{
    if le32(d,4)?as usize!=d.len()-8{return Err(BAD.into());}
    let mut requested=None;
    let mut image=None;
    let mut alpha=false;
    let mut i=12;
    for _ in 0..256{
        ctx.checkpoint()?;
        if i==d.len(){break;}
        let kind=slice::<4>(d,i)?;
        let size=le32(d,i+4)?as usize;
        if size>d.len()-i-8{return Err(BAD.into());}
        let end=i+8+size+size%2;
        if end>d.len(){return Err(BAD.into());}
        let body=&d[i+8..i+8+size];
        match &kind{
            b"VP8X"=>{
                if i!=12||size!=10||body[0]&2!=0{return Err(BAD.into());}
                requested=Some([1+u24(body,4),1+u24(body,7)]);
                if body[0]&!0x10!=0{plan.webp=true;}
            }
            b"VP8L"=>{
                if image.is_some()||alpha||size<5||body[0]!=47{return Err(BAD.into());}
                let bits=le32(body,1)?;
                if bits>>29!=0{return Err(BAD.into());}
                image=Some([1+(bits&0x3fff),1+((bits>>14)&0x3fff)]);
            }
            b"VP8 "=>{
                if image.is_some()||size<10||body[3..6]!=[157,1,42]{return Err(BAD.into());}
                image=Some([le16(body,6)?&0x3fff,le16(body,8)?&0x3fff]);
            }
            b"ALPH"=>{
                if image.is_some()||alpha||size==0{return Err(BAD.into());}
                alpha=true;
            }
            b"ANIM"|b"ANMF"=>return Err(BAD.into()),
            _=>{plan.remove(i,end);plan.webp=true;}
        }
        i=end;
    }
    if i!=d.len()||requested.is_some()&&requested!=image{return Err(BAD.into());}
    ImageInfo::new(WEBP,image.ok_or(BAD)?)
}

fn palette(flag:u8)->usize{if flag&128==0{0}else{6usize<<(flag&7)}}
fn skip(d:&[u8],i:&mut usize,ctx:&Context)->Result<()>{
    let mut next=*i;
    loop{
        if *i>=next{ctx.checkpoint()?;next=*i+65536;}
        let size=*d.get(*i).ok_or(BAD)?;
        *i+=1+usize::from(size);
        if size==0{return Ok(());}
    }
}
pub(super) fn gif(d:&[u8],plan:&mut Strips,ctx:&Context)->Result<ImageInfo>{
    let extent=[le16(d,6)?,le16(d,8)?];
    let mut i=13+palette(d[10]);
    let mut seen=false;
    for _ in 0..4096{
        ctx.checkpoint()?;
        let start=i;
        let kind=*d.get(i).ok_or(BAD)?;i+=1;
        match kind{
            0x3b if i==d.len()&&seen=>return ImageInfo::new(GIF,extent),
            0x21=>{
                let label=*d.get(i).ok_or(BAD)?;i+=1;
                skip(d,&mut i,ctx)?;
                if label!=0xf9||i-start!=8{plan.remove(start,i);}
            }
            0x2c if !seen&&i+10<=d.len()=>{
                let dims=[le16(d,i+4)?,le16(d,i+6)?];
                if dims.contains(&0)||le16(d,i)?+dims[0]>extent[0]||le16(d,i+2)?+dims[1]>extent[1]{return Err(BAD.into());}
                i+=9+palette(d[i+8]);
                if !matches!(d.get(i),Some(2..=8)){return Err(BAD.into());}
                i+=1;
                if d.get(i)==Some(&0){return Err(BAD.into());}
                skip(d,&mut i,ctx)?;
                seen=true;
            }
            _=>return Err(BAD.into()),
        }
    }
    Err(BAD.into())
}
pub(super) fn bmp(d:&[u8])->Result<ImageInfo>{
    if d.len()<54||le32(d,2)?as usize!=d.len()||le32(d,10)?!=54||le32(d,14)?!=40||
        le16(d,26)?!=1||le32(d,30)?!=0{return Err(BAD.into());}
    let bits=le16(d,28)?;
    let w=le32(d,18)?;
    let h=(le32(d,22)?as i32).unsigned_abs();
    let info=ImageInfo::new(BMP,[w,h])?;
    if !matches!(bits,24|32)||54+(w*bits).div_ceil(32)*4*h!=d.len()as u32{return Err(BAD.into());}
    Ok(info)
}
