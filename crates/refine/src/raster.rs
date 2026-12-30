//! Static image envelopes only. Probe dimensions, bound work, retain the
//! encoded pixels, and discard optional text, location and profile data.
//! A successful probe never substitutes for a checked decode by the caller.
use super::*;
use guards::Work;

mod jpeg;
mod other;
const PNG:&str="image/png";
const JPEG:&str="image/jpeg";
const WEBP:&str="image/webp";
const GIF:&str="image/gif";
const BMP:&str="image/bmp";
const BAD:&str=INVALID_IMAGE;

#[derive(Clone,Copy,Debug,PartialEq,Eq)]
pub struct ImageInfo{
    pub size:[u32;2],
    pub mime:&'static str,
}
impl ImageInfo{
    fn new(mime:&'static str,size:[u32;2])->Result<Self>{
        Ok(Self{mime,size:guards::dimension(size)?})
    }
    pub(crate) fn crop(self,area:Area)->Result<()>{
        if self.mime!=PNG||self.size!=[area[2]as u32,area[3]as u32]{
            return Err("精修链接底片和覆盖必须是与裁片尺寸相同的 PNG".into());
        }
        Ok(())
    }
}

fn slice<const N:usize>(data:&[u8],at:usize)->Result<[u8;N]>{
    data.get(at..at+N).and_then(|s|s.try_into().ok()).ok_or_else(||BAD.into())
}
fn le16(data:&[u8],i:usize)->Result<u32>{Ok(u16::from_le_bytes(slice(data,i)?)as u32)}
fn le32(data:&[u8],i:usize)->Result<u32>{Ok(u32::from_le_bytes(slice(data,i)?))}
fn be16(data:&[u8],i:usize)->Result<u32>{Ok(u16::from_be_bytes(slice(data,i)?)as u32)}
fn be32(data:&[u8],i:usize)->Result<u32>{Ok(u32::from_be_bytes(slice(data,i)?))}

#[derive(Default)]
struct Strips{
    spans:Vec<(usize,usize)>,
    orientation:Option<u16>,
    webp:bool,
}
impl Strips{
    fn remove(&mut self,from:usize,to:usize){
        if let Some((_,last))=self.spans.last_mut()&&*last==from{*last=to;}
        else{self.spans.push((from,to));}
    }
    fn render(&self,src:&Bytes,w:&mut Work<'_>)->Result<Bytes>{
        if self.spans.is_empty()&&!self.webp&&self.orientation.is_none(){return Ok(src.clone());}
        let mut len=src.len();
        for &(a,z) in &self.spans{len=len.checked_sub(z-a).ok_or(BAD)?;}
        if self.orientation.is_some(){len+=36;}
        if len>MAX_IMAGE{return Err(BAD.into());}
        w.claim(len*2)?;
        let mut result=Vec::new();
        result.try_reserve_exact(len).map_err(|_|BUDGET)?;
        let mut cursor=0;
        if let Some(value)=self.orientation{
            result.extend_from_slice(&src[..2]);cursor=2;
            result.extend_from_slice(&jpeg::orientation_tag(value));
        }
        for (a,z) in self.spans.iter().copied().chain([(src.len(),src.len())]){
            for piece in src.get(cursor..a).ok_or(BAD)?.chunks(256<<10){
                w.ctx.checkpoint()?;
                result.extend_from_slice(piece);
            }
            cursor=z;
        }
        if self.webp{
            result[4..8].copy_from_slice(&((len-8)as u32).to_le_bytes());
            if result.get(12..16)==Some(&b"VP8X"[..]){result[20]&=0x10;}
        }
        w.warn(MEDIA);
        Ok(result.into())
    }
}
fn png(data:&[u8],plan:&mut Strips,ctx:&Context)->Result<ImageInfo>{
    let mut i=8;
    let mut size=[0;2];
    let (mut pixels,mut palette,mut color)=(false,false,0);
    for _ in 0..32768{
        let n=be32(data,i)?as usize;
        if n>data.len(){return Err(BAD.into());}
        let tag=slice::<4>(data,i+4)?;
        let end=i.checked_add(12+n).filter(|e|*e<=data.len()).ok_or(BAD)?;
        if !tag.iter().all(u8::is_ascii_alphabetic){return Err(BAD.into());}
        let mut crc=crc32fast::Hasher::new();
        for part in data[i+4..end-4].chunks(256<<10){ctx.checkpoint()?;crc.update(part);}
        if crc.finalize()!=be32(data,end-4)?{return Err("精修图片的 PNG 校验失败".into());}
        if i==8 && &tag!=b"IHDR"{return Err(BAD.into());}
        let raw=&data[i+8..end-4];
        match &tag{
            b"IHDR" if i==8&&n==13=>{
                size=[be32(raw,0)?,be32(raw,4)?];
                color=raw[9];
                let depth=raw[8];
                if !matches!((color,depth),(0,1|2|4|8|16)|(3,1|2|4|8)|(2|4|6,8|16))||
                    raw[10]!=0||raw[11]!=0||raw[12]>1{return Err(BAD.into());}
            }
            b"PLTE" if !palette&&!pixels&&(3..=768).contains(&n)&&n%3==0=>palette=true,
            b"IDAT"=>pixels|=n!=0,
            b"IEND" if n==0&&end==data.len()&&pixels&&(color!=3||palette)=>return ImageInfo::new(PNG,size),
            b"tRNS" if !pixels&&n<=256=>{},
            b"sRGB" if n==1=>{},
            b"gAMA" if n==4=>{},
            b"cHRM" if n==32=>{},
            b"acTL"|b"fcTL"|b"fdAT"=>return Err(BAD.into()),
            _ if tag[0].is_ascii_lowercase()=>plan.remove(i,end),
            _=>return Err(BAD.into()),
        }
        i=end;
    }
    Err(BAD.into())
}
fn inspect(data:&[u8],ctx:&Context)->Result<(ImageInfo,Strips)>{
    ctx.checkpoint()?;
    if !(12..=MAX_IMAGE).contains(&data.len()){return Err(BAD.into());}
    let mut plan=Strips::default();
    let info=match data{
        d if d.starts_with(b"\x89PNG\r\n\x1a\n")=>png(data,&mut plan,ctx)?,
        d if d.starts_with(b"\xff\xd8")=>jpeg::inspect(data,&mut plan,ctx)?,
        d if d.starts_with(b"RIFF") && &d[8..12]==b"WEBP"=>other::webp(data,&mut plan,ctx)?,
        d if d.starts_with(b"GIF87a")||d.starts_with(b"GIF89a")=>other::gif(data,&mut plan,ctx)?,
        d if d.starts_with(b"BM")=>other::bmp(data)?,
        _=>return Err(BAD.into()),
    };
    Ok((info,plan))
}
pub fn image_info(data:&[u8])->Result<ImageInfo>{
    image_info_with_context(data,&Context::standalone())
}
pub fn image_info_with_context(data:&[u8],ctx:&Context)->Result<ImageInfo>{
    inspect(data,ctx).map(|q|q.0)
}
pub(super) fn clean(data:&Bytes,w:&mut Work<'_>)->Result<(ImageInfo,Bytes)>{
    let (info,parts)=inspect(data,w.ctx)?;
    Ok((info,parts.render(data,w)?))
}
