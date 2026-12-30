use super::*;
use std::{fs::File,io::Read,sync::atomic::{AtomicU64,Ordering}};
const LEGACY:&str="此旧版智能对象的原稿格式暂不支持，请保留原件";
#[derive(Clone,Copy,Debug,Serialize,Deserialize,PartialEq,Eq)]
#[serde(rename_all="lowercase")]
pub enum Format{Mds,Psd,Psb,Png,Jpg,Tif,Gif,Webp,Bmp,Ora,Svg,Clip,Raw,Mdraw}
impl Format{
    pub fn extension(self)->&'static str{
        match self{
            Self::Mds=>"mds",Self::Psd=>"psd",Self::Psb=>"psb",Self::Png=>"png",Self::Jpg=>"jpg",
            Self::Tif=>"tif",Self::Gif=>"gif",Self::Webp=>"webp",Self::Bmp=>"bmp",Self::Ora=>"ora",Self::Svg=>"svg",
            Self::Clip=>"clip",Self::Raw=>"raw",Self::Mdraw=>"mdraw",
        }
    }
    pub(super) fn detect(raw:&[u8])->Option<Self>{
        if raw.len()<8{return None;}
        // Sensor files may have an ordinary TIFF header and a reduced RGB
        // IFD. Never export a RAW as its first thumbnail's container type.
        if io::camera::detected_extension(raw).is_some(){return Some(Self::Raw);}
        Self::header(raw)
    }
    fn header(raw:&[u8])->Option<Self>{
        if raw.len()<8{return None;}
        if raw.starts_with(io::clip::SIGNATURE){return Some(Self::Clip);}
        Some(match &raw[..4]{
            b"8BPS"=>if raw[5]==2{Self::Psb}else{Self::Psd},
            b"\x89PNG"=>Self::Png,
            b"GIF8"=>Self::Gif,
            b"II*\0"|b"MM\0*"=>Self::Tif,
            b"RIFF" if raw.get(8..12)==Some(b"WEBP")=>Self::Webp,
            b"PK\x03\x04"=>Self::Ora,
            _ if raw.starts_with(mds::MAGIC)||raw.starts_with(b"MDS\x1a0001")=>Self::Mds,
            _ if raw.starts_with(b"MDRAW001")=>Self::Mdraw,
            _ if raw.starts_with(&[255,216,255])=>Self::Jpg,
            _ if raw.starts_with(b"BM")=>Self::Bmp,
            _ if raw.starts_with(&[239,187,191])||raw[..8].iter().find(|c|!c.is_ascii_whitespace())==Some(&b'<')=>Self::Svg,
            _=>return None,
        })
    }
}

#[derive(Clone,Debug,PartialEq,Serialize,Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Object{
    pub id:String,
    pub name:String,
    pub format:Format,
    pub dimensions:Coord,
    pub digest:String,
    pub linked:bool,
    pub matrix:Matrix,
    pub reset:Matrix,
    pub levels:u8,
    #[serde(default,skip_serializing_if="Option::is_none")]
    pub variant:Option<i32>,
}
impl Object{
    pub fn key(&self)->String{format!("{PREFIX}{}",self.id)}
    pub fn filename(&self)->String{original::filename(&self.name,self.format.extension())}
    fn validate(&self)->Result<()>{
        if self.id.len()!=32||self.digest.len()!=64||!self.id.bytes().chain(self.digest.bytes()).all(|b|b.is_ascii_hexdigit())
            ||self.dimensions.iter().any(|n|!(1..=canvas::MAX_SIDE).contains(n))||title(&self.name)!=self.name
            ||self.variant.is_some_and(|n|n<0)||!(1..=MAX_DEPTH).contains(&self.levels){return Err(BAD.into());}
        self.matrix.check(self.dimensions)?;
        self.reset.check(self.dimensions)?;
        Ok(())
    }
    pub(super) fn store(&self,l:&mut Layer)->Result<()>{
        self.validate()?;
        let capture=l.metadata.get(LOCAL_CAPTURE).filter(|s|self.matches_capture(s)).cloned();
        detach(l)?;
        let data=serde_json::to_string(self).map_err(|_|BAD)?;
        l.metadata.insert(META.into(),data.into());
        if let Some(raw)=capture{l.metadata.insert(LOCAL_CAPTURE.into(),raw);}
        Ok(())
    }
    fn matches_capture(&self,raw:&str)->bool{
        raw.strip_prefix('"').and_then(|v|v.strip_suffix('"'))==Some(self.digest.as_str())
    }
    pub(super) fn remember_capture(&self,l:&mut Layer){
        l.metadata.insert(LOCAL_CAPTURE.into(),serde_json::json!(self.digest).to_string().into());
    }
    pub(super) fn local_capture(&self,l:&Layer)->bool{
        l.metadata.get(LOCAL_CAPTURE).is_some_and(|s|self.matches_capture(s))
    }
    pub(super) fn update(&mut self,s:&Source){
        self.format=s.format;self.dimensions=s.doc.dimensions();self.name=s.name.clone();
        self.digest=s.digest.clone();self.levels=s.levels;
    }
}
pub(super) fn hash(data:&[u8],ctx:&Context)->Result<String>{
    let mut h=Sha256::new();
    for part in data.chunks(256<<10){ctx.checkpoint()?;h.update(part);}
    Ok(format!("{:x}",h.finalize()))
}
pub(super) fn unique(d:&Document)->String{
    static NEXT:AtomicU64=AtomicU64::new(1);
    loop{
        let mut h=Sha256::new();
        h.update(std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap_or_default().as_nanos().to_le_bytes());
        h.update(NEXT.fetch_add(1,Ordering::Relaxed).to_le_bytes());
        let id=format!("{:x}",h.finalize())[..32].to_owned();
        if !d.assets.contains_key(&format!("{PREFIX}{id}")){return id;}
    }
}
pub fn is_smart(l:&Layer)->bool{!l.group&&effect::smart(l)}
// A placed file and a layer selection can both be encoded as an MDS
// snapshot. Only the latter is eligible for an exact inverse expansion.
const LOCAL_CAPTURE:&str="mousedraw.smart.local-capture.v1";
pub(super) fn parse(l:&Layer)->Result<Object>{
    let raw=l.metadata.get(META).ok_or(MISS)?;
    if raw.len()>4096{return Err(BAD.into());}
    let o:Object=serde_json::from_str(raw).map_err(|_|BAD)?;
    o.validate()?;Ok(o)
}
pub(super) fn detach(l:&mut Layer)->Result<()>{
    l.metadata.remove(META);
    l.metadata.remove(LOCAL_CAPTURE);
    if let Some(raw)=l.metadata.get(effect::OLD_ROW)&&raw.contains("\"smart\""){
        if raw.len()>8<<20{return Err(BAD.into());}
        let mut root:serde_json::Value=serde_json::from_str(raw).map_err(|_|BAD)?;
        if root.as_object_mut().ok_or(BAD)?.remove("smart").is_some(){
            l.metadata.insert(effect::OLD_ROW.into(),root.to_string().into());
        }
    }
    l.metadata.remove("psd.tagged");
    Ok(())
}
pub fn info(doc:&Document,id:u64)->Result<Object>{
    let l=doc.layer(id).ok_or(MISS)?;
    if !is_smart(l){return Err(MISS.into());}
    if !l.metadata.contains_key(META){return Err(LEGACY.into());}
    let item=parse(l)?;
    let data=doc.assets.get(&item.key()).ok_or(BAD)?;
    if data.len()>MAX_SOURCE{return Err(BAD.into());}
    // Geometry previews call info() per frame. Avoid scanning sensor IFDs
    // here. source() verifies the full type, digest and dimensions on a worker.
    let header=Format::header(data);
    let possible=header==Some(item.format)
        ||(item.format==Format::Mds&&header==Some(Format::Mdraw))
        ||(item.format==Format::Raw&&data.len()>=8&&matches!(header,None|Some(Format::Tif)));
    if !possible{return Err(BAD.into());}
    Ok(item)
}
pub fn prune(d:&mut Document){
    let mut keep=BTreeSet::new();
    for l in &d.layers{
        if l.metadata.contains_key(META){
            let Ok(item)=parse(l)else{return;};
            keep.insert(item.key());
        }
    }
    d.assets.retain(|k,_|!k.starts_with(PREFIX)||keep.contains(k));
}
pub struct Source{
    pub doc:Document,
    pub name:String,
    pub format:Format,
    pub digest:String,
    pub warnings:Vec<String>,
    pub(super) bytes:Arc<[u8]>,
    pub(super) levels:u8,
}
fn levels(d:&Document)->Result<u8>{
    let mut depth=1;
    for l in d.layers.iter().filter(|l|is_smart(l)){
        let n=if l.metadata.contains_key(META){parse(l)?.levels}else{1};
        depth=depth.max(n.saturating_add(1));
    }
    if depth>MAX_DEPTH{return Err(LEVEL.into());}
    Ok(depth)
}
pub(super) fn decode(data:&[u8],budget:usize,ctx:&Context)->Result<io::Imported>{
    if data.len()<8{return Err(BAD.into());}
    if data.starts_with(b"MDS\x1a0001")||data.starts_with(b"MDRAW001"){
        let old=io::legacy_originals::object(data,budget,ctx)?;
        return Ok(io::Imported{doc:old.doc,warnings:old.warnings});
    }
    let imported=io::from_bytes(data,budget,ctx)?;
    if data.starts_with(mds::MAGIC)&&!imported.warnings.is_empty(){
        return Err("该内嵌工程需清理精修记录，请另存清理后的独立副本再置入".into());
    }
    Ok(imported)
}
impl Source{
    pub fn from_document(doc:Document,name:&str,budget:usize,ctx:&Context)->Result<Self>{
        doc.validate()?;
        io::legacy_originals::check_snapshot(None,&doc,budget,ctx)?;
        let levels=levels(&doc)?;
        let bytes=mds::encode_embedded_with_limit(&doc,MAX_SOURCE,budget,ctx)?;
        let digest=hash(&bytes,ctx)?;
        Ok(Self{doc,levels,name:title(name),format:Format::Mds,digest,bytes:bytes.into(),warnings:vec![]})
    }
    pub fn open(path:&Path,budget:usize,ctx:&Context)->Result<Self>{
        ctx.checkpoint()?;
        if !path.is_absolute(){return Err("请使用文件选择器指定原稿".into());}
        let mut input=File::open(path).map_err(|_|"无法打开原稿，请重新定位文件")?;
        let before=input.metadata().map_err(|_|BAD)?;
        if !before.is_file()||before.len()<8{return Err("请选择普通工程或图片文件".into());}
        let mut head=[0;8];
        input.read_exact(&mut head).map_err(|_|BAD)?;
        let name=path.file_stem().and_then(|s|s.to_str()).map_or_else(||"智能对象".into(),title);
        let mut s=if head==*mds::MAGIC||head.starts_with(b"MDS")||head.starts_with(b"MDRAW"){
            // Discard obsolete append-only records and previous revisions.
            let loaded=io::open(path,budget-budget/3,ctx)?;
            let reserve=memory(&loaded.doc,budget,ctx)?;
            let mut s=Self::from_document(loaded.doc,&name,budget.saturating_sub(reserve),ctx)?;
            s.warnings=loaded.warnings;s
        }else{
            let len=usize::try_from(before.len()).map_err(|_|LIMIT)?;
            if len>(budget/3).min(MAX_SOURCE){return Err(LIMIT.into());}
            let mut bytes=vec![0u8;len];
            bytes[..8].copy_from_slice(&head);
            for part in bytes[8..].chunks_mut(256<<10){
                ctx.checkpoint()?;
                input.read_exact(part).map_err(|_|"原稿读取未完成")?;
            }
            let s=Self::from_bytes(bytes.into(),&name,budget,ctx)?;
            if s.format==Format::Tif&&path.extension().and_then(|v|v.to_str()).is_some_and(io::camera::extension){
                return Err("无法确认相机原稿，已停止置入，避免将内嵌预览作为普通 TIFF".into());
            }
            s
        };
        let after=std::fs::metadata(path).map_err(|_|BAD)?;
        if after.len()!=before.len()||before.modified().ok()!=after.modified().ok(){
            return Err("读取期间源文件发生变化，请重试".into());
        }
        s.name=title(&s.name);
        ctx.checkpoint()?;
        Ok(s)
    }
    pub fn from_bytes(data:Arc<[u8]>,name:&str,budget:usize,ctx:&Context)->Result<Self>{
        Self::read_bytes(data,name,budget,ctx,None)
    }
    fn read_bytes(data:Arc<[u8]>,name:&str,budget:usize,ctx:&Context,expected:Option<&Object>)->Result<Self>{
        ctx.checkpoint()?;
        if data.len()>MAX_SOURCE{return Err(LIMIT.into());}
        let free=budget.checked_sub(data.len()).ok_or(LIMIT)?;
        let digest=hash(&data,ctx)?;
        // Reject a damaged object before opening the image or its document.
        if expected.is_some_and(|item|item.digest!=digest){return Err(BAD.into());}
        let format=Format::detect(&data).ok_or("请选择支持的图片或工程文件")?;
        if let Some(item)=expected{
            let prior=matches!((item.format,format),(Format::Tif,Format::Raw)|(Format::Mds,Format::Mdraw));
            if item.format!=format&&!prior{return Err(BAD.into());}
        }else if data.starts_with(mds::MAGIC){
            io::legacy_originals::embedded(&data,free,ctx)?;
        }
        let mut loaded=decode(&data,free,ctx)?;
        // Decoders can retain an untouched copy of their input. Reuse the
        // parent's Arc for that exact attachment, including within a child
        // editor. Never substitute bytes into a nested MDS snapshot.
        let key=match format{
            Format::Mds|Format::Mdraw=>None,
            Format::Psd|Format::Psb=>Some(io::photoshop::ORIGINAL_KEY),
            Format::Svg=>Some("interchange.svg"),
            _=>Some(io::ORIGINAL_KEY),
        };
        if let Some(key)=key&&let Some(embedded)=loaded.doc.assets.get_mut(key)
            &&embedded.len()==data.len()&&!Arc::ptr_eq(embedded,&data){
            for (a,b) in embedded.chunks(256<<10).zip(data.chunks(256<<10)){
                ctx.checkpoint()?;
                if a!=b{return Err(BAD.into());}
            }
            *embedded=data.clone();
        }
        let levels=levels(&loaded.doc)?;
        Ok(Self{doc:loaded.doc,name:title(name),format,digest,warnings:loaded.warnings,bytes:data,levels})
    }
    pub fn into_document(self)->Document{self.doc}
    pub fn size(&self)->Coord{self.doc.dimensions()}
    pub(super) fn item(&self,d:&Document,matrix:Matrix,linked:bool)->Object{
        Object{id:unique(d),name:self.name.clone(),format:self.format,dimensions:self.size(),matrix,reset:matrix,
            digest:self.digest.clone(),linked,levels:self.levels,variant:None}
    }
    pub(super) fn resident(&self,budget:usize,ctx:&Context)->Result<usize>{
        let own=if self.doc.assets.values().any(|v|Arc::ptr_eq(v,&self.bytes)){0}else{self.bytes.len()};
        Ok(memory(&self.doc,budget.saturating_sub(own),ctx)?.saturating_add(own))
    }
    pub(super) fn composite(&self,budget:usize,ctx:&Context)->Result<(Tiles,usize)>{
        let free=budget.checked_sub(self.resident(budget,ctx)?).ok_or(LIMIT)?;
        if let Some(t)=io::direct(&self.doc,true){return Ok((t.clone(),free));}
        let pixels=io::flatten(&self.doc,true,free,ctx)?;
        let free=free.checked_sub(pixels.len()*PAGE).ok_or(LIMIT)?;
        Ok((pixels,free))
    }
}
pub fn source(d:&Document,id:u64,budget:usize,ctx:&Context)->Result<Source>{
    let item=info(d,id)?;
    read_source(d,&item,budget,ctx)
}
fn read_source(d:&Document,item:&Object,budget:usize,ctx:&Context)->Result<Source>{
    let data=d.assets.get(&item.key()).ok_or(BAD)?;
    let s=Source::read_bytes(data.clone(),&item.name,budget,ctx,Some(item))?;
    // Foreign Photoshop sources need not declare the depth of their children.
    // The decoder has checked each discovered child against MAX_DEPTH above.
    let foreign=matches!(item.format,Format::Psd|Format::Psb);
    if s.size()!=item.dimensions||(!foreign&&s.levels!=item.levels){return Err(BAD.into());}
    Ok(s)
}
pub fn export_bytes(d:&Document,id:u64,budget:usize,ctx:&Context)->Result<(String,Arc<[u8]>)>{
    let item=info(d,id)?;
    // Validate both the declared format and the complete embedded document.
    let checked=read_source(d,&item,budget,ctx)?;
    if checked.bytes.starts_with(mds::MAGIC){
        io::legacy_originals::embedded(&checked.bytes,budget,ctx)?;
    }
    let ext=original::extension(checked.format,&checked.bytes)?;
    Ok((original::filename(&item.name,ext),checked.bytes))
}
