use super::*;
use image::{DynamicImage,ImageDecoder,ImageReader,metadata::Orientation};
use std::io::{Cursor,Write};

/// Sparse straight RGBA16. The tile origin is local to the top-left corner
/// of area. Coordinate-taking methods (including rgba8) use document pixels.
#[derive(Clone,Default)]
pub struct Plane {
    pub area:Area,
    pub pixels:Tiles,
}
impl std::fmt::Debug for Plane {
    fn fmt(&self,f:&mut std::fmt::Formatter<'_>)->std::fmt::Result {
        f.debug_struct("Plane").field("area",&self.area).field("tiles",&self.pixels.len()).finish()
    }
}

impl Plane {
    pub fn size(&self)->[u32;2]{[self.area[2] as u32,self.area[3] as u32]}
    pub fn view(&self)->View{View{area:self.area,size:self.size(),compare:None}}
    pub fn bytes(&self)->usize{self.pixels.len().saturating_mul(PAGE)}
    pub(crate) fn check(&self)->Result<[u32;2]>{
        let size=size_of_area(self.area)?;
        if !self.pixels.within(size[0].div_ceil(EDGE),size[1].div_ceil(EDGE)){
            return Err(BOUNDS.into());
        }
        Ok(size)
    }
    #[inline]
    pub fn sample(&self,x:i32,y:i32)->Color {
        let dx=x.wrapping_sub(self.area[0]) as u32;
        let dy=y.wrapping_sub(self.area[1]) as u32;
        if dx<self.area[2] as u32 && dy<self.area[3] as u32 {self.pixels.pixel(dx,dy)}else{CLEAR}
    }
    /// Missing pixels are clear, including when the input is a smaller crop.
    pub fn crop(&self,area:Area,budget:usize,ctx:&Context)->Result<Self>{
        self.check()?;
        if self.area==area{ctx.checkpoint()?;return Ok(self.clone());}
        generate(area,budget,ctx,|x,y|self.sample(x,y))
    }
    pub fn resized(&self,area:Area,budget:usize,ctx:&Context)->Result<Self>{
        let [w,h]=self.check()?;
        let [dw,dh]=size_of_area(area)?;
        if (w,h)==(dw,dh){ctx.checkpoint()?;return Ok(Self{area,pixels:self.pixels.clone()});}
        generate(area,budget,ctx,|x,y|{
            let (x0,x1,u)=filter((x-area[0])as u32,w,dw);
            let (y0,y1,v)=filter((y-area[1])as u32,h,dh);
            let line=|row|mix(self.pixels.pixel(x0,row),self.pixels.pixel(x1,row),u);
            mix(line(y0),line(y1),v)
        })
    }

    pub fn decode(data:&[u8],area:Area,budget:usize,ctx:&Context)->Result<Self>{
        let [w,h]=size_of_area(area)?;
        ctx.checkpoint()?;
        if data.len()>mousedraw_refine::MAX_IMAGE{return Err(IMAGE.into());}
        let room=left(budget,cap([w,h]))?;
        let info=mousedraw_refine::image_info_with_context(data,ctx)?;
        ctx.checkpoint()?;
        // Plain PNGs (including full 16-bit documents) require only a source
        // scanline and two filtered rows instead of a second full image.
        if info.mime=="image/png" && data.get(28)==Some(&0) {
            return stream_png(data,info.size,area,room,ctx);
        }
        let mut reader=ImageReader::new(Cursor::new(data)).with_guessed_format().map_err(|_|IMAGE)?;
        let mut limits=image::Limits::default();
        limits.max_image_width=Some(16384);
        limits.max_image_height=Some(16384);
        limits.max_alloc=Some(room as u64);
        reader.limits(limits);
        let mut decoder=reader.into_decoder().map_err(|_|IMAGE)?;
        let (a,b)=decoder.dimensions();
        let count=checked_size([a,b])?;
        let decoded=usize::try_from(decoder.total_bytes()).map_err(|_|BUDGET)?;
        // The native decoder, an optional orientation pass and conversion
        // cannot all alias their destination on every supported file format.
        let work=decoded.saturating_add(decoded.max(count.saturating_mul(8)));
        left(room,work.saturating_add(1<<20))?;
        let rotation=decoder.orientation().unwrap_or(Orientation::NoTransforms);
        let mut bitmap=DynamicImage::from_decoder(decoder).map_err(|_|IMAGE)?;
        ctx.checkpoint()?;
        bitmap.apply_orientation(rotation);
        let img=bitmap.into_rgba16();
        let (a,b)=img.dimensions();
        generate(area,budget,ctx,|x,y|{
            let (l,r,u)=filter((x-area[0])as u32,a,w);
            let (t,b,v)=filter((y-area[1])as u32,b,h);
            let line=|j|mix(img.get_pixel(l,j).0,img.get_pixel(r,j).0,u);
            mix(line(t),line(b),v)
        })
    }
    pub fn png(&self,depth:Depth,budget:usize,ctx:&Context)->Result<Bytes>{
        let [w,h]=self.check()?;
        encode([w,h],depth,budget,ctx,|x,y|self.pixels.pixel(x,y))
    }
    pub fn rgba8(&self,view:View,budget:usize,ctx:&Context)->Result<Vec<u8>>{
        ctx.checkpoint()?;
        self.check()?;
        let n=view.validate()?;
        left(budget,n*4)?;
        let mut rgba=buffer(n*4,0u8)?;
        let [w,h]=view.size;
        for y in 0..h{
            tick(ctx,y)?;
            let sy=view.coord(1,y);
            for x in 0..w{
                let offset=((y*w+x)*4) as usize;
                rgba[offset..offset+4].copy_from_slice(&rgba8(self.sample(view.coord(0,x),sy)));
            }
        }
        ctx.checkpoint()?;
        Ok(rgba)
    }
}

pub(crate) fn generate(area:Area,budget:usize,ctx:&Context,mut color:impl FnMut(i32,i32)->Color)->Result<Plane>{
    ctx.checkpoint()?;
    let [w,h]=size_of_area(area)?;
    left(budget,cap([w,h]).saturating_add(w as usize*8))?;
    let mut pixels=Tiles::default();
    let mut row=buffer(w as usize,CLEAR)?;
    for y in 0..h {
        tick(ctx,y)?;
        for (x,pixel) in row.iter_mut().enumerate() {
            *pixel=color(area[0]+x as i32,area[1]+y as i32);
        }
        pixels.blit([0,y],[w,1],&row,w);
    }
    ctx.checkpoint()?;
    Ok(Plane{area,pixels})
}

fn filter(x:u32,input:u32,output:u32)->(u32,u32,u16){
    let center=((2*x+1)*input).saturating_sub(output);
    let index=(center/(2*output)).min(input-1);
    let t=center%(2*output);
    let weight=((t*65535+output)/(2*output)) as u16;
    (index,if t==0{index}else{(index+1).min(input-1)},weight)
}

fn stream_png(data:&[u8],size:[u32;2],area:Area,room:usize,ctx:&Context)->Result<Plane>{
    use png::{BitDepth,ColorType};
    let [sw,sh]=size;
    let [w,h]=size_of_area(area)?;
    let columns=left(room,(w as usize)*48+(sw as usize)*32)?;
    let mut limits=png::Limits::default();
    limits.bytes=columns.min(8<<20);
    let mut decoder=png::Decoder::new_with_limits(Cursor::new(data),limits);
    decoder.set_ignore_text_chunk(true);
    decoder.set_ignore_iccp_chunk(true);
    decoder.set_transformations(png::Transformations::EXPAND);
    let mut input=decoder.read_info().map_err(|_|IMAGE)?;
    if input.info().width!=sw || input.info().height!=sh{return Err(IMAGE.into());}
    let (kind,depth)=input.output_color_type();
    let channels=match kind{
        ColorType::Grayscale=>1,ColorType::GrayscaleAlpha=>2,ColorType::Rgb=>3,
        ColorType::Rgba=>4,ColorType::Indexed=>return Err(IMAGE.into())
    };
    let component=match depth{BitDepth::Eight=>1,BitDepth::Sixteen=>2,_=>return Err(IMAGE.into())};
    let stride=channels*component;
    let horizontal:Vec<_>=(0..w).map(|x|filter(x,sw,w)).collect();
    let mut old=buffer(w as usize,CLEAR)?;
    let mut fresh=old.clone();
    let mut out=old.clone();
    let mut pixels=Tiles::default();
    let mut y=0;
    for sy in 0..sh {
        tick(ctx,sy)?;
        let scan=input.next_row().map_err(|_|IMAGE)?.ok_or(IMAGE)?;
        let row=scan.data();
        if row.len()!=stride*sw as usize{return Err(IMAGE.into());}
        let read=|x:u32|{
            let i=x as usize*stride;
            let v=|c:usize|{
                let p=i+c*component;
                if component==1 {row[p] as u16*257}else{u16::from_be_bytes([row[p],row[p+1]])}
            };
            match channels {
                1=>[v(0),v(0),v(0),65535],
                2=>[v(0),v(0),v(0),v(1)],
                3=>[v(0),v(1),v(2),65535],
                _=>[v(0),v(1),v(2),v(3)]
            }
        };
        for (&(x0,x1,u),dst) in horizontal.iter().zip(&mut fresh){
            *dst=if x0==x1{read(x0)}else{mix(read(x0),read(x1),u)};
        }
        while y<h {
            let (top,bottom,v)=filter(y,sh,h);
            if bottom>sy{break;}
            tick(ctx,y)?;
            if top==bottom{
                pixels.blit([0,y],[w,1],&fresh,w);
            }else{
                for ((dst,&a),&b) in out.iter_mut().zip(&old).zip(&fresh){*dst=mix(a,b,v);}
                pixels.blit([0,y],[w,1],&out,w);
            }
            y+=1;
        }
        std::mem::swap(&mut old,&mut fresh);
    }
    if y!=h{return Err(IMAGE.into());}
    input.finish().map_err(|_|IMAGE)?;
    ctx.checkpoint()?;
    Ok(Plane{area,pixels})
}

struct Bounded {
    data:Vec<u8>,
    limit:usize,
}
impl Write for Bounded {
    fn write(&mut self,part:&[u8])->std::io::Result<usize>{
        let n=self.data.len().saturating_add(part.len());
        let error=||std::io::Error::other(BUDGET);
        if n>self.limit{return Err(error());}
        if n>self.data.capacity(){
            let next=n.max(self.data.capacity()*2).max(4096).min(self.limit);
            self.data.try_reserve_exact(next-self.data.len()).map_err(|_|error())?;
        }
        self.data.extend_from_slice(part);
        Ok(part.len())
    }
    fn flush(&mut self)->std::io::Result<()> {Ok(())}
}
pub(crate) fn encode(size:[u32;2],depth:Depth,budget:usize,ctx:&Context,
    mut color:impl FnMut(u32,u32)->Color)->Result<Bytes>{
    ctx.checkpoint()?;
    checked_size(size)?;
    let [w,h]=size;
    let limit=(left(budget,(1<<20)+(w as usize)*48)?/2).min(mousedraw_refine::MAX_IMAGE);
    let mut bytes=Bounded{data:Vec::new(),limit};
    let mut enc=png::Encoder::new(&mut bytes,w,h);
    enc.set_color(png::ColorType::Rgba);
    enc.set_depth(if depth==Depth::Sixteen{png::BitDepth::Sixteen}else{png::BitDepth::Eight});
    let error=|_:png::EncodingError|"候选 PNG 写入失败或超出内存与文件限额".to_string();
    let mut writer=enc.write_header().map_err(error)?;
    let mut stream=writer.stream_writer().map_err(error)?;
    let mut row=Vec::with_capacity(w as usize*8);
    for y in 0..h {
        tick(ctx,y)?;
        row.clear();
        for x in 0..w{
            let c=color(x,y);
            if depth==Depth::Sixteen{
                for v in c{row.extend_from_slice(&v.to_be_bytes());}
            }else{row.extend_from_slice(&rgba8(c));}
        }
        stream.write_all(&row).map_err(|_|BUDGET)?;
    }
    stream.finish().map_err(error)?;
    writer.finish().map_err(error)?;
    ctx.checkpoint()?;
    Ok(bytes.data.into())
}
