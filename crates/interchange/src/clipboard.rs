//! Packed clipboard bytes only. No platform handles, text, files, paths or
//! external colour profiles are resolved here. Run on a bounded worker after
//! closing the OS clipboard. The caller accounts for the borrowed input.
use super::{bitmap,err,safe_size,Context,Depth,Layer,Result,Tiles};
use std::io::{self,Cursor,Write};

#[cfg(test)]
mod tests;

const BAD:&str="剪贴板位图内容损坏或格式不支持，请复制 PNG 或另存后置入";
const LIMIT:&str="剪贴板图像超出本次内存额度，请缩小范围或使用置入图片";
/// Reject a larger OS memory object before copying it, even if mostly padding.
pub const MAX_BYTES:usize=256<<20;
const MAX_PIXELS:u64=128<<20;
const SRGB:u32=0x73524742;
const LINKED:u32=0x4c494e4b;
const EMBEDDED:u32=0x4d424544;

#[derive(Clone,Copy,Debug,PartialEq,Eq)]
pub enum Format{
    /// Registered format "PNG". Preferred for straight alpha and 16-bit RGB.
    Png,
    /// CF_DIBV5. Packed BITMAPV5HEADER and pixels, no BITMAPFILEHEADER.
    DibV5,
    /// CF_DIB. Writes a 24-bit opaque fallback for older readers.
    Dib,
}

#[derive(Clone)]
pub struct Bitmap{
    pub size:[u32;2],
    pub depth:Depth,
    pub pixels:Tiles,
    pub warnings:Vec<String>,
}

fn check(size:[u32;2],budget:usize)->Result<()>{
    safe_size(size)?;
    if budget<2<<20||u64::from(size[0])*u64::from(size[1])>MAX_PIXELS{
        return Err(LIMIT.into());
    }
    Ok(())
}
fn word(bytes:&[u8],i:usize)->Result<u16>{
    Ok(u16::from_le_bytes(bytes.get(i..i+2).ok_or(BAD)?.try_into().map_err(|_|BAD)?))
}
fn long(bytes:&[u8],i:usize)->Result<u32>{
    Ok(u32::from_le_bytes(bytes.get(i..i+4).ok_or(BAD)?.try_into().map_err(|_|BAD)?))
}

/// Decode one explicitly identified image. No guessing other file formats
/// from the bytes of an untrusted clipboard entry.
pub fn decode(format:Format,data:&[u8],budget:usize,ctx:&Context)->Result<Bitmap>{
    ctx.checkpoint()?;
    if data.len()>MAX_BYTES{return Err(LIMIT.into());}
    if format!=Format::Png{return read_dib(format,data,budget,ctx);}
    if !data.starts_with(b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR")||data.len()<33{return Err(BAD.into());}
    let size=[long(data,16)?.swap_bytes(),long(data,20)?.swap_bytes()];
    check(size,budget)?;
    let mut layer=Layer::empty(1,"粘贴内容");
    let mut free=budget-(64<<10);
    let info=bitmap::decode(Cursor::new(data),&mut layer,[0,0],None,&mut free,ctx,false)?;
    let mut warnings=vec![];
    if info.animated{warnings.push("已从剪贴板取出静态画面，未导入动画时间轴。".into());}
    if let Some(message)=info.profile_note{warnings.push(message.into());}
    else if info.icc.is_some(){warnings.push("已保留源图像通道值，粘贴不会更改工程的工作空间。".into());}
    Ok(Bitmap{size:info.size,depth:info.depth,pixels:layer.pixels,warnings})
}

#[derive(Clone,Copy,Default)]
struct Channel{shift:u32,max:u32}
impl Channel{
    fn unpack(self,value:u32,wide:bool)->u16{
        if self.max==0{return u16::MAX;}
        let v=u64::from((value>>self.shift)&self.max);
        let n=u64::from(self.max);
        if wide{((v*65535+n/2)/n) as u16}
        else{((v*255+n/2)/n) as u16*257}
    }
}
fn channels(bits:usize,masks:[u32;4])->Result<([Channel;4],bool)>{
    let mut out=[Channel::default();4];
    let mut used=0;
    let mut wide=false;
    for (i,m) in masks.into_iter().enumerate(){
        if i==3&&m==0{continue;}
        if m==0||used&m!=0||u64::from(m)>=(1u64<<bits){return Err(BAD.into());}
        let shift=m.trailing_zeros();
        let max=m>>shift;
        if max>65535||!max.wrapping_add(1).is_power_of_two(){return Err(BAD.into());}
        wide|=max>255;
        used|=m;
        out[i]=Channel{shift,max};
    }
    Ok((out,wide))
}
fn stride(width:u32,bits:usize)->usize{
    // safe_size has bounded the width and bits is always at most 32.
    (width as usize*bits).div_ceil(32)*4
}

fn read_dib(format:Format,data:&[u8],budget:usize,ctx:&Context)->Result<Bitmap>{
    let header=long(data,0)? as usize;
    if !matches!(header,40|52|56|108|124)||header>data.len()
        ||(format==Format::DibV5&&header!=124)||word(data,12)?!=1{
        return Err(BAD.into());
    }
    let width=long(data,4)?;
    let height=long(data,8)? as i32;
    let size=[width,height.unsigned_abs()];
    check(size,budget)?;
    let bits=word(data,14)? as usize;
    if !matches!(bits,1|4|8|16|24|32){return Err(BAD.into());}
    let compression=long(data,16)?;
    let mut start=header;
    let mut masks=if bits==16{[0x7c00,0x03e0,0x001f,0]}else{[0xff0000,0xff00,0xff,0]};
    match compression{
        0=>{
            // BI_RGB stores BGRX. In particular a zero spare byte on every
            // pixel is not an all-transparent image. A declared V4/V5 alpha
            // mask is meaningful for producers that set it even on BI_RGB.
            if header>=56&&matches!(bits,16|32)&&long(data,52)?!=0{
                masks[3]=long(data,52)?;
                if long(data,40)?!=0{masks[..3].copy_from_slice(&[long(data,40)?,long(data,44)?,long(data,48)?]);}
            }
        }
        3|6 if matches!(bits,16|32)=>{
            if header==40{start+=if compression==6{16}else{12};}
            masks=[long(data,40)?,long(data,44)?,long(data,48)?,if start>=56{long(data,52)?}else{0}];
            if compression==6&&masks[3]==0{return Err(BAD.into());}
        }
        _=>return Err(BAD.into()),
    }
    let (mask,wide)=channels(if bits<16{24}else{bits},masks)?;
    let used=long(data,32)? as usize;
    let entries=if bits<=8{
        if used>1<<bits{return Err(BAD.into());}
        if used==0{1<<bits}else{used}
    }else{
        if used>65536{return Err(BAD.into());}
        used
    };
    let colors=data.get(start..start+entries*4).ok_or(BAD)?;
    start+=colors.len();
    let pitch=stride(width,bits);
    let length=pitch.checked_mul(size[1] as usize).ok_or(LIMIT)?;
    let end=start.checked_add(length).ok_or(LIMIT)?;
    let declared=long(data,20)? as usize;
    if end>data.len()||(declared!=0&&(declared<length||declared>data.len()-start)){
        return Err(BAD.into());
    }

    let mut warnings=vec![];
    if header>=108{
        let space=long(data,56)?;
        if space==LINKED{
            return Err("不读取剪贴板中的外部颜色配置路径，请选择 PNG".into());
        }
        if header==124{
            let at=long(data,112)? as usize;
            let len=long(data,116)? as usize;
            if space==EMBEDDED{
                // In a packed DIB, embedded data follows the pixel array.
                if at<end||len==0||at>data.len()||len>data.len()-at{return Err(BAD.into());}
                warnings.push("位图内含颜色配置，粘贴仅保留通道值。".into());
            }else if at!=0||len!=0{return Err(BAD.into());}
        }else if space==EMBEDDED{return Err(BAD.into());}
    }

    let mut free=budget-(64<<10);
    let mut layer=Layer::empty(1,"粘贴内容");
    for y in 0..size[1]{
        if y%8==0{ctx.checkpoint()?;}
        let i=if height<0{y}else{size[1]-1-y};
        let at=start+i as usize*pitch;
        let row=&data[at..at+pitch];
        let mut invalid=false;
        bitmap::row(&mut layer,width,[0,y as i32],size,&mut free,|x|{
            if bits<=8{
                let bit=x*bits;
                let index=(usize::from(row[bit/8])>>(8-bits-bit%8))&((1<<bits)-1);
                if index>=entries{invalid=true;return [0;4];}
                let p=&colors[index*4..];
                return [u16::from(p[2])*257,u16::from(p[1])*257,u16::from(p[0])*257,65535];
            }
            let p=&row[x*(bits/8)..];
            if bits==24{return [u16::from(p[2])*257,u16::from(p[1])*257,u16::from(p[0])*257,65535];}
            let value=if bits==16{u32::from(u16::from_le_bytes([p[0],p[1]]))}
                else{u32::from_le_bytes([p[0],p[1],p[2],p[3]])};
            mask.map(|ch|ch.unpack(value,wide))
        })?;
        if invalid{return Err(BAD.into());}
    }
    Ok(Bitmap{size,depth:if wide{Depth::Sixteen}else{Depth::Eight},pixels:layer.pixels,warnings})
}

fn byte(v:u16)->u8{((u32::from(v)+128)/257) as u8}
fn white(v:u16,a:u16)->u8{
    let alpha=u32::from(a);
    byte(((u32::from(v)*alpha+65535*(65535-alpha)+32767)/65535) as u16)
}
fn put(bytes:&mut [u8],i:usize,value:u32){bytes[i..i+4].copy_from_slice(&value.to_le_bytes());}

fn write_dib(format:Format,[w,h]:[u32;2],pixels:&Tiles,budget:usize,ctx:&Context)->Result<Vec<u8>>{
    let alpha=format==Format::DibV5;
    let bits=if alpha{32}else{24};
    let header=if alpha{124}else{40};
    let pitch=stride(w,bits);
    let bytes=pitch.checked_mul(h as usize).ok_or(LIMIT)?;
    let size=bytes.checked_add(header).ok_or(LIMIT)?;
    if size>budget.min(MAX_BYTES){return Err(LIMIT.into());}
    let mut data=Vec::new();
    data.try_reserve_exact(size).map_err(|_|LIMIT)?;
    data.resize(header,0);
    put(&mut data,0,header as u32);
    put(&mut data,4,w);
    put(&mut data,8,h);
    data[12]=1;
    data[14]=bits as u8;
    put(&mut data,20,bytes as u32);
    if alpha{
        put(&mut data,16,3);
        for (offset,value) in [(40,0xff0000),(44,0xff00),(48,0xff),(52,0xff000000),(56,SRGB),(108,4)]{
            put(&mut data,offset,value);
        }
    }
    for y in (0..h).rev(){
        if y%8==0{ctx.checkpoint()?;}
        let end=data.len()+pitch;
        let mut x=0;
        while x<w{
            let part=pixels.row(x,y,w);
            for &[r,g,b,a] in part{
                if alpha{data.extend_from_slice(&[byte(b),byte(g),byte(r),byte(a)]);}
                else{data.extend_from_slice(&[white(b,a),white(g,a),white(r,a)]);}
            }
            x+=part.len() as u32;
        }
        data.resize(end,0);
    }
    Ok(data)
}

struct Sink{data:Vec<u8>,cap:usize}
impl Write for Sink{
    fn write(&mut self,bytes:&[u8])->io::Result<usize>{
        let n=bytes.len();
        let end=self.data.len().checked_add(n).filter(|&v|v<=self.cap)
            .ok_or_else(||io::Error::other(LIMIT))?;
        if end>self.data.capacity(){
            let target=end.max(self.data.capacity().saturating_mul(2)).max(4096).min(self.cap);
            self.data.try_reserve_exact(target-self.data.len()).map_err(|_|io::Error::other(LIMIT))?;
        }
        self.data.extend_from_slice(bytes);
        Ok(n)
    }
    fn flush(&mut self)->io::Result<()>{Ok(())}
}

fn write_png([w,h]:[u32;2],depth:Depth,pixels:&Tiles,budget:usize,ctx:&Context)->Result<Vec<u8>>{
    let wide=depth==Depth::Sixteen;
    let cap=budget.checked_sub((1<<20)+w as usize*64).ok_or(LIMIT)?.min(MAX_BYTES);
    let mut out=Sink{data:vec![],cap};
    let mut encoder=png::Encoder::new(&mut out,w,h);
    encoder.set_color(png::ColorType::Rgba);
    encoder.set_depth(if wide{png::BitDepth::Sixteen}else{png::BitDepth::Eight});
    let mut writer=encoder.write_header().map_err(err)?;
    let mut stream=writer.stream_writer().map_err(err)?;
    let mut row=Vec::with_capacity(w as usize*8);
    for y in 0..h{
        if y%8==0{ctx.checkpoint()?;}
        row.clear();
        let mut x=0;
        while x<w{
            let part=pixels.row(x,y,w);
            for &p in part{
                if wide{for v in p{row.extend_from_slice(&v.to_be_bytes());}}
                else{row.extend_from_slice(&p.map(byte));}
            }
            x+=part.len() as u32;
        }
        stream.write_all(&row).map_err(err)?;
    }
    stream.finish().map_err(err)?;
    writer.finish().map_err(err)?;
    Ok(out.data)
}

/// Export only the selected pixels. The PNG contains no project attachments,
/// local properties or file paths. Use CF_DIB last because it needs a matte.
pub fn encode(format:Format,size:[u32;2],depth:Depth,pixels:&Tiles,budget:usize,ctx:&Context)->Result<Vec<u8>>{
    ctx.checkpoint()?;
    check(size,budget)?;
    match format{
        Format::Png=>write_png(size,depth,pixels,budget,ctx),
        Format::DibV5|Format::Dib=>write_dib(format,size,pixels,budget,ctx)
    }
}
