use super::*;
use image::{DynamicImage,ImageDecoder,ImageFormat,ImageReader,metadata::Orientation};
use std::io::BufRead;
use std::sync::Arc;

pub(super) struct Stats{
    pub size:[u32;2],
    pub depth:Depth,
    pub dpi:Option<f32>,
    pub icc:Option<Arc<[u8]>>,
    pub profile_note:Option<&'static str>,
    pub native:bool,
    pub animated:bool,
}
const LARGE:&str="ICC 超过 8 MiB 或标签类型异常，未设为工作空间。请保留原件。";
const NO_ROOM:&str="本次内存额度不足以安全载入 ICC，未设为工作空间。请保留原件。";
const OTHER:&str="源 ICC 不是可用的 RGB 工作空间。已保留解码后的通道值，请核对颜色并保留原件。";
type ProfileData=(Option<Arc<[u8]>>,Option<&'static str>);

pub(super) fn profile(raw:Option<&[u8]>,free:&mut usize,skip:bool)->ProfileData{
    use mousedraw_filters::icc::{MAX_BYTES,Profile};
    // Inspect the borrowed length and colour model before cloning or
    // parsing. A decoder may already have converted CMYK/gray samples to RGB.
    if skip{return (None,Some(LARGE));}
    let Some(bytes)=raw else{return (None,None);};
    if bytes.len()>MAX_BYTES{return (None,Some(LARGE));}
    if bytes.len()*2>*free{return (None,Some(NO_ROOM));}
    let data:Arc<[u8]>=Arc::from(bytes);
    *free-=data.len();
    let notice=if bytes.get(16..20)!=Some(b"RGB "){Some(OTHER)}
        else if bytes.len()*12+(512<<10)>*free{Some(NO_ROOM)}
        else if Profile::import(data.clone(),"").is_err(){Some(OTHER)}
        else{None};
    (Some(data),notice)
}
fn claim(free:&mut usize,bytes:usize)->Result<()>{
    *free=free.checked_sub(bytes).ok_or(LIMIT)?;
    Ok(())
}
pub(super) fn row(
    layer:&mut Layer,span:u32,at:[i32;2],size:[u32;2],free:&mut usize,
    mut color:impl FnMut(usize)->[u16;4]
)->Result<()>{
    let [x,y]=at;
    if y<0||y as u32>=size[1]{return Ok(());}
    let y=y as u32;
    let mut dx=x.max(0) as u32;
    let right=x.saturating_add(span as i32).max(0) as u32;
    let end=right.min(size[0]);
    let mut part=[[0u16;4];tiles::SIDE];
    while dx<end{
        let n=tiles::span(dx,end);
        let source=(i64::from(dx)-i64::from(x)) as usize;
        for (i,p) in part[..n].iter_mut().enumerate(){*p=color(source+i);}
        if part[..n].iter().any(|&p|p!=[0;4]){
            if layer.pixels.tile(tiles::coord(dx,y)).is_none(){claim(free,tiles::BYTES+512)?;}
            layer.pixels.row_mut(dx,y,end).copy_from_slice(&part[..n]);
        }
        dx+=n as u32;
    }
    Ok(())
}
fn png_rows<R:BufRead+Seek>(
    source:&mut R,l:&mut Layer,at:[i32;2],canvas:Option<[u32;2]>,free:&mut usize,ctx:&Context,animated:&mut bool
)->Result<Option<Stats>>{
    let reserve=(*free/3).min(12<<20);
    let mut limits=png::Limits::default();
    limits.bytes=reserve;
    let mut d=png::Decoder::new_with_limits(source,limits);
    d.set_ignore_text_chunk(true);
    d.set_transformations(png::Transformations::EXPAND);
    let info=d.read_header_info().map_err(err)?;
    let size=[info.width,info.height];
    safe_size(size)?;
    let mut reader=d.read_info().map_err(err)?;
    let info=reader.info();
    let orientation=info.exif_metadata.as_deref().and_then(Orientation::from_exif_chunk);
    *animated=info.animation_control.is_some();
    if info.interlaced||*animated||!matches!(orientation,None|Some(Orientation::NoTransforms)){
        return Ok(None);
    }
    claim(free,reserve)?;
    let dpi=info.pixel_dims.filter(|p|p.unit==png::Unit::Meter&&p.xppu>0).map(|p|p.xppu as f32*0.0254);
    let (icc,profile_note)=profile(info.icc_profile.as_deref(),free,false);
    let (format,depth)=reader.output_color_type();
    let components:usize=match format{
        png::ColorType::Grayscale=>1,png::ColorType::GrayscaleAlpha=>2,
        png::ColorType::Rgb=>3,png::ColorType::Rgba=>4,_=>return Err(BAD.into()),
    };
    let wide=depth==png::BitDepth::Sixteen;
    let stride=components*if wide{2}else{1};
    let [w,h]=size;
    for y in 0..h{
        if y%16==0{ctx.checkpoint()?;}
        let scan=reader.next_row().map_err(err)?.ok_or(BAD)?;
        let samples=scan.data();
        if samples.len()!=w as usize*stride{return Err(BAD.into());}
        row(l,w,[at[0],at[1].saturating_add(y as i32)],canvas.unwrap_or(size),free,|x|{
            let v=|k:usize|{
                let n=x*stride;
                if wide{u16::from_be_bytes([samples[n+k*2],samples[n+k*2+1]])}
                else{u16::from(samples[n+k])*257}
            };
            let alpha=if components.is_multiple_of(2){v(components-1)}else{65535};
            if components<3{[v(0),v(0),v(0),alpha]}else{[v(0),v(1),v(2),alpha]}
        })?;
    }
    reader.finish().map_err(err)?;
    *free+=reserve;
    Ok(Some(Stats{size,depth:if wide{Depth::Sixteen}else{Depth::Eight},dpi,icc,profile_note,native:wide,animated:false}))
}
pub(super) fn density<R:BufRead+Seek>(src:&mut R,tag:[u8;8])->Option<f32>{
    let ppm=if tag.starts_with(&[255,216,255,224]){
        let mut bytes=[0;18];src.read_exact(&mut bytes).ok()?;
        if &bytes[6..11]!=b"JFIF\0"{return None;}
        let value=f32::from(u16::from_be_bytes([bytes[14],bytes[15]]));
        match bytes[13]{1=>value,2=>value*2.54,_=>return None}
    }else if tag.starts_with(b"II*\0")||tag.starts_with(b"MM\0*"){
        let little=tag[0]==b'I';
        let u16_at=|v:[u8;2]|if little{u16::from_le_bytes(v)}else{u16::from_be_bytes(v)};
        let u32_at=|v:[u8;4]|if little{u32::from_le_bytes(v)}else{u32::from_be_bytes(v)};
        let offset=u32_at(tag[4..8].try_into().ok()?);
        src.seek(SeekFrom::Start(offset.into())).ok()?;
        let mut count=[0;2];src.read_exact(&mut count).ok()?;
        let mut unit=2;
        let mut data=None;
        for _ in 0..u16_at(count).min(4096){
            let mut item=[0;12];src.read_exact(&mut item).ok()?;
            match u16_at(item[..2].try_into().ok()?){
                282=>data=Some(u32_at(item[8..12].try_into().ok()?)),
                296=>unit=u16_at(item[8..10].try_into().ok()?),
                _=>{}
            }
        }
        src.seek(SeekFrom::Start(data?.into())).ok()?;
        let mut rel=[0;8];src.read_exact(&mut rel).ok()?;
        let v=u32_at(rel[0..4].try_into().ok()?) as f32/u32_at(rel[4..8].try_into().ok()?) as f32;
        match unit{2=>v,3=>v*2.54,_=>return None}
    }else{return None;};
    (ppm.is_finite()&&ppm>0.).then_some(ppm)
}
pub(super) fn decode<R:BufRead+Seek>(
    mut input:R,l:&mut Layer,at:[i32;2],canvas:Option<[u32;2]>,free:&mut usize,ctx:&Context,skip_icc:bool
)->Result<Stats>{
    ctx.checkpoint()?;
    let mut animated=false;
    let tag=signature(&mut input)?;
    if tag==*b"\x89PNG\r\n\x1a\n"{
        if let Some(stats)=png_rows(&mut input,l,at,canvas,free,ctx,&mut animated)?{return Ok(stats);}
        if animated{
            let length=input.seek(SeekFrom::End(0)).map_err(err)?;
            container::inspect_animation(&mut input,length,ctx)?;
        }
    }
    let dpi=density(&mut input,tag);
    input.rewind().map_err(err)?;
    let mut reader=ImageReader::new(input).with_guessed_format().map_err(err)?;
    let Some(format)=reader.format()else{return Err(BAD.into());};
    if !matches!(format,ImageFormat::Png|ImageFormat::Jpeg|ImageFormat::Bmp|ImageFormat::WebP|ImageFormat::Tiff|ImageFormat::Gif){return Err(BAD.into());}
    let mut limits=image::Limits::default();
    limits.max_image_width=Some(mousedraw_canvas::MAX_SIDE);
    limits.max_image_height=Some(mousedraw_canvas::MAX_SIDE);
    limits.max_alloc=Some(*free as u64);
    reader.limits(limits);
    let mut d=reader.into_decoder().map_err(err)?;
    let (w,h)=d.dimensions();
    safe_size([w,h])?;
    let color=d.color_type();
    let step=color.bits_per_pixel()/u16::from(color.channel_count());
    if !matches!(step,8|16){return Err("暂不支持浮点像素，请转换为 RGB 16 位后导入".into());}
    let wide=step==16;
    let body=(u64::from(w)*u64::from(h)*if wide{8}else{4}).try_into().map_err(|_|LIMIT)?;
    if d.total_bytes().saturating_add(body as u64)>*free as u64{return Err(LIMIT.into());}
    claim(free,body)?;
    let raw=if skip_icc{None}else{d.icc_profile().map_err(err)?};
    let (icc,profile_note)=profile(raw.as_deref(),free,skip_icc);
    drop(raw);
    if d.total_bytes()>*free as u64{return Err(LIMIT.into());}
    let orientation=d.orientation().unwrap_or(Orientation::NoTransforms);
    let mut img=DynamicImage::from_decoder(d).map_err(err)?;
    ctx.checkpoint()?;
    img.apply_orientation(orientation);
    let size=[img.width(),img.height()];
    let [w,h]=size;
    let (sixteen,eight)=if wide{(img.into_rgba16().into_raw(),vec![])}else{(vec![],img.into_rgba8().into_raw())};
    let sample=|i:usize|if wide{sixteen[i]}else{u16::from(eight[i])*257};
    for y in 0..h{
        if y%16==0{ctx.checkpoint()?;}
        let i=y as usize*w as usize;
        row(l,w,[at[0],at[1].saturating_add(y as i32)],canvas.unwrap_or(size),free,
            |x|std::array::from_fn(|k|sample((i+x)*4+k)))?;
    }
    *free+=body;
    Ok(Stats{size,dpi,icc,profile_note,depth:if wide{Depth::Sixteen}else{Depth::Eight},
        native:wide||format==ImageFormat::Tiff,animated})
}
