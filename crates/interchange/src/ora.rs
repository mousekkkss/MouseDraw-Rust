use super::*;
use mousedraw_canvas::{Blend,Color,mul};
use roxmltree::Node;
use std::collections::BTreeSet;
use zip::{ZipArchive,ZipWriter,write::SimpleFileOptions};

const ORA:&str="OpenRaster 图层目录或像素记录无效";
const NS:&str="urn:mousedraw:openraster:1";
const MIME:&[u8]=b"image/openraster";
fn safe(name:&str)->bool{
    !name.is_empty()&&name.len()<=1024&&!name.contains(['\\',':'])&&
    !name.chars().any(char::is_control)&&name.split('/').all(|part|!matches!(part,""|"."|".."))
}
fn bytes<R:Read+Seek>(archive:&mut ZipArchive<R>,name:&str,max:usize,ctx:&Context)->Result<Vec<u8>>{
    if !safe(name){return Err(ORA.into());}
    let mut f=archive.by_name(name).map_err(|_|ORA)?;
    if !f.is_file()||f.size()>max as u64{return Err(LIMIT.into());}
    let length=f.size() as usize;
    let out=read_all(&mut f,length,ctx)?;
    if out.len()!=length{return Err(ORA.into());}
    Ok(out)
}
struct Reader<'a,R>{
    zip:ZipArchive<R>,
    ctx:&'a Context,
    doc:Document,
    free:usize,
    total:u64,
    id:u64,
    warnings:Vec<String>,
}
fn number<T:std::str::FromStr>(s:Option<&str>,default:T)->Result<T>{
    match s{None=>Ok(default),Some(raw)=>raw.parse().map_err(|_|ORA.into())}
}
fn flag(n:Node<'_,'_>,key:&str)->bool{n.attribute((NS,key))==Some("1")}
fn raw_mask(l:&Layer,x:u32,y:u32)->u16{
    l.mask.as_ref().and_then(|m|m.tile(tiles::coord(x,y)))
        .map_or(l.mask_default,|p|p.pixels()[tiles::offset(x,y)][3])
}
impl<R:Read+Seek> Reader<'_,R>{
    fn plane(&mut self,src:&str,l:&mut Layer,at:[i32;2])->Result<()>{
        let data=bytes(&mut self.zip,src,(self.free/2).min(256<<20),self.ctx)?;
        if !data.starts_with(b"\x89PNG\r\n\x1a\n")||data.len()<24{return Err(ORA.into());}
        let w=u32::from_be_bytes(data[16..20].try_into().map_err(|_|ORA)?);
        let h=u32::from_be_bytes(data[20..24].try_into().map_err(|_|ORA)?);
        safe_size([w,h])?;
        self.total=self.total.checked_sub(u64::from(w)*u64::from(h)*4).ok_or(LIMIT)?;
        self.free-=data.len();
        let stats=bitmap::decode(Cursor::new(&data),l,at,Some(self.doc.dimensions()),&mut self.free,self.ctx)?;
        self.free+=data.len();
        if stats.depth==Depth::Sixteen{self.doc.depth=Depth::Sixteen;}
        if self.doc.assets.get(ICC_KEY).is_none()&&let Some(profile)=stats.icc{
            self.doc.assets.insert(ICC_KEY.into(),profile.into());
        }
        if (at[0]<0||at[1]<0||i64::from(at[0])+i64::from(w)>i64::from(self.doc.width)
            ||i64::from(at[1])+i64::from(h)>i64::from(self.doc.height))&&self.warnings.len()<8{
            self.warnings.push("OpenRaster 含画布外像素，预览已按画布裁切，请保留原件".into());
        }
        Ok(())
    }
    fn walk(&mut self,n:Node<'_,'_>,parent:Option<u64>,base:[i32;2],depth:u8)->Result<()>{
        if depth>64{return Err("OpenRaster 图层组嵌套过深".into());}
        for item in n.children().rev().filter(Node::is_element){
            self.ctx.checkpoint()?;
            if !matches!(item.tag_name().name(),"stack"|"layer"){continue;}
            self.id+=1;
            if self.id>mousedraw_canvas::MAX_LAYERS as u64+1{return Err("OpenRaster 图层数量过多".into());}
            let mut l=Layer::empty(self.id,item.attribute("name").unwrap_or("图层"));
            l.group=item.tag_name().name()=="stack";
            l.parent=parent;
            l.expanded=!flag(item,"collapsed");
            l.clip=flag(item,"clip");
            l.locked=item.attribute("edit-locked")==Some("true");
            l.alpha_lock=flag(item,"alpha-lock");
            l.lock_pixels=flag(item,"pixel-lock");
            l.lock_position=flag(item,"position-lock");
            l.tag=number(item.attribute((NS,"tag")),0)?;
            l.visible=item.attribute("visibility")!=Some("hidden");
            let opacity=number(item.attribute("opacity"),1.0f64)?;
            if !(0.0..=1.0).contains(&opacity){return Err(ORA.into());}
            l.opacity=(opacity*65535.).round() as u16;
            l.fill_opacity=number(item.attribute((NS,"fill")),65535)?;
            let code=item.attribute((NS,"blend")).or_else(||item.attribute("composite-op")).unwrap_or("svg:src-over");
            l.blend=if code=="svg:src-over"{Blend::Normal}
                else if let Some(mode)=Blend::from_code(code){mode}
                else{if self.warnings.len()<8{self.warnings.push("无法识别的 OpenRaster 混合模式按普通模式显示".into());}Blend::Normal};
            l.passthrough=l.group&&item.attribute("isolation")==Some("auto");
            let at=[
                base[0].checked_add(number(item.attribute("x"),0)?).ok_or(ORA)?,
                base[1].checked_add(number(item.attribute("y"),0)?).ok_or(ORA)?
            ];
            if l.group{self.walk(item,Some(l.id),at,depth+1)?;}
            else{
                let name=item.attribute((NS,"source")).or_else(||item.attribute("src")).ok_or(ORA)?;
                self.plane(name,&mut l,at)?;
            }
            if let Some(src)=item.attribute((NS,"mask")){
                let mut m=Layer::empty(1,"");
                self.plane(src,&mut m,[0,0])?;
                l.mask=Some(m.pixels);
                l.mask_default=number(item.attribute((NS,"mask-default")),0)?;
                l.mask_density=number(item.attribute((NS,"mask-density")),65535)?;
                l.mask_enabled=!flag(item,"mask-disabled");
                l.mask_linked=!flag(item,"mask-unlinked");
            }
            if item.attribute("selected")==Some("true"){self.doc.active=l.id;}
            if flag(item,"paper")&&parent.is_none()&&self.doc.layers.is_empty()&&l.visible&&!l.group&&l.mask.is_none()
                &&l.blend==Blend::Normal&&l.opacity==65535&&l.fill_opacity==65535{
                let c=l.pixels.pixel(0,0);
                if solid(&l,self.doc.dimensions(),c,self.ctx)?{
                    self.doc.paper=Some(c);
                    self.free+=l.pixels.len()*(tiles::BYTES+512);
                    continue;
                }
            }
            self.doc.layers.push(l);
        }
        Ok(())
    }
}
fn solid(l:&Layer,[w,h]:[u32;2],c:Color,ctx:&Context)->Result<bool>{
    for y in 0..h{
        if y%32==0{ctx.checkpoint()?;}
        let mut x=0;
        while x<w{
            let row=l.pixels.row(x,y,w);
            if row.iter().any(|&p|p!=c){return Ok(false);}
            x+=row.len() as u32;
        }
    }
    Ok(true)
}
pub(super) fn open<R:Read+Seek>(input:R,budget:usize,ctx:&Context)->Result<Imported>{
    let mut zip=ZipArchive::new(input).map_err(|_|ORA)?;
    if zip.len()>2048{return Err(ORA.into());}
    let mut names=BTreeSet::new();
    for name in zip.file_names(){
        if !safe(name.trim_end_matches('/'))||!names.insert(name.to_lowercase()){return Err(ORA.into());}
    }
    if bytes(&mut zip,"mimetype",64,ctx)?!=MIME{return Err("所选 ZIP 并非 OpenRaster 绘画工程".into());}
    let stack=bytes(&mut zip,"stack.xml",(budget/8).min(2<<20),ctx)?;
    let tree=roxmltree::Document::parse_with_options(std::str::from_utf8(&stack).map_err(|_|ORA)?,
        roxmltree::ParsingOptions{allow_dtd:false,nodes_limit:16384}).map_err(|_|ORA)?;
    let root=tree.root_element();
    if !root.has_tag_name("image"){return Err(ORA.into());}
    let mut doc=Document::new(number(root.attribute("w"),0)?,number(root.attribute("h"),0)?,Depth::Eight)?;
    doc.layers.clear();doc.active=0;doc.paper=None;
    doc.dpi=number(root.attribute("xres"),72.0)?;
    let stack_node=root.children().find(|n|n.has_tag_name("stack")).ok_or(ORA)?;
    let mut reader=Reader{doc,zip,ctx,id:0,free:budget.saturating_sub(stack.len()*4+512*1024),
        total:(budget as u64).saturating_mul(16).min(8u64<<30),warnings:vec![]};
    reader.walk(stack_node,None,[0,0],0)?;
    if reader.doc.active_index().is_none(){
        reader.doc.active=reader.doc.layers.iter().rev().find(|l|!l.group).ok_or(ORA)?.id;
    }
    reader.doc.validate()?;
    Ok(Imported{doc:reader.doc,warnings:reader.warnings})
}

fn escape(s:&str)->String{
    s.chars().filter(|c|!c.is_control()).collect::<String>().replace('&',"&amp;")
        .replace('"',"&quot;").replace('<',"&lt;").replace('>',"&gt;")
}
fn start<W:Write+Seek>(zip:&mut ZipWriter<W>,name:&str)->Result<()>{
    zip.start_file(name,SimpleFileOptions::default().compression_method(zip::CompressionMethod::Stored)).map_err(err)
}
enum Source<'a>{
    Plane(&'a Layer,bool),Mask(&'a Layer),Paper(Color),Merged,Preview,
}
fn image<W:Write+Seek>(zip:&mut ZipWriter<W>,key:&str,src:Source<'_>,doc:&Document,ctx:&Context)->Result<()>{
    start(zip,key)?;
    let preview=matches!(src,Source::Preview);
    let [w,h]=if preview{
        let long=doc.width.max(doc.height);
        doc.dimensions().map(|n|((n*256.min(long)+long/2)/long).max(1))
    }else{doc.dimensions()};
    let high=doc.depth==Depth::Sixteen&&!preview;
    let mut encoder=png::Encoder::new(zip,w,h);
    encoder.set_color(png::ColorType::Rgba);
    encoder.set_depth(if high{png::BitDepth::Sixteen}else{png::BitDepth::Eight});
    let mut writer=encoder.write_header().map_err(err)?;
    let mut stream=writer.stream_writer().map_err(err)?;
    let mut pixels=vec![[0u16;4];w as usize];
    let mut line=Vec::with_capacity(w as usize*8);
    for y in 0..h{
        if y%8==0{ctx.checkpoint()?;}
        match src{
            Source::Merged=>mousedraw_canvas::sample_span(doc,0,y,true,&mut pixels),
            Source::Paper(c)=>pixels.fill(c),
            Source::Preview=>{
                let uy=(2*y+1)*doc.height/(h*2);
                for x in 0..w{pixels[x as usize]=mousedraw_canvas::sample(doc,(2*x+1)*doc.width/(w*2),uy,true);}
            }
            Source::Mask(l)=>for x in 0..w{pixels[x as usize]=[0,0,0,raw_mask(l,x,y)];},
            Source::Plane(l,bake)=>{
                let mut x=0;
                while x<w{
                    let row=l.pixels.row(x,y,w);
                    let part=&mut pixels[x as usize..x as usize+row.len()];
                    part.copy_from_slice(row);
                    if bake{for (i,c) in part.iter_mut().enumerate(){c[3]=mul(c[3],l.mask_weight(x+i as u32,y));}}
                    x+=row.len() as u32;
                }
            }
        }
        line.clear();
        for &p in &pixels{
            if high{for c in p{line.extend_from_slice(&c.to_be_bytes());}}
            else{line.extend_from_slice(&mousedraw_canvas::rgba8(p));}
        }
        stream.write_all(&line).map_err(err)?;
    }
    stream.finish().map_err(err)?;
    writer.finish().map_err(err)
}
fn stack<W:Write+Seek>(
    zip:&mut ZipWriter<W>,doc:&Document,parent:Option<u64>,text:&mut String,ctx:&Context
)->Result<()>{
    for l in doc.layers.iter().rev().filter(|l|l.parent==parent){
        ctx.checkpoint()?;
        let kind=if l.group{"stack"}else{"layer"};
        let mode=if l.blend==Blend::Normal{"src-over"}else{l.blend.code()};
        if l.name.len()>16384{return Err("OpenRaster 图层名过长".into());}
        text.push_str(&format!(r#"<{kind} name="{}" opacity="{}" visibility="{}" composite-op="svg:{mode}" selected="{}" edit-locked="{}" md:fill="{}" md:tag="{}""#,
            escape(&l.name),f64::from(l.opacity)/65535.,if l.visible{"visible"}else{"hidden"},doc.active==l.id,l.locked,l.fill_opacity,l.tag));
        for (key,yes) in [
            ("collapsed",!l.expanded),("clip",l.clip),("alpha-lock",l.alpha_lock),
            ("pixel-lock",l.lock_pixels),("position-lock",l.lock_position),
        ]{if yes{text.push_str(&format!(" md:{key}=\"1\""));}}
        if l.mask.is_some(){
            let src=format!("data/{}-mask.png",l.id);
            image(zip,&src,Source::Mask(l),doc,ctx)?;
            text.push_str(&format!(r#" md:mask="{src}" md:mask-default="{}" md:mask-density="{}" md:mask-disabled="{}" md:mask-unlinked="{}""#,
                l.mask_default,l.mask_density,u8::from(!l.mask_enabled),u8::from(!l.mask_linked)));
        }
        if l.group{
            text.push_str(if l.passthrough{" isolation=\"auto\">"}else{" isolation=\"isolate\">"});
            stack(zip,doc,Some(l.id),text,ctx)?;
            text.push_str("</stack>");
        }else{
            let src=format!("data/{}.png",l.id);
            let bake=l.mask.is_some()&&l.mask_enabled;
            image(zip,&src,Source::Plane(l,bake),doc,ctx)?;
            if bake{
                let original=format!("data/{}-raw.png",l.id);
                image(zip,&original,Source::Plane(l,false),doc,ctx)?;
                text.push_str(&format!(" md:source=\"{original}\""));
            }
            text.push_str(&format!(" x=\"0\" y=\"0\" src=\"{src}\"/>"));
        }
        if text.len()>2<<20{return Err("OpenRaster 目录过大".into());}
    }
    Ok(())
}
pub fn write_ora<W:Write+Seek>(sink:W,doc:&Document,budget:usize,ctx:&Context)->Result<Vec<String>>{
    doc.validate()?;
    ctx.checkpoint()?;
    if budget<doc.width as usize*24+(3<<20){return Err(LIMIT.into());}
    let mut zip=ZipWriter::new(sink);
    start(&mut zip,"mimetype")?;
    zip.write_all(MIME).map_err(err)?;
    let mut text=format!(r#"<?xml version="1.0" encoding="UTF-8"?><image xmlns:md="{NS}" version="0.0.3" w="{}" h="{}" xres="{}" yres="{}"><stack>"#,
        doc.width,doc.height,doc.dpi,doc.dpi);
    stack(&mut zip,doc,None,&mut text,ctx)?;
    if let Some(c)=doc.paper{
        text.push_str(r#"<layer name="纸张" src="data/paper.png" md:paper="1"/>"#);
        image(&mut zip,"data/paper.png",Source::Paper(c),doc,ctx)?;
    }
    text.push_str("</stack></image>");
    start(&mut zip,"stack.xml")?;
    zip.write_all(text.as_bytes()).map_err(err)?;
    image(&mut zip,"mergedimage.png",Source::Merged,doc,ctx)?;
    image(&mut zip,"Thumbnails/thumbnail.png",Source::Preview,doc,ctx)?;
    zip.finish().map_err(err)?;
    let mut notes=vec![];
    if doc.layers.iter().any(|l|l.clip||l.group&&l.mask.is_some()||l.fill_opacity!=65535){
        notes.push("其他 OpenRaster 编辑器可能忽略剪贴、组蒙版或填充不透明度，已随文件写入合成图".into());
    }
    Ok(notes)
}
