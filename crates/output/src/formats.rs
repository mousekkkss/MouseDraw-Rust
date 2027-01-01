use super::*;
use image::{ImageEncoder,ExtendedColorType,codecs::jpeg::{JpegEncoder,PixelDensity}};
use std::io;
mod webp;

pub(super) fn metadata(s:&Settings)->String{
    if s.rights.is_empty()&&s.contact.is_empty(){return String::new();}
    let escape=|v:&str|v.chars().filter(|c|!c.is_control()).collect::<String>()
        .replace('&',"&amp;").replace('<',"&lt;").replace('>',"&gt;").replace('"',"&quot;");
    format!(r#"<x:xmpmeta xmlns:x="adobe:ns:meta/"><rdf:RDF xmlns:rdf="http://www.w3.org/1999/02/22-rdf-syntax-ns#"><rdf:Description rdf:about="" xmlns:dc="http://purl.org/dc/elements/1.1/"><dc:rights><rdf:Alt><rdf:li xml:lang="x-default">{}</rdf:li></rdf:Alt></dc:rights><dc:description><rdf:Alt><rdf:li xml:lang="x-default">{}</rdf:li></rdf:Alt></dc:description></rdf:Description></rdf:RDF></x:xmpmeta>"#,
        escape(&s.rights),escape(&s.contact))
}
pub(super) fn encoder<W:Write>(sink:W,doc:&Document,s:&Settings,[w,h]:Coord)->Result<png::Encoder<'static,W>>{
    let mut info=png::Info::with_size(w,h);
    let dpi=(doc.dpi/0.0254).round().clamp(1.,u32::MAX as f32) as u32;
    info.pixel_dims=Some(png::PixelDimensions{xppu:dpi,yppu:dpi,unit:png::Unit::Meter});
    let icc=render::profile(doc,s)?;
    if !icc.is_empty(){info.icc_profile=Some(icc.into());}
    let mut encoder=png::Encoder::with_info(sink,info).map_err(err)?;
    if !s.rights.is_empty()||!s.contact.is_empty(){
        encoder.add_itxt_chunk("XML:com.adobe.xmp".into(),metadata(s)).map_err(err)?;
    }
    Ok(encoder)
}
pub(super) fn png<W:Write>(sink:W,doc:&Document,s:&Settings,budget:usize,ctx:&Context)->Result<()>{
    let size=dimensions(doc,s,ctx)?;
    let high=s.bits(doc)==16;
    let reserve=size[0] as usize*64+(1<<20);
    let cap=budget.checked_sub(reserve).ok_or(LIMIT)?;
    let prepared=render::prepare(doc,s,cap,ctx)?;
    let mut bytes=render::buffer(size[0] as usize*if high{8}else{4})?;
    let mut enc=encoder(sink,doc,s,size)?;
    interchange::tune_png(&mut enc,interchange::direct(doc,true),doc.dimensions(),high,false);
    enc.set_color(png::ColorType::Rgba);
    enc.set_depth(if high{png::BitDepth::Sixteen}else{png::BitDepth::Eight});
    let mut writer=enc.write_header().map_err(err)?;
    let mut stream=writer.stream_writer().map_err(err)?;
    render::prepared_rows(prepared,|_,row|{
        bytes.clear();
        for &p in row{
            if high{for v in p{bytes.extend_from_slice(&v.to_be_bytes());}}
            else{bytes.extend_from_slice(&rgba8(p));}
        }
        stream.write_all(&bytes).map_err(err)
    })?;
    stream.finish().map_err(err)?;
    writer.finish().map_err(err)
}

// Insert one UTF-8 XMP packet after the JFIF header without materializing a
// second copy of a potentially large JPEG. The encoder owns the SOI and APP0.
struct Packet<W>{sink:W,left:usize,data:Vec<u8>}
impl<W:Write> Write for Packet<W>{
    fn write(&mut self,bytes:&[u8])->io::Result<usize>{
        let n=self.left.min(bytes.len());
        self.sink.write_all(&bytes[..n])?;
        self.left-=n;
        if self.left==0&&!self.data.is_empty(){
            self.sink.write_all(&[255,225])?;
            self.sink.write_all(&((self.data.len()+2) as u16).to_be_bytes())?;
            self.sink.write_all(&self.data)?;
            self.data.clear();
        }
        self.sink.write_all(&bytes[n..])?;
        Ok(bytes.len())
    }
    fn flush(&mut self)->io::Result<()>{self.sink.flush()}
}
pub(super) fn compressed<W:Write>(sink:W,doc:&Document,s:&Settings,budget:usize,ctx:&Context)->Result<()>{
    let [w,h]=dimensions(doc,s,ctx)?;
    let jpg=s.format==Format::Jpeg;
    if w.max(h)>if jpg{65535}else{16384}{return Err("尺寸超过当前编码器上限，请改用 PNG 或减小尺寸".into());}
    let stride=if jpg{3}else{4};
    let n=(w as usize).checked_mul(h as usize).and_then(|n|n.checked_mul(stride)).ok_or(LIMIT)?;
    let charge=n.checked_mul(if jpg{1}else{5}).ok_or(LIMIT)?;
    let cap=budget.checked_sub(charge).ok_or(LIMIT)?;
    // Admission is not a guarantee of contiguous address space. Propagate
    // refusal before the first row or encoder write so staging can unwind.
    let mut pixels=Vec::new();
    pixels.try_reserve_exact(n).map_err(|_|LIMIT)?;
    render::rows(doc,s,cap,ctx,|_,line|{
        for &p in line{pixels.extend_from_slice(&rgba8(p)[..stride]);}
        Ok(())
    })?;
    ctx.checkpoint()?;
    let profile=if jpg{
        render::profile(doc,s)?
    }else{
        // The normal encoder owns a copy of an embedded ICC, which may
        // dwarf even all four remaining frames on a small canvas.
        let extra=if s.embed&&!s.convert_srgb{
            doc.assets.get(interchange::ICC_KEY).map_or(0,|p|p.len())
        }else{0};
        let needed=(charge-n).saturating_add(extra);
        if extra>cap||webp::bounded(ctx,needed){
            return webp::write(sink,doc,s,[w,h],&mut pixels,ctx);
        }
        match render::profile(doc,s){
            // Allocation may still fail after the estimate. No bytes have
            // been published yet, so the same frame can borrow the profile.
            Err(e) if extra>0&&e==LIMIT=>return webp::write(sink,doc,s,[w,h],&mut pixels,ctx),
            result=>result?,
        }
    };
    let packet=metadata(s);
    if jpg{
        let mut data=vec![];
        if !packet.is_empty(){
            data.extend_from_slice(b"http://ns.adobe.com/xap/1.0/\0");
            data.extend_from_slice(packet.as_bytes());
            if data.len()>65533{return Err("JPEG 元数据过长".into());}
        }
        let out=Packet{sink,left:20,data};
        let mut encoder=JpegEncoder::new_with_quality(out,s.quality.clamp(1,100));
        encoder.set_pixel_density(PixelDensity::dpi(doc.dpi.round().clamp(1.,65535.) as u16));
        if !profile.is_empty(){encoder.set_icc_profile(profile).map_err(err)?;}
        encoder.encode(&pixels,w,h,ExtendedColorType::Rgb8).map_err(err)?;
    }else{
        let mut encoder=image_webp::WebPEncoder::new(sink);
        if !profile.is_empty(){encoder.set_icc_profile(profile);}
        if !packet.is_empty(){encoder.set_xmp_metadata(packet.into_bytes());}
        encoder.encode(&pixels,w,h,image_webp::ColorType::Rgba8).map_err(err)?;
    }
    Ok(())
}
