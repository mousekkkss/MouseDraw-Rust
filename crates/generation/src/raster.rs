//! Bound all work by the requested crop. Decode only explicitly selected
//! images; no user paths or image metadata are ever included in an API call.
use super::*;
use image::{ImageEncoder,ExtendedColorType as Kind,codecs::png::{PngEncoder,CompressionType,FilterType}};
use mousedraw_canvas::{self as canvas,Blend,Color,Depth,Document,Layer,Selection,Tiles,EDGE,CLEAR,mul,rgba8};
use mousedraw_fusion::Plane;
use mousedraw_refine::{Mask,image_info};
pub use canvas::history::comps::layer_key;
mod prepare;
mod place;
mod response;
pub use prepare::{prepare,prepare_plane,snapshot,selection_bounds};
pub use place::{insert,layer_pixels,flatten};
pub use response::{response_image,verified};
pub const BLENDS:[Blend;6]=[Blend::Normal,Blend::Multiply,Blend::Screen,Blend::SoftLight,Blend::Color,Blend::Luminosity];

/// Full precision local coverage, including soft selection and original
/// alpha. This never passes to an external service except as a reduced mask
/// when explicitly requesting inpainting.
#[derive(Clone,Default)]
pub struct Input{
    pub image:Option<Bytes>,pub mask:Option<Bytes>,pub coverage:Option<Selection>,
}
impl Input{
    pub fn bytes(&self)->usize{
        self.image.as_ref().map_or(0,|v|v.len())+self.mask.as_ref().map_or(0,|v|v.len())+self.coverage.as_ref().map_or(0,Selection::bytes)
    }
    pub(crate) fn check(&self,p:&Params)->Result<()>{
        if (p.mode!=Mode::Text)!=self.image.is_some()||(p.mode==Mode::Inpaint)!=self.mask.is_some(){
            return Err("生成底图或蒙版与模式不匹配，未发送".into());
        }
        if self.bytes()>MAX_BODY.saturating_add(self.coverage.as_ref().map_or(0,Selection::bytes)){return Err(BUDGET.into());}
        for input in [&self.image,&self.mask].into_iter().flatten(){
            let info=image_info(input)?;
            if info.size!=p.size()||!matches!(info.mime,"image/png"|"image/jpeg"){
                return Err("裁片与确认的尺寸不一致，未发送".into());
            }
        }
        Ok(())
    }
}
pub fn area_size([_,_,w,h]:Area)->[u32;2]{[w.max(0)as u32,h.max(0)as u32]}
pub fn whole([w,h]:[u32;2])->Area{[0,0,w as i32,h as i32]}
fn reserve(budget:usize,bytes:usize)->Result<usize>{budget.checked_sub(bytes).ok_or_else(||BUDGET.into())}
fn buf<T:Copy>(n:usize,zero:T)->Result<Vec<T>>{
    let mut q=Vec::new();
    q.try_reserve_exact(n).map_err(|_|BUDGET)?;
    q.resize(n,zero);
    Ok(q)
}
fn pixels([w,h]:[u32;2])->Result<usize>{
    if w==0||h==0||w>65_536||h>65_536{return Err(SIZE_ERROR.into());}
    (w as usize).checked_mul(h as usize).ok_or_else(||BUDGET.into())
}
fn storage([w,h]:[u32;2])->usize{
    (w.div_ceil(EDGE)as usize).saturating_mul(h.div_ceil(EDGE)as usize).saturating_mul(canvas::tiles::BYTES+512)
}
fn step(ctx:&Context,y:u32)->Result<()>{
    if y.is_multiple_of(32){ctx.checkpoint()?;}else if ctx.cancelled(){return Err("已取消图片处理".into());}
    Ok(())
}
struct Output{data:Vec<u8>,max:usize}
impl std::io::Write for Output{
    fn write(&mut self,data:&[u8])->std::io::Result<usize>{
        let end=self.data.len().saturating_add(data.len());
        if end>self.max{return Err(std::io::Error::other(BUDGET));}
        if end>self.data.capacity(){
            let cap=self.data.capacity().saturating_mul(2).max(end).max(1024).min(self.max);
            self.data.try_reserve_exact(cap-self.data.len()).map_err(|_|std::io::Error::other(BUDGET))?;
        }
        self.data.extend_from_slice(data);Ok(data.len())
    }
    fn flush(&mut self)->std::io::Result<()>{Ok(())}
}
fn png(data:&[u8],size:[u32;2],color:Kind,room:usize,compressed:bool)->Result<Bytes>{
    if pixels(size)?.checked_mul(color.bits_per_pixel()as usize/8)!=Some(data.len()){return Err(SIZE_ERROR.into());}
    let mut out=Output{data:vec![],max:(room/2).min(MAX_BODY)};
    let comp=if compressed{CompressionType::Default}else{CompressionType::Fast};
    PngEncoder::new_with_quality(&mut out,comp,FilterType::Adaptive).write_image(data,size[0],size[1],color)
        .map_err(|_|"PNG 编码失败，可能超过内存或传输限制")?;
    Ok(out.data.into())
}
/// Strip optional metadata and normalize orientation when accepting a reference.
/// Aspect padding and V3's unpadded reference are separate encodings.
pub fn reference(data:&[u8],pad:bool,budget:usize,ctx:&Context)->Result<Bytes>{
    let info=mousedraw_refine::image_info_with_context(data,ctx)?;
    let [w,h]=info.size;
    let ratio=w as f64/h as f64;
    let [tw,th]=if pad{
        if ratio>1.25{[1536,1024]}else if ratio<0.8{[1024,1536]}else{[1472,1472]}
    }else{[w.min(1536),h.min(1536)]};
    let s=(tw as f64/w as f64).min(th as f64/h as f64);
    let a=((w as f64*s).round()as u32).clamp(1,tw);
    let b=((h as f64*s).round()as u32).clamp(1,th);
    let plane=Plane::decode(data,[0,0,a as i32,b as i32],budget,ctx)?;
    let left=reserve(budget,plane.bytes())?;
    if !pad{return plane.png(Depth::Eight,left,ctx);}
    let n=pixels([tw,th])?*3;
    let room=reserve(left,n)?;
    let mut rgb=buf(n,0u8)?;
    for y in 0..b{
        step(ctx,y)?;
        for x in 0..a{
            let at=(((y+(th-b)/2)*tw+x+(tw-a)/2)*3)as usize;
            let p=plane.pixels.pixel(x,y);
            for k in 0..3{rgb[at+k]=((u32::from(mul(p[k],p[3]))+128)/257)as u8;}
        }
    }
    png(&rgb,[tw,th],Kind::Rgb8,room,false)
}
/// Always downscale from the source and keep original bytes separate from UI caches.
pub fn thumbnail(data:&[u8],side:u32,budget:usize,ctx:&Context)->Result<([u32;2],Vec<u8>)>{
    let [w,h]=mousedraw_refine::image_info_with_context(data,ctx)?.size;
    let q=f64::from(side.clamp(1,4096).min(w.max(h)))/f64::from(w.max(h));
    let sz=[w,h].map(|n|((n as f64*q).round()as u32).max(1));
    let src=Plane::decode(data,whole(sz),budget,ctx)?;
    Ok((sz,src.rgba8(src.view(),reserve(budget,src.bytes())?,ctx)?))
}
