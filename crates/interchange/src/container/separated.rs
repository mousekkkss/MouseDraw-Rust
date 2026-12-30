//! CMYK(A) is not RGBA. Read all four ink samples independently from the
//! transparency channel and convert one line at a time. The source profile
//! belongs to the input, never to the resulting RGB working space.
use super::*;
use moxcms::{ColorProfile,Layout,RenderingIntent,Transform16BitExecutor,TransformOptions};
use std::sync::Arc;
use tiff::decoder::{ChunkType,Decoder,DecodingResult,Limits};

#[cfg(test)]
mod tests;
const UNSUPPORTED:&str="分色 TIFF 需要 8 位或 16 位 CMYK，可另带一个明确的透明通道。请保留原件。";
const PRINT:&str="分色 TIFF 已按内嵌 CMYK 配置转换为 sRGB。透明通道单独保留。";
const ESTIMATE:&str="分色 TIFF 缺少可用的 CMYK 配置，当前 RGB 为估算颜色。请保留原件，勿直接用于印刷。";
const LOW:&str="当前预算不足以安全使用 CMYK 配置。RGB 为估算颜色，请保留原件并提高内存额度后重开。";
const LARGE:&str="分色 TIFF 的 ICC 超过 8 MiB 或标签类型异常。RGB 为估算颜色，请保留原件。";

#[derive(Clone,Copy)]
pub(super) struct Plan{
    model:u32,
    channels:u32,
    alpha:u32,
    inks:u32,
    ink_set:u32,
    orientation:u32,
    layout:u32,
    compression:u32,
    index_bytes:usize,
    pub(super) profile:Option<(u64,usize)>,
}
impl Default for Plan{
    fn default()->Self{
        Self{model:0,channels:0,alpha:0,inks:4,ink_set:1,orientation:1,layout:1,compression:1,index_bytes:0,profile:None}
    }
}
impl Plan{
    pub(super) fn active(&self)->bool{self.model==5}
    pub(super) fn raster(&self)->bool{
        self.model<=3&&matches!(self.compression,1|5|8|32773|32946)
    }
    pub(super) fn note(&mut self,id:u16,value:Option<u32>,count:u32,budget:usize)->Result<()>{
        let v=value.unwrap_or(u32::MAX);
        match id{
            259=>self.compression=v,
            262=>self.model=v,
            274=>self.orientation=v,
            277=>self.channels=v,
            284=>self.layout=v,
            332=>self.ink_set=v,
            334=>self.inks=v,
            338=>self.alpha=v,
            273|279|324|325=>{
                // Guard table expansion before Decoder::new reads these tags.
                if count>1_048_576{return Err(LIMIT.into());}
                self.index_bytes=self.index_bytes.saturating_add(count as usize*16);
                if self.index_bytes>budget/2{return Err(LIMIT.into());}
            }
            _=>{}
        }
        if matches!(id,258|277|338|339)&&count>64{return Err(TIFF.into());}
        Ok(())
    }
    fn validate(self)->Result<()>{
        if self.inks!=4||self.ink_set!=1||!(1..=8).contains(&self.orientation)
            ||!matches!(self.layout,1|2)||!matches!((self.channels,self.alpha),(4,0)|(5,1|2)){
            return Err(UNSUPPORTED.into());
        }
        Ok(())
    }
}

type Transform=Arc<Transform16BitExecutor>;
fn convert(data:&Arc<[u8]>)->Option<Transform>{
    use mousedraw_filters::icc::{Kind,Profile};
    if data.get(16..20)!=Some(b"CMYK")||Profile::import(data.clone(),"").ok()?.kind!=Kind::Print{
        return None;
    }
    let source=ColorProfile::new_from_slice(data).ok()?;
    let options=TransformOptions{
        rendering_intent:RenderingIntent::RelativeColorimetric,
        prefer_fixed_point:false,allow_use_cicp_transfer:false,..Default::default()
    };
    source.create_transform_16bit(Layout::Rgba,&ColorProfile::new_srgb(),Layout::Rgb,options).ok()
}
struct InkProfile{
    bytes:Option<Arc<[u8]>>,
    transform:Option<Transform>,
    notice:&'static str,
    scratch:usize,
}
fn profile(source:&mut (impl Read+Seek),page:Page,free:&mut usize,ctx:&Context)->Result<InkProfile>{
    let mut result=InkProfile{bytes:None,transform:None,notice:if page.skip_icc{LARGE}else{ESTIMATE},scratch:0};
    let Some((at,len))=page.inks.profile else{return Ok(result);};
    if len==0{return Ok(result);}
    if len>PROFILE{return Err(TIFF.into());}
    if len*2>*free{result.notice=LOW;return Ok(result);}
    source.seek(SeekFrom::Start(at)).map_err(err)?;
    let mut raw=vec![0;len];
    for part in raw.chunks_mut(64<<10){ctx.checkpoint()?;source.read_exact(part).map_err(err)?;}
    let bytes:Arc<[u8]>=raw.into();
    *free-=len;
    let work=(4<<20)+len*16;
    if work>*free/2{
        result.notice=LOW;
    }else if let Some(transform)=convert(&bytes){
        result.transform=Some(transform);
        result.notice=PRINT;
        result.scratch=work;
        *free-=work;
    }
    result.bytes=Some(bytes);
    Ok(result)
}

enum Samples{
    Bytes(Vec<u8>),
    Words(Vec<u16>),
}
impl Samples{
    fn value(&self,at:usize)->u16{
        match self{Self::Bytes(v)=>u16::from(v[at])*257,Self::Words(v)=>v[at]}
    }
}

struct Block{
    data:Vec<Samples>,
    planes:usize,
    channels:usize,
    associated:bool,
    wide:bool,
}
impl Block{
    fn value(&self,p:usize,channel:usize)->u16{
        if self.planes==1{self.data[0].value(p*self.channels+channel)}
        else{self.data[channel].value(p)}
    }
    fn alpha(&self,p:usize)->u16{
        if self.channels==5{self.value(p,4)}else{65535}
    }
    fn inks(&self,p:usize)->[u16;4]{
        let a=self.alpha(p);
        std::array::from_fn(|c|{
            let sample=self.value(p,c);
            if self.associated&&a!=0&&a!=65535{
                ((u32::from(sample)*65535+u32::from(a)/2)/u32::from(a)).min(65535) as u16
            }else{sample}
        })
    }
}

struct LayoutInfo{
    size:[u32;2],
    orientation:u32,
    offset:[u32;2],
    extent:[u32;2],
}
fn place(
    layer:&mut Layer,block:&Block,region:LayoutInfo,colors:&InkProfile,
    free:&mut usize,ctx:&Context,
)->Result<()>{
    let LayoutInfo{size,orientation,offset:[x,y],extent:[w,h]}=region;
    let transpose=orientation>=5;
    let reverse_x=matches!(orientation,2|3|6|7);
    let reverse_y=matches!(orientation,3|4|7|8);
    let [left,top,width,height]=if transpose{[y,x,h,w]}else{[x,y,w,h]};
    let at=if reverse_x{size[0]-left-width}else{left};
    let mut input=vec![0u16;width as usize*4];
    let mut output=vec![0u16;width as usize*3];
    for row in 0..height{
        if row%8==0{ctx.checkpoint()?;}
        let position=|i:usize|{
            let col=if reverse_x{width as usize-1-i}else{i};
            if transpose{col*w as usize+row as usize}else{row as usize*w as usize+col}
        };
        for (i,ink) in input.chunks_exact_mut(4).enumerate(){
            ink.copy_from_slice(&block.inks(position(i)));
        }
        if let Some(transform)=&colors.transform{
            transform.transform(&input,&mut output).map_err(|_|"分色 TIFF 颜色转换失败，请保留原件")?;
        }else{
            for (ink,rgb) in input.chunks_exact(4).zip(output.chunks_exact_mut(3)){
                for (dst,&v) in rgb.iter_mut().zip(ink){
                    *dst=mousedraw_canvas::mul(!v,!ink[3]);
                }
            }
        }
        let target=if reverse_y{size[1]-1-top-row}else{top+row};
        bitmap::row(layer,width,[at as i32,target as i32],size,free,|i|{
            let p=&output[i*3..];
            let color=[p[0],p[1],p[2],block.alpha(position(i))];
            if block.wide{color}else{color.map(|v|(((u32::from(v)+128)/257)*257)as u16)}
        })?;
    }
    Ok(())
}

pub(super) fn decode<R:std::io::BufRead+Seek>(
    mut src:R,layer:&mut Layer,page:Page,free:&mut usize,ctx:&Context
)->Result<bitmap::Stats>{
    let plan=page.inks;
    plan.validate()?;
    let tag=signature(&mut src)?;
    let dpi=bitmap::density(&mut src,tag);
    let bookkeeping=(256<<10)+plan.index_bytes;
    *free=free.checked_sub(bookkeeping).ok_or(LIMIT)?;
    let colors=profile(&mut src,page,free,ctx)?;
    src.rewind().map_err(err)?;
    let mut decoder=Decoder::new(src).map_err(err)?;
    let (w,h)=decoder.dimensions().map_err(err)?;
    safe_size([w,h])?;
    let bits=decoder.find_tag_unsigned_vec::<u32>(tiff::tags::Tag::BitsPerSample).map_err(err)?.ok_or(UNSUPPORTED)?;
    if !matches!(bits.first().copied(),Some(8|16))||bits.iter().any(|v|v!=&bits[0])
        ||(bits.len()!=1&&bits.len()!=plan.channels as usize){
        return Err(UNSUPPORTED.into());
    }
    let size=if plan.orientation>=5{[h,w]}else{[w,h]};
    let (block_w,block_h)=decoder.chunk_dimensions();
    if block_w==0||block_h==0{return Err(TIFF.into());}
    let nx=w.div_ceil(block_w);
    let ny=h.div_ceil(block_h);
    let count=nx.checked_mul(ny).ok_or(LIMIT)?;
    let planes=if plan.layout==2{plan.channels}else{1};
    let tiled=matches!(decoder.get_chunk_type(),ChunkType::Tile);
    let actual=if tiled{
        decoder.tile_count()
    }else{decoder.strip_count()}.map_err(err)?;
    if actual>1_048_576||count.checked_mul(planes)!=Some(actual){return Err(TIFF.into());}

    let max_w=(if tiled{block_w}else{block_w.min(w)}) as usize;
    let max_h=(if tiled{block_h}else{block_h.min(h)}) as usize;
    if max_w>65536||max_h>65536{return Err(LIMIT.into());}
    let scratch=max_w.checked_mul(max_h).and_then(|n|n.checked_mul(plan.channels as usize*2)).ok_or(LIMIT)?;
    let bookkeeping=bookkeeping+colors.scratch;
    let overhead=max_w.max(max_h)*16;
    // A compressed stream may exceed the final size (e.g. high entropy
    // LZW), and edge tiles include padding beyond the visible subregion.
    let encoded=if plan.compression==1{scratch.max(64<<10)}
        else{scratch.checked_mul(2).and_then(|n|n.checked_add(64<<10)).ok_or(LIMIT)?};
    let temporary=scratch.checked_add(overhead)
        .and_then(|n|n.checked_add(if plan.compression==1{0}else{encoded})).ok_or(LIMIT)?;
    *free=free.checked_sub(temporary).ok_or(LIMIT)?;
    let mut limits=Limits::default();
    limits.decoding_buffer_size=scratch;
    limits.intermediate_buffer_size=encoded;
    limits.ifd_value_size=PROFILE;
    let mut decoder=decoder.with_limits(limits);
    let wide=bits[0]==16;
    for k in 0..count{
        ctx.checkpoint()?;
        let (x,y)=((k%nx)*block_w,(k/nx)*block_h);
        let width=block_w.min(w-x);
        let height=block_h.min(h-y);
        let expected=width as usize*height as usize*(plan.channels/planes) as usize;
        let mut data=Vec::with_capacity(planes as usize);
        for plane in 0..planes{
            let part=decoder.read_chunk(k+plane*count).map_err(err)?;
            let samples=match part{
                DecodingResult::U8(v) if !wide&&v.len()==expected=>Samples::Bytes(v),
                DecodingResult::U16(v) if wide&&v.len()==expected=>Samples::Words(v),
                _=>return Err(UNSUPPORTED.into()),
            };
            data.push(samples);
        }
        let block=Block{data,planes:planes as usize,channels:plan.channels as usize,associated:plan.alpha==1,wide};
        let region=LayoutInfo{size,orientation:plan.orientation,offset:[x,y],extent:[width,height]};
        place(layer,&block,region,&colors,free,ctx)?;
    }
    *free+=bookkeeping+temporary;
    Ok(bitmap::Stats{
        size,dpi,depth:if wide{Depth::Sixteen}else{Depth::Eight},
        icc:colors.bytes,profile_note:Some(colors.notice),native:true,animated:false,
    })
}
