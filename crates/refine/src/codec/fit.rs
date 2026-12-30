//! Local NovelAI.FitResolution projects. Every picture is embedded in
//! the file. Nothing in this module resolves a path or contacts a server.
use super::*;

mod media;
mod read;
mod write;
#[cfg(test)]mod tests;

pub use read::read;
pub use write::write;
pub const MAX_JSON:usize=if cfg!(target_os="android"){64<<20}else{192<<20};
const MAX_PIXELS:u64=if cfg!(target_os="android"){268_435_456}else{1_073_741_824};
const FORMAT:&str="NovelAI.FitResolution";
const EMBED:&str="精修工程只接受内嵌的静态图片，请勿使用外部地址或文件路径";
const DIMENSIONS:&str="精修底图、目标尺寸和缩放倍率不一致";
const CONTENT:&str="精修工作台 JSON 的字段或版本无效，请选择版本 1 至 4 的工程文件";
const OVERSIZE:&str="精修工程图片或 JSON 过大，请减少候选或缩小底图";
const DUPLICATE:&str="已合并同一精修框中图片相同的候选";
const CHANGED:&str="已重新计算与精修框位置不一致的可见范围或发送范围";

/// Clean and fully decode a single local image for import, retaining its
/// original encoding and bit depth. The caller owns the input byte slice.
pub fn image(data:&[u8],budget:usize,ctx:&Context)->Result<(Bytes,ImageInfo)>{
    let mut w=Work::new(budget,ctx)?;
    if data.len()>MAX_IMAGE{return Err(OVERSIZE.into());}
    w.claim(data.len())?;
    let (info,safe)=raster::clean(&Arc::from(data),&mut w)?;
    media::check(&safe,info,w.left,ctx)?;
    Ok((safe,info))
}

/// Maximum 1 MP on a 64 px grid. Prefer area within the allowable
/// log-aspect error, then the smallest distortion and narrowest width.
pub fn submit_size([width,height]:[u32;2])->[u32;2]{
    if width==0||height==0{return [64,64];}
    let ratio=width as f64/height as f64;
    let options=|| (1..=256u32).flat_map(|x|{
        let y=x as f64/ratio;
        (y.floor()as u32..=y.ceil()as u32).filter(move |n|*n>0&&*n<=256/x)
            .map(move |n|{
                let error=(x as f64/(n as f64*ratio)).ln().abs();
                (x*n,error,[x*64,n*64])
            })
    });
    let least=options().map(|(_,error,_)|error).fold(f64::INFINITY,f64::min);
    options().filter(|(_,e,_)|*e<=least+0.03)
        .max_by(|a,b|a.0.cmp(&b.0).then_with(||b.1.total_cmp(&a.1)).then_with(||b.2[0].cmp(&a.2[0])))
        .map_or([64,64],|v|v.2)
}

pub fn crop_bounds(frame:&Frame,canvas:[u32;2])->Result<Area>{
    expanded(frame.area,frame.overlap,canvas)
}
fn expanded(area:Area,pad:i32,canvas:[u32;2])->Result<Area>{
    let [x,y,w,h]=bounds(area,dimension(canvas)?)?;
    if !(0..=16384).contains(&pad){return Err(SIZE.into());}
    let a=(x-pad).max(0);let b=(y-pad).max(0);
    Ok([a,b,(x+w+pad).min(canvas[0]as i32)-a,(y+h+pad).min(canvas[1]as i32)-b])
}
fn relative([x,y,w,h]:Area,[width,height]:[u32;2])->Value{
    let (dw,dh)=(f64::from(width),f64::from(height));
    json!({"x":x as f64/dw,"y":y as f64/dh,"width":w as f64/dw,"height":h as f64/dh})
}
fn present(v:&Value)->bool{!v.is_null()&&v!=""}
fn scaled(size:[u32;2],scale:f64)->[u32;2]{size.map(|n|(f64::from(n)*scale).round()as u32)}
fn scale_range([w,h]:[u32;2],[x,y]:[u32;2])->(f64,f64){
    let ratios=|r:f64|[(x as f64+r)/w as f64,(y as f64+r)/h as f64];
    let [a,b]=ratios(-0.5);let [c,d]=ratios(0.5);
    (a.max(b),c.min(d))
}
fn proportions(native:[u32;2],matte:[u32;2])->Result<()>{
    let (low,high)=scale_range(native,matte);
    if low>=high{return Err("抠图蒙版比例与底图不一致".into());}
    Ok(())
}
fn normal(raw:&mut Value,key:&str,default:Value){
    if raw[key].is_null(){raw[key]=default;}
}
