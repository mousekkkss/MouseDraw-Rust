//! Bounded export to a caller-owned staged writer. Plane names are data,
//! never archive paths. PNG rows use big-endian unassociated RGB(A) words.
use super::*;
use std::io::{Write,Seek};
use zip::{ZipWriter,write::SimpleFileOptions};

#[derive(Default,Clone,Copy,Debug,PartialEq,Eq)]
pub enum Format{#[default] Png,Csv,Dxf,Zip}
impl Format{
    pub fn suffix(self)->&'static str{match self{Self::Png=>"png",Self::Csv=>"csv",Self::Dxf=>"dxf",Self::Zip=>"zip"}}
}
fn error(e:impl std::fmt::Display)->String{format!("消失点导出失败，{e}")}
fn label(index:usize)->String{format!("P{:03}",index+1)}
fn csv_field(name:&str)->String{
    let guard=if name.trim_start().starts_with(['+','-','=','@']){"'"}else{""};
    format!("\"{guard}{}\"",name.replace('"',"\"\""))
}
fn visible(book:&Book)->impl Iterator<Item=(usize,&Plane)>{
    book.items.iter().enumerate().filter(|(_,p)|p.visible)
}
fn csv(mut sink:impl Write,book:&Book,ctx:&Context)->Result<(),String>{
    sink.write_all("\u{feff}编号,平面,测量线,长度,单位,平面内角度,展开起点X,展开起点Y,展开终点X,展开终点Y,画布起点X(px),画布起点Y(px),画布终点X(px),画布终点Y(px)\r\n".as_bytes()).map_err(error)?;
    for (i,p) in visible(book){
        ctx.checkpoint()?;
        let map=p.transform()?;
        for g in p.gauges.iter(){
            let [length,angle]=p.measure(g);
            let [a,b]=[g.a,g.b].map(|q|p.metric(q)*p.factor);
            let u=map.map(g.a).ok_or(INVALID)?;let v=map.map(g.b).ok_or(INVALID)?;
            write!(sink,"{},{},{},{length:.10},{},{angle:.10}",label(i),csv_field(&p.name),csv_field(&g.name),p.unit).map_err(error)?;
            for q in [a,b,u,v]{write!(sink,",{:.10},{:.10}",q.x,q.y).map_err(error)?}
            sink.write_all(b"\r\n").map_err(error)?;
        }
    }
    Ok(())
}
fn cad_text(s:&str)->String{
    let mut text=String::new();
    for c in s.encode_utf16(){
        if (32..=126).contains(&c)&&c!=92&&c!=37{text.push((c as u8)as char)}
        else{text.push_str(&format!("\\U+{c:04X}"))}
    }
    text
}
fn dxf(mut sink:impl Write,book:&Book,[w,h]:Coord,ctx:&Context)->Result<(),String>{
    let n=visible(book).count()+2;
    write!(sink,"0\r\nSECTION\r\n2\r\nHEADER\r\n9\r\n$ACADVER\r\n1\r\nAC1009\r\n9\r\n$EXTMIN\r\n10\r\n0\r\n20\r\n0\r\n9\r\n$EXTMAX\r\n10\r\n{w}\r\n20\r\n{h}\r\n0\r\nENDSEC\r\n0\r\nSECTION\r\n2\r\nTABLES\r\n0\r\nTABLE\r\n2\r\nLAYER\r\n70\r\n{n}\r\n").map_err(error)?;
    let mut layer=|name:&str,c:usize|write!(sink,"0\r\nLAYER\r\n2\r\n{name}\r\n70\r\n0\r\n62\r\n{c}\r\n6\r\nCONTINUOUS\r\n").map_err(error);
    layer("0",7)?;layer("GAUGES",1)?;
    for (i,_) in visible(book){layer(&label(i),i%7+1)?;}
    sink.write_all(b"0\r\nENDTAB\r\n0\r\nENDSEC\r\n0\r\nSECTION\r\n2\r\nENTITIES\r\n").map_err(error)?;
    let line=|s:&mut dyn Write,group:&str,a:Point,b:Point|write!(s,"0\r\nLINE\r\n8\r\n{group}\r\n10\r\n{:.9}\r\n20\r\n{:.9}\r\n11\r\n{:.9}\r\n21\r\n{:.9}\r\n",a.x,h as f64-a.y,b.x,h as f64-b.y).map_err(error);
    for (i,p) in visible(book){
        ctx.checkpoint()?;
        let id=label(i);
        write!(sink,"999\r\n{}\r\n",cad_text(&p.name)).map_err(error)?;
        for j in 0..4{line(&mut sink,&id,p.points[j],p.points[(j+1)%4])?;}
        let transform=p.transform()?;
        for g in p.gauges.iter(){
            let a=transform.map(g.a).ok_or(INVALID)?;let b=transform.map(g.b).ok_or(INVALID)?;
            line(&mut sink,"GAUGES",a,b)?;
            let m=(a+b)*0.5;
            let height=(w.min(h)as f64/80.).clamp(2.,24.);
            write!(sink,"0\r\nTEXT\r\n8\r\nGAUGES\r\n10\r\n{:.9}\r\n20\r\n{:.9}\r\n40\r\n{height:.4}\r\n1\r\n{} {:.6} {}\r\n",m.x,h as f64-m.y,cad_text(&g.name),p.measure(g)[0],p.unit).map_err(error)?;
        }
    }
    sink.write_all(b"0\r\nENDSEC\r\n0\r\nEOF\r\n").map_err(error)
}
fn png(sink:impl Write,doc:&Document,p:&Plane,scene:&Scene,o:Settings,side:u32,budget:usize,ctx:&Context)->Result<(),String>{
    let bytes=budget.checked_sub(16<<20).ok_or(MEMORY)?;
    let dim=atlas::size(p,false,o.mobile,bytes)?;
    let k=(side as f64/dim[0].max(dim[1])as f64).min(1.);
    let [w,h]=dim.map(|v|((v as f64*k).round()as u32).max(1));
    let atlas=atlas::Atlas::render(doc,p,&scene.art,[w,h],false,ctx)?;
    let high=doc.depth==Depth::Sixteen;
    let mut enc=png::Encoder::new(sink,w,h);
    enc.set_color(png::ColorType::Rgba);
    enc.set_depth(if high{png::BitDepth::Sixteen}else{png::BitDepth::Eight});
    let mut out=enc.write_header().map_err(error)?;
    let mut stream=out.stream_writer().map_err(error)?;
    let transform=p.transform()?;
    let source=Reference::from_doc(doc,doc.active,false,Range::All,false)?;
    let mut src=Sampler::new(source,Map::default(),o.quality!=Quality::Nearest)?;
    let mut row=Vec::with_capacity(w as usize*8);
    for y in 0..h{
        ctx.checkpoint()?;
        row.clear();
        for x in 0..w{
            let uv=Point::new((x as f64+0.5)/w as f64,(y as f64+0.5)/h as f64);
            let q=transform.map(uv).ok_or(INVALID)?;
            let base=src.get(q.x-0.5,q.y-0.5);
            let a=if o.clip&&let Some(s)=&doc.selection{
                if q.x<0.||q.y<0.||q.x>=doc.width as f64||q.y>=doc.height as f64{0}else{s.value(q.x as u32,q.y as u32)}
            }else{65535};
            let color=blend_at(base,atlas.pixels.pixel(x,y),a,o.blend,x,y);
            if high{for v in color{row.extend_from_slice(&v.to_be_bytes())}}else{row.extend_from_slice(&rgba8(color))}
        }
        stream.write_all(&row).map_err(error)?;
    }
    stream.finish().map_err(error)?;
    out.finish().map_err(error)
}
pub fn export<W:Write+Seek>(writer:&mut W,doc:&Document,scene:&Scene,o:Settings,format:Format,max_side:u32,budget:usize,ctx:&Context)->Result<(),String>{
    ctx.checkpoint()?;
    scene.book.validate()?;
    let book=&scene.book;
    let count=visible(book).count();
    if count==0{return Err("请显示至少一个平面".into())}
    let side=max_side.clamp(256,if o.mobile{2048}else{4096});
    match format{
        Format::Csv=>csv(&mut *writer,book,ctx)?,
        Format::Dxf=>dxf(&mut *writer,book,doc.dimensions(),ctx)?,
        Format::Png=>{
            let p=book.current().filter(|p|p.visible).ok_or("请选择一个可见平面")?;
            png(&mut *writer,doc,p,scene,o,side,budget,ctx)?;
        }
        Format::Zip=>{
            let pixels=if o.mobile{13_000_000.}else{42_000_000.};
            let side=side.min((pixels/count as f64).sqrt()as u32);
            let mut archive=ZipWriter::new(&mut *writer);
            let options=SimpleFileOptions::default().compression_method(zip::CompressionMethod::Stored);
            archive.start_file("MEASURE.CSV",options).map_err(error)?;
            csv(&mut archive,book,ctx)?;
            archive.start_file("DRAWING.DXF",options).map_err(error)?;
            dxf(&mut archive,book,doc.dimensions(),ctx)?;
            archive.start_file("PLANES.JSON",options).map_err(error)?;
            write!(archive,"{{\"width\":{},\"height\":{},\"maxSide\":{},\"planes\":[",doc.width,doc.height,side).map_err(error)?;
            for (j,(i,p))in visible(book).enumerate(){
                if j>0{archive.write_all(b",").map_err(error)?}
                let row=serde_json::json!({"name":p.name,"id":label(i),"texture":format!("{}.PNG",label(i)),
                    "points":p.points,"width":p.width*p.factor,"height":p.height*p.factor,"grid":p.grid*p.factor,
                    "unit":p.unit,"gauges":p.gauges});
                serde_json::to_writer(&mut archive,&row).map_err(error)?;
            }
            archive.write_all(b"]}").map_err(error)?;
            for (i,p)in visible(book){
                ctx.checkpoint()?;
                archive.start_file(format!("{}.PNG",label(i)),options).map_err(error)?;
                png(&mut archive,doc,p,scene,o,side,budget,ctx)?;
            }
            archive.finish().map_err(error)?;
        }
    }
    ctx.checkpoint()?;
    writer.flush().map_err(error)
}
