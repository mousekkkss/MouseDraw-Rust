use super::*;
use mousedraw_canvas::{Blend,Color,mul,vector_mask};
use mousedraw_paths as paths;
use mousedraw_psd::object;
use roxmltree::Node;
use sha2::{Digest,Sha256};
use std::collections::BTreeSet;
use zip::{ZipArchive,ZipWriter,write::SimpleFileOptions};
mod appearance;
mod edges;

const ORA:&str="OpenRaster 图层目录或像素记录无效";
const NS:&str="urn:mousedraw:openraster:1";
const MIME:&[u8]=b"image/openraster";
const BAD_EXT:&str="部分 OpenRaster 扩展与当前画面不符或超过限制，已使用标准图层。请保留原始文件";
const MASK_ONLY:&str="部分矢量蒙版缺少可交换的路径参数，已写入可见的合成蒙版";
fn digest(bytes:&[u8])->String{format!("{:x}",Sha256::digest(bytes))}
fn confirm(raw:&[u8],expected:Option<&str>)->Result<()>{
    if let Some(s)=expected&&digest(raw)!=s{return Err(BAD_EXT.into());}
    Ok(())
}
fn note(messages:&mut Vec<String>,message:&str){
    if messages.len()<12&&!messages.iter().any(|s|s==message){messages.push(message.into());}
}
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
    pending:edges::Pending,
    id:u64,
    warnings:Vec<String>,
}
fn number<T:std::str::FromStr>(s:Option<&str>,default:T)->Result<T>{
    match s{None=>Ok(default),Some(raw)=>raw.parse().map_err(|_|ORA.into())}
}
fn flag(n:Node<'_,'_>,key:&str)->bool{n.attribute((NS,key))==Some("1")}
fn raw_mask(l:&Layer,x:u32,y:u32)->u16{
    l.mask.as_ref().and_then(|m|m.tile(tiles::coord(x,y)))
        .map_or(l.mask_default,|p|p.span(tiles::offset(x,y),1)[0][3])
}
impl<R:Read+Seek> Reader<'_,R>{
    fn plane(&mut self,src:&str,l:&mut Layer,at:[i32;2],mask:bool,hash:Option<&str>)->Result<()>{
        let data=bytes(&mut self.zip,src,(self.free/2).min(256<<20),self.ctx)?;
        confirm(&data,hash)?;
        if !data.starts_with(b"\x89PNG\r\n\x1a\n")||data.len()<24{return Err(ORA.into());}
        let w=u32::from_be_bytes(data[16..20].try_into().map_err(|_|ORA)?);
        let h=u32::from_be_bytes(data[20..24].try_into().map_err(|_|ORA)?);
        safe_size([w,h])?;
        if mask&&[w,h]!=self.doc.dimensions(){return Err(BAD_EXT.into());}
        self.total=self.total.checked_sub(u64::from(w)*u64::from(h)*4).ok_or(LIMIT)?;
        self.free-=data.len();
        let stats=if !mask&&self.id!=0{
            self.positioned(&data,l,at)?
        }else{
            let stats=bitmap::decode(Cursor::new(&data),l,at,Some(self.doc.dimensions()),&mut self.free,self.ctx,false)?;
            if self.doc.dimensions()!=stats.size{return Err(ORA.into());}
            stats
        };
        self.free+=data.len();
        if stats.animated{note(&mut self.warnings,"OpenRaster 中含动画 PNG，仅导入静态画面，请保留原件。");}
        if let Some(message)=stats.profile_note{note(&mut self.warnings,message);}
        if !mask&&stats.depth==Depth::Sixteen{self.doc.depth=Depth::Sixteen;}
        if let Some(profile)=stats.icc{
            if !mask&&stats.profile_note.is_none()&&!self.doc.assets.contains_key(ICC_KEY)
                &&!self.doc.assets.contains_key("interchange.profile.ora"){
                self.doc.assets.insert(ICC_KEY.into(),profile);
            }else{
                if !mask&&self.doc.assets.get(ICC_KEY).is_some_and(|v|v.as_ref()!=profile.as_ref()){
                    note(&mut self.warnings,"OpenRaster 中的图层颜色配置不同，已保留原通道值，请核对颜色。");
                }
                self.free+=profile.len();
            }
        }
        Ok(())
    }
    fn expand(&mut self,n:Node<'_,'_>,l:&mut Layer,at:[i32;2])->Result<Option<Tiles>>{
        if !l.group{
            let visible=n.attribute("src").ok_or(ORA)?;
            if let Some(src)=n.attribute((NS,"source")){
                if n.attribute((NS,"mask")).is_none()&&n.attribute((NS,"vector")).is_none()&&!flag(n,"baked-style"){return Err(BAD_EXT.into());}
                if n.attribute((NS,"appearance")).is_some()&&n.attribute((NS,"source-hash")).is_none(){
                    return Err(BAD_EXT.into());
                }
                // Never resurrect stale unmasked pixels when an external
                // application edits only the standard visible PNG.
                if let Some(expected)=n.attribute((NS,"visible-hash")){
                    if at!=[0,0]{return Err(BAD_EXT.into());}
                    let shown=bytes(&mut self.zip,visible,(self.free/2).min(256<<20),self.ctx)?;
                    confirm(&shown,Some(expected))?;
                }
                self.plane(src,l,at,false,n.attribute((NS,"source-hash")))?;
            }else{
                if flag(n,"baked-style"){return Err(BAD_EXT.into());}
                self.plane(visible,l,at,false,n.attribute((NS,"visible-hash")))?;
            }
        }
        if let Some(src)=n.attribute((NS,"mask")){
            let mut m=Layer::empty(1,"");
            self.plane(src,&mut m,[0,0],true,n.attribute((NS,"mask-hash")))?;
            l.mask_default=number(n.attribute((NS,"mask-default")),0)?;
            l.mask_density=number(n.attribute((NS,"mask-density")),65535)?;
            l.mask_enabled=!flag(n,"mask-disabled");
            l.mask_linked=!flag(n,"mask-unlinked");
            if n.attribute((NS,"mask-codec"))==Some("xor16")&&l.mask_default!=0{
                // Each stored tile is relative to the implicit mask value.
                // An explicitly black tile in a reveal-all mask survives.
                let keys=m.pixels.iter().map(|(k,_)|k).collect::<Vec<_>>();
                for [cx,cy] in keys{
                    self.ctx.checkpoint()?;
                    let x=cx*EDGE;
                    for y in cy*EDGE..(cy+1)*EDGE{
                        for p in m.pixels.row_mut(x,y,x+EDGE){*p=[0,0,0,p[3]^l.mask_default];}
                    }
                }
            }
            l.mask=Some(m.pixels);
            if let Some(value)=n.attribute((NS,"mask-feather")){
                let radius=value.parse::<f64>().map_err(|_|BAD_EXT)?;
                l.set_mask_feather(radius)?;
            }
        }else if n.attribute((NS,"mask-hash")).is_some(){return Err(BAD_EXT.into());}
        if let Some(src)=n.attribute((NS,"object")){
            let data=bytes(&mut self.zip,src,object::CAP.min(self.free/4),self.ctx)?;
            let cost=object::restore(l,self.doc.dimensions(),self.doc.depth,&data,self.free,self.ctx)?;
            self.free=self.free.checked_sub(cost).ok_or(LIMIT)?;
        }
        if let Some(src)=n.attribute((NS,"vector")){
            if at!=[0,0]{return Err(BAD_EXT.into());}
            let data=bytes(&mut self.zip,src,object::CAP.min(self.free/4),self.ctx)?;
            confirm(&data,n.attribute((NS,"vector-hash")))?;
            let m=object::read_mask(&data,self.free)?;
            let mut staged=Document::new(self.doc.width,self.doc.height,self.doc.depth)?;
            staged.active=l.id;
            staged.layers[0]=l.clone();
            paths::set_mask(&mut staged,l.id,Some(&m),paths::Work::new(self.ctx,self.free/2))?;
            let plane=staged.planes.remove(&vector_mask::key(l.id));
            let charge=plane.as_ref().map_or(0,|p|p.len()*(tiles::BYTES+512))
                +staged.layers[0].metadata.get(paths::ROW).map_or(0,|s|s.len());
            self.free=self.free.checked_sub(charge).ok_or(LIMIT)?;
            l.metadata=std::mem::take(&mut staged.layers[0].metadata);
            return Ok(plane);
        }else if n.attribute((NS,"vector-hash")).is_some(){return Err(BAD_EXT.into());}
        Ok(None)
    }
    fn contents(&mut self,n:Node<'_,'_>,l:&mut Layer,at:[i32;2])->Result<()>{
        if !["mask","source","vector","object","mask-hash","vector-hash","appearance","appearance-hash","baked-style",
            "outer-pixels","outer-mask","outer-pixels-hash","outer-mask-hash"].iter().any(|&k|n.attribute((NS,k)).is_some()){
            if !l.group{self.plane(n.attribute("src").ok_or(ORA)?,l,at,false,None)?;}
            return Ok(());
        }
        let mut staged=l.clone();
        let free=self.free;
        let depth=self.doc.depth;
        let profile=self.doc.assets.get(ICC_KEY).cloned();
        let expanded=self.expand(n,&mut staged,at).and_then(|cache|{
            self.outer(n,&mut staged,at)?;
            self.appearance(n,&mut staged,at)?;
            Ok(cache)
        });
        match expanded{
            Ok(cache)=>{
                if let Some(p)=cache{self.doc.planes.insert(vector_mask::key(l.id),p);}
                *l=staged;
            }
            Err(_)=>{
                self.ctx.checkpoint()?;
                drop(staged);
                self.pending.clear();
                self.free=free;
                self.doc.depth=depth;
                if profile.is_none(){self.doc.assets.remove(ICC_KEY);}
                note(&mut self.warnings,BAD_EXT);
                if flag(n,"baked-style"){l.fill_opacity=65535;}
                if !l.group{self.plane(n.attribute("src").ok_or(ORA)?,l,at,false,None)?;}
            }
        }
        Ok(())
    }
    fn walk(&mut self,n:Node<'_,'_>,parent:Option<u64>,base:[i32;2],depth:u8)->Result<()>{
        if depth>64{return Err("OpenRaster 图层组嵌套过深".into());}
        for item in n.children().rev().filter(Node::is_element){
            self.ctx.checkpoint()?;
            if !matches!(item.tag_name().name(),"stack"|"layer"){
                note(&mut self.warnings,"文档含未支持的 OpenRaster 元素，已忽略该元素，请保留原始文件");
                continue;
            }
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
            self.contents(item,&mut l,at)?;
            self.pending.commit(&mut self.doc);
            if item.attribute("selected")==Some("true"){self.doc.active=l.id;}
            if flag(item,"paper")&&parent.is_none()&&self.doc.layers.is_empty()&&l.visible&&!l.group&&l.mask.is_none()
                &&l.metadata.is_empty()&&l.blend==Blend::Normal&&l.opacity==65535&&l.fill_opacity==65535{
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
pub(super) fn open<R:Read+Seek>(input:R,budget:usize,mode:Mode,ctx:&Context)->Result<Imported>{
    let mut zip=ZipArchive::new(input).map_err(|_|ORA)?;
    if zip.len()>4096{return Err(ORA.into());}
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
    let mut reader=Reader{doc,zip,ctx,id:0,pending:edges::Pending::default(),free:budget.saturating_sub(stack.len()*4+512*1024),
        total:(budget as u64).saturating_mul(16).min(8u64<<30),warnings:vec![]};
    if let Some(key)=root.attribute((NS,"profile")){
        match bytes(&mut reader.zip,key,(reader.free/4).min(8<<20),ctx){
            Ok(data) if !data.is_empty()&&confirm(&data,root.attribute((NS,"profile-hash"))).is_ok()=>{
                let (profile,message)=bitmap::profile(Some(&data),&mut reader.free,false);
                if let Some(w)=message{note(&mut reader.warnings,w);}
                if let Some(profile)=profile{
                    let target=if message.is_none(){ICC_KEY}else{"interchange.profile.ora"};
                    reader.doc.assets.insert(target.into(),profile);
                }
            }
            _=>{ctx.checkpoint()?;note(&mut reader.warnings,"无法校验 OpenRaster 颜色配置，已保留通道原值");}
        }
    }
    if mode==Mode::Merged&&reader.zip.file_names().any(|s|s=="mergedimage.png"){
        let mut l=Layer::empty(1,"合成图");
        reader.plane("mergedimage.png",&mut l,[0,0],false,None)?;
        reader.doc.layers.push(l);
        reader.doc.active=1;
    }else{
        reader.walk(stack_node,None,[0,0],0)?;
    }
    if reader.doc.active_index().is_none(){
        reader.doc.active=reader.doc.layers.iter().rev().find(|l|!l.group).ok_or(ORA)?.id;
    }
    if !reader.warnings.is_empty()&&mode==Mode::Layers{
        let mut source=reader.zip.into_inner();
        let n=source.seek(SeekFrom::End(0)).map_err(err)?;
        if n<=128<<20&&n*2<reader.free as u64{
            source.rewind().map_err(err)?;
            let original=read_all(&mut source,n as usize,ctx)?;
            reader.doc.assets.insert(ORIGINAL_KEY.into(),original.into());
            note(&mut reader.warnings,"已在工程附件中保留原始 OpenRaster 文件");
        }
    }
    reader.doc.validate()?;
    ctx.checkpoint()?;
    Ok(Imported{doc:reader.doc,warnings:reader.warnings})
}

fn escape(s:&str)->String{
    s.chars().filter(|c|!c.is_control()).collect::<String>().replace('&',"&amp;")
        .replace('"',"&quot;").replace('<',"&lt;").replace('>',"&gt;")
}
fn start<W:Write+Seek>(zip:&mut ZipWriter<W>,name:&str)->Result<()>{
    zip.start_file(name,SimpleFileOptions::default().compression_method(zip::CompressionMethod::Stored)).map_err(err)
}
#[derive(Clone,Copy)]
enum Source<'a>{
    Plane(&'a Layer,bool),Shifted(&'a Layer,&'a edges::Surface<'a>),Mask(&'a Layer,u16,bool),Paper(Color),Merged,Preview,
}
struct Tagged<'a,W>{sink:&'a mut W,hash:Sha256}
impl<W:Write> Write for Tagged<'_,W>{
    fn write(&mut self,data:&[u8])->std::io::Result<usize>{
        let n=self.sink.write(data)?;
        self.hash.update(&data[..n]);
        Ok(n)
    }
    fn flush(&mut self)->std::io::Result<()>{self.sink.flush()}
}
fn image<W:Write+Seek>(zip:&mut ZipWriter<W>,key:&str,src:Source<'_>,doc:&Document,ctx:&Context)->Result<String>{
    start(zip,key)?;
    let preview=matches!(src,Source::Preview);
    let [w,h]=if let Source::Shifted(_,surface)=src{surface.size}else if preview{
        let long=doc.width.max(doc.height);
        doc.dimensions().map(|n|((n*256.min(long)+long/2)/long).max(1))
    }else{doc.dimensions()};
    let high=doc.depth==Depth::Sixteen&&!preview||matches!(src,Source::Mask(..));
    let mut writer=Tagged{sink:zip,hash:Sha256::new()};
    let mut info=png::Info::with_size(w,h);
    if matches!(src,Source::Merged)&&let Some(icc)=doc.assets.get(ICC_KEY).filter(|v|!v.is_empty()&&v.len()<=8<<20){
        info.icc_profile=Some(icc.as_ref().into());
    }
    let mut encoder=png::Encoder::with_info(&mut writer,info).map_err(err)?;
    encoder.set_color(png::ColorType::Rgba);
    encoder.set_depth(if high{png::BitDepth::Sixteen}else{png::BitDepth::Eight});
    let mut png=encoder.write_header().map_err(err)?;
    let mut stream=png.stream_writer().map_err(err)?;
    let cache=match src{
        Source::Plane(l,true)|Source::Mask(l,_,true)=>vector_mask::for_layer(doc,l),
        _=>None,
    };
    let mut pixels=vec![[0u16;4];w as usize];
    let mut line=Vec::with_capacity(w as usize*8);
    for y in 0..h{
        if y%8==0{ctx.checkpoint()?;}
        match src{
            Source::Merged=>mousedraw_canvas::sample_span(doc,0,y,true,&mut pixels),
            Source::Paper(c)=>pixels.fill(c),
            Source::Shifted(l,surface)=>surface.fill(doc,l,y,&mut pixels)?,
            Source::Preview=>{
                let uy=(2*y+1)*doc.height/(h*2);
                for x in 0..w{pixels[x as usize]=mousedraw_canvas::sample(doc,(2*x+1)*doc.width/(w*2),uy,true);}
            }
            Source::Mask(l,base,merge)=>for x in 0..w{
                let value=if merge{
                    let v=cache.map_or(65535,|(tiles,base)|tiles.tile(tiles::coord(x,y))
                        .map_or(base,|t|t.span(tiles::offset(x,y),1)[0][3]));
                    mul(l.mask_weight_at(doc.dimensions(),x,y),v)
                }else{raw_mask(l,x,y)};
                pixels[x as usize]=[0,0,0,value^base];
            },
            Source::Plane(l,bake)=>{
                let mut x=0;
                while x<w{
                    let row=l.pixels.row(x,y,w);
                    let part=&mut pixels[x as usize..x as usize+row.len()];
                    part.copy_from_slice(row);
                    if bake{
                        let tile=cache.and_then(|(p,_)|p.tile(tiles::coord(x,y)));
                        let at=tiles::offset(x,y);
                        let weights=tile.map(|p|p.span(at,part.len()));
                        let base=cache.map_or(65535,|(_,a)|a);
                        for (i,c) in part.iter_mut().enumerate(){
                            let v=weights.map_or(base,|p|p[i][3]);
                            c[3]=mul(c[3],mul(l.mask_weight_at(doc.dimensions(),x+i as u32,y),v));
                        }
                    }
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
    png.finish().map_err(err)?;
    Ok(format!("{:x}",writer.hash.finalize()))
}
fn stack<W:Write+Seek>(
    zip:&mut ZipWriter<W>,doc:&Document,parent:Option<u64>,text:&mut String,ctx:&Context,
    free:usize,notes:&mut Vec<String>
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
        let budget=free;
        let outer=edges::Plan::read(doc,l,free,ctx)?;
        let free=outer.free;
        let appearance=match appearance::Prepared::prepare(doc,l,free,ctx,notes){
            Ok(data)=>data,Err(_)=>{ctx.checkpoint()?;note(notes,appearance::FALLBACK);None}
        };
        let mut editable=false;
        if mousedraw_typography::is_text(l)||l.metadata.contains_key(paths::ROW){
            match object::encode(l,doc.dimensions(),doc.depth,free,ctx){
                Ok(Some(bytes))=>{
                    editable=true;
                    let key=format!("data/{}-edit.mdo",l.id);
                    start(zip,&key)?;
                    zip.write_all(&bytes).map_err(err)?;
                    text.push_str(&format!(r#" md:object="{key}""#));
                }
                Err(_)=>{ctx.checkpoint()?;note(notes,object::UNSUPPORTED);}
                _=>{}
            }
        }
        let coverage=vector_mask::for_layer(doc,l);
        let has_vector=l.metadata.get(paths::ROW).is_some_and(|s|s.contains("\"vectorMask\""));
        let vector=if has_vector&&l.metadata[paths::ROW].len()<=object::CAP.min(free/32){
            paths::layer_mask(l).ok().flatten().filter(|m|m.enabled==coverage.is_some())
                .and_then(|m|object::mask_data(&m,free).ok())
        }else{None};
        let merge=coverage.is_some()&&vector.is_none();
        if let Some(data)=vector{
            let key=format!("data/{}-vector.json",l.id);
            start(zip,&key)?;
            zip.write_all(&data).map_err(err)?;
            text.push_str(&format!(r#" md:vector="{key}" md:vector-hash="{}""#,digest(&data)));
        }else if merge||has_vector{note(notes,MASK_ONLY);}
        let mut mask_hash=String::new();
        if l.mask.is_some()||merge{
            let src=format!("data/{}-mask.png",l.id);
            let base=if merge{
                let user=if l.mask.is_some()&&l.mask_enabled{l.mask_strength(l.mask_default)}else{65535};
                mul(user,coverage.map_or(65535,|(_,base)|base))
            }else{l.mask_default};
            let check=image(zip,&src,Source::Mask(l,base,merge),doc,ctx)?;
            text.push_str(&format!(r#" md:mask="{src}" md:mask-hash="{check}" md:mask-codec="xor16" md:mask-default="{base}" md:mask-density="{}" md:mask-disabled="{}" md:mask-unlinked="{}""#,
                if merge{65535}else{l.mask_density},u8::from(!merge&&!l.mask_enabled),u8::from(!l.mask_linked)));
            mask_hash=check;
            if !merge && l.mask_feather()>0. {
                text.push_str(&format!(r#" md:mask-feather="{}""#,l.mask_feather()));
            }
        }
        if l.group{
            let proof=(!merge).then_some(edges::Proof{visible:"",source:"",mask:&mask_hash,default:l.mask_default});
            outer.write(zip,l,text,proof,ctx,notes)?;
            drop(outer);
            if let Some(data)=appearance{data.write(zip,l,text,"","",ctx)?;}
            text.push_str(if l.passthrough{" isolation=\"auto\">"}else{" isolation=\"isolate\">"});
            stack(zip,doc,Some(l.id),text,ctx,budget,notes)?;
            text.push_str("</stack>");
        }else{
            let src=format!("data/{}.png",l.id);
            let styled=mousedraw_canvas::style::active(l);
            let bake=styled||l.mask.is_some()&&l.mask_enabled||coverage.is_some();
            let plain=if !bake&&!editable&&!has_vector&&l.mask.is_none()&&appearance.is_none(){
                outer.plain(doc)
            }else{None};
            let [x,y]=plain.map_or([0,0],|surface|surface.at);
            let check=if let Some(surface)=plain{
                image(zip,&src,Source::Shifted(l,surface),doc,ctx)?
            }else if styled{
                text.push_str(" md:baked-style=\"1\"");
                let scene=appearance::isolated(doc,l);
                image(zip,&src,Source::Merged,&scene,ctx)?
            }else{image(zip,&src,Source::Plane(l,bake),doc,ctx)?};
            let raw=if bake&&(!styled||appearance.is_some()){
                let original=format!("data/{}-raw.png",l.id);
                let raw=image(zip,&original,Source::Plane(l,false),doc,ctx)?;
                text.push_str(&format!(r#" md:source="{original}" md:source-hash="{raw}""#));
                raw
            }else{check.clone()};
            if appearance.is_some()||bake||plain.is_none()&&outer.present(){
                text.push_str(&format!(r#" md:visible-hash="{check}""#));
            }
            if plain.is_none(){
                let proof=(!merge&&(!styled||appearance.is_some())).then_some(edges::Proof{
                    visible:&check,source:&raw,mask:&mask_hash,default:if l.mask.is_some(){l.mask_default}else{0}});
                outer.write(zip,l,text,proof,ctx,notes)?;
            }
            if let Some(data)=appearance{data.write(zip,l,text,&check,&raw,ctx)?;}
            text.push_str(&format!(" x=\"{x}\" y=\"{y}\" src=\"{src}\"/>"));
        }
        if text.len()>2<<20{return Err("OpenRaster 目录过大".into());}
    }
    Ok(())
}
pub fn write_ora<W:Write+Seek>(sink:W,doc:&Document,budget:usize,ctx:&Context)->Result<Vec<String>>{
    doc.validate()?;
    ctx.checkpoint()?;
    let base=doc.width as usize*24+(3<<20);
    let room=budget.checked_sub(base).ok_or(LIMIT)?;
    let (prepared,cost)=mousedraw_legacy::originals::Margins::for_export(doc,room,ctx)?;
    let free=room.checked_sub(cost).ok_or(LIMIT)?;
    let doc=prepared.as_ref();
    let mut zip=ZipWriter::new(sink);
    start(&mut zip,"mimetype")?;
    zip.write_all(MIME).map_err(err)?;
    let mut text=format!(r#"<?xml version="1.0" encoding="UTF-8"?><image xmlns:md="{NS}" version="0.0.3" w="{}" h="{}" xres="{}" yres="{}""#,
        doc.width,doc.height,doc.dpi,doc.dpi);
    let mut notes=vec![];
    if let Some(profile)=doc.assets.get(ICC_KEY).filter(|p|!p.is_empty()){
        if profile.len()>(free/4).min(8<<20){return Err("嵌入的颜色配置过大，请提高内存上限或转换色彩".into());}
        start(&mut zip,"data/color.icc")?;
        zip.write_all(profile).map_err(err)?;
        text.push_str(&format!(r#" md:profile="data/color.icc" md:profile-hash="{}""#,digest(profile)));
    }
    text.push_str("><stack>");
    stack(&mut zip,doc,None,&mut text,ctx,free,&mut notes)?;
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
    if doc.layers.iter().any(|l|l.clip||l.group&&(l.mask.is_some()||vector_mask::for_layer(doc,l).is_some())||l.fill_opacity!=65535){
        notes.push("其他 OpenRaster 编辑器可能忽略剪贴、组蒙版或填充不透明度，已随文件写入合成图".into());
    }
    Ok(notes)
}
