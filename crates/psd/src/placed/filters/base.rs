//! Decode only the immediate embedded image. Nested PSD sources are opened
//! in merged mode so untrusted layers cannot create an import recursion.
use super::*;
use image::{ImageDecoder,ImageReader,DynamicImage,metadata::Orientation};
use std::io::Cursor;
const PAGE:usize=tiles::BYTES+512;

enum Plane{Tiled(Tiles),Packed(Vec<u16>)}
impl Plane{
    fn pixel(&self,x:u32,y:u32,w:u32)->Color{
        match self{
            Self::Tiled(t)=>t.pixel(x,y),
            Self::Packed(p)=>{
                let i=(y as usize*w as usize+x as usize)*4;
                [p[i],p[i+1],p[i+2],p[i+3]]
            }
        }
    }
    fn sample(&self,[px,py]:[f64;2],[w,h]:Coord)->Color{
        if !(0.0..w as f64).contains(&px)||!(0.0..h as f64).contains(&py){return [0;4];}
        let x=(px-0.5).clamp(0.,(w-1)as f64);
        let y=(py-0.5).clamp(0.,(h-1)as f64);
        let (u,v)=(x.fract(),y.fract());
        let (x,y)=(x as u32,y as u32);
        if u<1e-10&&v<1e-10{return self.pixel(x,y,w);}
        let mut mixed=[0.;4];
        for (row,vy) in [(y,1.-v),((y+1).min(h-1),v)]{
            for (col,vx) in [(x,1.-u),((x+1).min(w-1),u)]{
                let p=self.pixel(col,row,w);
                let coverage=vy*vx*p[3]as f64;
                mixed[3]+=coverage;
                for k in 0..3{mixed[k]+=p[k]as f64*coverage;}
            }
        }
        if mixed[3]<=0.{return [0;4];}
        let mut result=[0;4];
        result[3]=mixed[3].round()as u16;
        for k in 0..3{result[k]=(mixed[k]/mixed[3]).round()as u16;}
        result
    }
}
fn open(bytes:&[u8],size:Coord,budget:usize,ctx:&Context)->Res<Plane>{
    if bytes.starts_with(SIGNATURE){
        let mut d=read(Cursor::new(bytes),Mode::Merged,budget,ctx)?.doc;
        if d.dimensions()!=size{return Err(INVALID.into());}
        return Ok(Plane::Tiled(std::mem::take(&mut d.active_mut().pixels)));
    }
    let mut reader=ImageReader::new(Cursor::new(bytes)).with_guessed_format()?;
    let mut limits=image::Limits::default();
    limits.max_image_width=Some(mousedraw_canvas::MAX_SIDE);
    limits.max_image_height=Some(mousedraw_canvas::MAX_SIDE);
    limits.max_alloc=Some(budget as u64);
    reader.limits(limits);
    let mut decoder=reader.into_decoder().map_err(|_|INVALID)?;
    let (w,h)=decoder.dimensions();
    let color=decoder.color_type();
    if !matches!(color.bits_per_pixel()/u16::from(color.channel_count()),8|16){return Err(INVALID.into());}
    let pixels=u64::from(w)*u64::from(h);
    if pixels!=u64::from(size[0])*u64::from(size[1])
        ||pixels.saturating_mul(8).saturating_add(decoder.total_bytes().saturating_mul(2))>budget as u64{return Err(LIMIT.into());}
    let orientation=decoder.orientation().unwrap_or(Orientation::NoTransforms);
    ctx.checkpoint()?;
    let mut image=DynamicImage::from_decoder(decoder).map_err(|_|INVALID)?;
    ctx.checkpoint()?;
    image.apply_orientation(orientation);
    if [image.width(),image.height()]!=size{return Err(INVALID.into());}
    Ok(Plane::Packed(image.into_rgba16().into_raw()))
}
pub(super) fn project(doc:&Document,payload:&[u8],size:Coord,matrix:geometry::Matrix,b:&mut Budget<'_>)->Res<Tiles>{
    let cap=b.free/2;
    if cap<2<<20{return Err(LIMIT.into());}
    b.charge(8*u64::from(size[0])*u64::from(size[1]))?;
    let mut source=open(payload,size,cap,b.ctx)?;
    if let Plane::Tiled(t)=&mut source&&matrix==IDENTITY&&doc.dimensions()==size&&doc.depth==Depth::Sixteen{
        b.claim(t.len()*PAGE)?;
        return Ok(std::mem::take(t));
    }
    let corners=geometry::corners(size,matrix).ok_or(INVALID)?;
    let mut lo=doc.dimensions();let mut hi=[0;2];
    for p in corners.chunks_exact(2){
        for k in 0..2{
            lo[k]=lo[k].min(p[k].floor()as u32);
            hi[k]=hi[k].max(p[k].ceil()as u32).min(doc.dimensions()[k]);
        }
    }
    if hi[0]<=lo[0]||hi[1]<=lo[1]{return Ok(Tiles::default());}
    b.charge(8*u64::from(hi[0]-lo[0])*u64::from(hi[1]-lo[1]))?;
    let [aa,ab,ac,ba,bb,bc,ca,cb,cc]=matrix;
    // Adjugate only. The determinant cancels during homogeneous division.
    let inverse=[
        bb*cc-bc*cb,ac*cb-ab*cc,ab*bc-ac*bb,
        bc*ca-ba*cc,aa*cc-ac*ca,ac*ba-aa*bc,
        ba*cb-bb*ca,ab*ca-aa*cb,aa*bb-ab*ba,
    ];
    let mut t=Tiles::default();
    let mut scan=[[0;4];tiles::SIDE];
    for y in lo[1]..hi[1]{
        if y%8==0{b.ctx.checkpoint()?;}
        let mut x=lo[0];
        while x<hi[0]{
            let n=tiles::span(x,hi[0]);
            let mut visible=false;
            for (index,pixel) in scan[..n].iter_mut().enumerate(){
                let u=x as f64+index as f64+0.5;let v=y as f64+0.5;
                let apply=|k:usize|inverse[k]*u+inverse[k+1]*v+inverse[k+2];
                let denominator=apply(6);
                let p=source.sample([apply(0)/denominator,apply(3)/denominator],size);
                *pixel=if doc.depth==Depth::Eight{p.map(|v|word(byte(v)))}else{p};
                visible|=*pixel!=[0;4];
            }
            if visible{
                if t.len()>=cap/PAGE&&t.tile(tiles::coord(x,y)).is_none(){return Err(LIMIT.into());}
                t.row_mut(x,y,hi[0]).copy_from_slice(&scan[..n]);
            }
            x+=n as u32;
        }
    }
    b.claim(t.len()*PAGE)?;
    Ok(t)
}
