//! Explicit, read-only access to known imported originals. Never interpret
//! an attachment key, a suggested filename, or a stored link as a path.
use super::*;
use io::camera;
#[cfg(test)]
mod tests;

const EMPTY:&str="工程内没有可取回的源文件。可导出当前图像，或查找导入时另存的原件。";
const DAMAGED:&str="无法确认内嵌原件的格式或完整性。已保留工程数据，未写出文件。";
const MAX_ARCHIVE:usize=128*MIB;
const SVG:&str="interchange.svg";
// A user-placed, non-native file is already part of the parent. When an
// importer returned pixels only, editing the object would otherwise replace
// that one file with a new MDS containing just the edited pixels.
const PLACED:&str="mousedraw.smart.placed-original.v1";

#[derive(Serialize,Deserialize)]
#[serde(deny_unknown_fields)]
struct PlacedFile{
    format:Format,
    size:u64,
    digest:String,
}

#[derive(Clone,Copy,Debug,PartialEq,Eq)]
pub enum Attachment{Document,Photoshop,Svg,NativeCrop,LegacyCrop,Reference(u8),Placed}
impl Attachment{
    /// Fixed slots. Legacy records have document-specific ordinals.
    pub const ALL:[Self;5]=[Self::Document,Self::Photoshop,Self::Svg,Self::NativeCrop,Self::Placed];
    fn key(self)->Option<&'static str>{
        match self{
            Self::Document=>Some(io::ORIGINAL_KEY),Self::Photoshop=>Some(io::photoshop::ORIGINAL_KEY),
            Self::Svg=>Some(SVG),Self::NativeCrop=>Some(CROP_SOURCE),
            Self::Placed=>Some(PLACED),
            Self::LegacyCrop|Self::Reference(_)=>None,
        }
    }
    pub fn present(self,d:&Document)->bool{
        match self{
            Self::NativeCrop=>d.assets.contains_key(CROP_SOURCE)&&d.metadata.contains_key(CROP_SOURCE),
            Self::LegacyCrop=>has_legacy_crop(d),
            Self::Reference(i)=>i<64&&io::legacy_originals::hint(d).board,
            Self::Placed=>d.metadata.get(PLACED).is_some_and(|r|r.len()<=512)
                &&d.assets.get(PLACED).is_some_and(|v|(8..=MAX_SOURCE).contains(&v.len())),
            _=>self.key().and_then(|k|d.assets.get(k)).is_some_and(|v|(8..=MAX_ARCHIVE).contains(&v.len())),
        }
    }
    fn accepts(self,format:Format)->bool{
        match self{
            Self::Document=>matches!(format,Format::Png|Format::Jpg|Format::Tif|Format::Raw|Format::Clip
                |Format::Gif|Format::Webp|Format::Bmp|Format::Ora),
            Self::Photoshop=>matches!(format,Format::Psd|Format::Psb),
            Self::Svg=>format==Format::Svg,
            Self::Placed=>!matches!(format,Format::Mds|Format::Mdraw),
            Self::LegacyCrop|Self::NativeCrop=>false,
            Self::Reference(_)=>matches!(format,Format::Png|Format::Jpg|Format::Gif|Format::Webp|Format::Bmp),
        }
    }
}

/// Decode a placed file for editing. A normal projection or thumbnail never
/// creates a new attachment. Native sources keep only their checked current
/// revision: never embed the input archive or its previous revisions here.
pub fn edit_source(d:&Document,id:u64,budget:usize,ctx:&Context)->Result<(String,Document)>{
    let checked=source(d,id,budget,ctx)?;
    into_editor(checked,budget,ctx)
}

fn into_editor(s:Source,budget:usize,ctx:&Context)->Result<(String,Document)>{
    ctx.checkpoint()?;
    if matches!(s.format,Format::Mds|Format::Mdraw){return Ok((s.name,s.doc));}
    let key=match s.format{
        Format::Psd|Format::Psb=>io::photoshop::ORIGINAL_KEY,
        Format::Svg=>SVG,
        _=>io::ORIGINAL_KEY,
    };
    if let Some(existing)=s.doc.assets.get(key){
        // The decoder verified the bytes and interned this exact Arc.
        if !Arc::ptr_eq(existing,&s.bytes){return Err(DAMAGED.into());}
        return Ok((s.name,s.doc));
    }
    let mut doc=s.doc;
    if doc.assets.contains_key(PLACED)||doc.metadata.contains_key(PLACED){return Err(DAMAGED.into());}
    let record=PlacedFile{format:s.format,size:s.bytes.len()as u64,digest:s.digest};
    doc.metadata.insert(PLACED.into(),serde_json::to_string(&record).map_err(|_|DAMAGED)?.into());
    doc.assets.insert(PLACED.into(),s.bytes);
    memory(&doc,budget,ctx)?;
    ctx.checkpoint()?;
    Ok((s.name,doc))
}
/// Only a presence check. Decoding, hashing and name selection run on a worker.
pub fn has_original(d:&Document)->bool{
    let old=io::legacy_originals::hint(d);
    old.crop||old.board||Attachment::ALL.into_iter().any(|k|k.present(d))
}

pub const CROP_SOURCE:&str="mousedraw.crop.original.v1";
pub fn has_legacy_crop(d:&Document)->bool{io::legacy_originals::hint(d).crop}

#[derive(Deserialize,Serialize)]
#[serde(deny_unknown_fields)]
struct CropRecord{
    offset:Option<[i32;2]>,
    // Native snapshots saved before this field used only the offset.
    checksum:Option<String>,
}

fn crop_checksum(bytes:&[u8],offset:Option<[i32;2]>,ctx:&Context)->Result<String>{
    let mut h=Sha256::new();
    h.update(b"mousedraw.crop.original.v1");
    h.update([u8::from(offset.is_some())]);
    for n in offset.into_iter().flatten(){h.update(n.to_le_bytes());}
    for part in bytes.chunks(256<<10){ctx.checkpoint()?;h.update(part);}
    ctx.checkpoint()?;
    Ok(format!("{:x}",h.finalize()))
}

/// Bind a just-encoded native crop to its integer placement before replacing
/// any state on the canvas. This detects swapped attachments, not authorship.
pub fn crop_record(bytes:&[u8],offset:Option<[i32;2]>,ctx:&Context)->Result<Arc<str>>{
    if !bytes.starts_with(mds::MAGIC){return Err(DAMAGED.into());}
    let checksum=Some(crop_checksum(bytes,offset,ctx)?);
    serde_json::to_string(&CropRecord{offset,checksum}).map(Arc::from).map_err(|_|DAMAGED.into())
}

fn native_crop<'a>(d:&'a Document,budget:usize,ctx:&Context)->Result<&'a Arc<[u8]>>{
    ctx.checkpoint()?;
    let raw=d.metadata.get(CROP_SOURCE).filter(|s|s.len()<=512).ok_or(DAMAGED)?;
    let record:CropRecord=serde_json::from_str(raw).map_err(|_|DAMAGED)?;
    let bytes=d.assets.get(CROP_SOURCE).ok_or(DAMAGED)?;
    if bytes.len()>budget{return Err(LIMIT.into());}
    if !bytes.starts_with(mds::MAGIC)||!raw.contains("\"offset\"")||
        record.offset.is_some_and(|a|a.iter().any(|v|v.unsigned_abs()>2*canvas::MAX_SIDE)){
        return Err(DAMAGED.into());
    }
    if let Some(checksum)=record.checksum
        && checksum!=crop_checksum(bytes,record.offset,ctx)?{
        return Err("裁剪前快照与当前工程记录不一致，已保留画布和附件。".into());
    }
    Ok(bytes)
}

fn decode_crop(data:&[u8],budget:usize,export:bool,ctx:&Context)->Result<Document>{
    if export{
        // Reject append history, uncommitted data and sensitive nested
        // fields before returning any byte-identical archive to the caller.
        io::legacy_originals::embedded(data,budget,ctx)?;
    }
    let mut reader=mds::Reader::new_with_limit(std::io::Cursor::new(data),budget)?;
    if export{
        let header=reader.summary();
        if header.has_preview||header.version.revision!=0{return Err(DAMAGED.into());}
    }
    let mut doc=reader.document(budget,ctx)?;
    drop(reader);
    if doc.assets.contains_key(CROP_SOURCE)||doc.metadata.contains_key(CROP_SOURCE){
        return Err("裁剪原稿含循环嵌套，已保留当前工程".into());
    }
    let warnings=io::guard_native(&mut doc,budget,ctx)?;
    if export&&!warnings.is_empty(){
        return Err("此快照含需要清理的记录，请先恢复到独立副本并另存。".into());
    }
    ctx.checkpoint()?;
    Ok(doc)
}

/// The newest native archive takes precedence. Never silently fall back to
/// an older revision if the native data is present but cannot be verified.
pub fn recover_crop(d:&Document,budget:usize,ctx:&Context)->Result<Document>{
    if d.assets.contains_key(CROP_SOURCE){
        return decode_crop(native_crop(d,budget,ctx)?,budget,false,ctx);
    }
    if d.metadata.contains_key(CROP_SOURCE){return Err("当前裁剪记录的原稿缺失，未替换为较早的旧版工程".into());}
    io::legacy_originals::crop(d,budget,ctx).map(|item|item.0)
}

fn photo_label(i:u8,name:&str)->String{
    let clean=filename(name,"png");
    let base=clean.strip_suffix(".png").unwrap_or("参考图");
    format!("参考图 {} · {base}",u16::from(i)+1)
}

/// Resolve the bounded list after a user request. Never advertise a raw
/// asset by key or expose a thumbnail as a full-resolution original.
pub fn original_choices(d:&Document,budget:usize,ctx:&Context)->Result<Vec<(Attachment,String)>>{
    ctx.checkpoint()?;
    let mut out=Vec::new();
    for (slot,label) in [
        (Attachment::Document,"原始图像或绘画文件"),
        (Attachment::Photoshop,"原始 Photoshop 文档"),
        (Attachment::Svg,"原始 SVG 轮廓"),
        (Attachment::Placed,"编辑智能对象前置入的原始文件"),
        (Attachment::NativeCrop,"当前工程裁剪或变形前的 MDS 2 快照")
    ]{
        if slot.present(d){out.push((slot,label.into()));}
    }
    let hint=io::legacy_originals::hint(d);
    if hint.crop||hint.board{
        let old=io::legacy_originals::list(d,budget,ctx)?;
        if old.crop{out.push((Attachment::LegacyCrop,"旧版裁剪前的工程".into()));}
        for (i,name) in old.photos.iter().enumerate(){
            let i=u8::try_from(i).map_err(|_|DAMAGED)?;
            out.push((Attachment::Reference(i),photo_label(i,name)));
        }
    }
    if out.is_empty(){return Err(EMPTY.into());}
    Ok(out)
}

#[derive(Clone,Copy,Debug,PartialEq,Eq)]
pub enum PayloadKind{
    /// The untouched file stored during document import.
    Original,
    /// The file inside the smart object, independent of placement.
    Object,
    /// Native content may have been compacted or edited in an inner tab.
    Project,
    /// A legacy object with a cached source plane and no file.
    Pixels,
    /// A checked, single-revision native archive predating the crop.
    NativeCrop,
    /// An intact legacy crop archive, before later edits.
    LegacyCrop,
    /// Full image saved by the old reference board.
    Reference,
}
pub struct Payload{
    pub name:String,
    pub data:Arc<[u8]>,
    pub kind:PayloadKind,
}

pub(super) fn extension(format:Format,data:&[u8])->Result<&'static str>{
    let ext=if format==Format::Raw{
        camera::detected_extension(data).filter(|v|camera::extension(v)).ok_or(DAMAGED)?
    }else{format.extension()};
    Ok(ext)
}
fn familiar(ext:&str)->bool{
    camera::extension(ext)||matches!(ext.to_ascii_lowercase().as_str(),"png"|"jpg"|"jpeg"|"tif"|"tiff"|"gif"|"webp"
        |"bmp"|"ora"|"svg"|"clip"|"psd"|"psb"|"mds"|"mdraw")
}
pub(super) fn filename(name:&str,ext:&str)->String{
    let name=title(name);
    let base=name.rsplit_once('.').filter(|(_,s)|familiar(s)).map_or(name.as_str(),|(s,_)|s);
    let stem=base.chars().filter(|c|!matches!(*c,'\u{061c}'|'\u{200b}'..='\u{200f}'|'\u{202a}'..='\u{202e}'
        |'\u{2066}'..='\u{2069}'|'\u{feff}')).collect::<String>();
    let mut safe=mousedraw_output::safe_name(&stem);
    let head=safe.split('.').next().unwrap_or("").trim_end().to_ascii_uppercase();
    if head.strip_prefix("COM").or_else(||head.strip_prefix("LPT")).is_some_and(|s|matches!(s,"¹"|"²"|"³")){
        safe.insert(0,'_');
    }
    format!("{safe}.{ext}")
}

fn validate(bytes:&[u8],budget:usize,ctx:&Context)->Result<()>{
    ctx.checkpoint()?;
    if bytes.len()>MAX_SOURCE||budget<2*MIB{return Err(LIMIT.into());}
    // This is deliberately a normal bounded parse, never a launch, a file
    // picker, an archive extraction to disk or a request to follow a link.
    drop(source::decode(bytes,budget,ctx)?);
    ctx.checkpoint()
}
fn roles(d:&Document,data:&[u8],format:Format,ctx:&Context)->Result<()>{
    const CONFLICT:&str="工程记录的原件与实际附件不一致，无法确认来源，未另存文件。";
    if let Some(report)=d.metadata.get(io::clip::REPORT){
        #[derive(Deserialize)]
        struct Clip{#[serde(rename="sourceEmbedded")]embedded:bool}
        if report.len()>MIB||!serde_json::from_str::<Clip>(report).is_ok_and(|c|c.embedded&&format==Format::Clip){
            return Err(CONFLICT.into());
        }
    }
    let mut hash=None;
    for layer in &d.layers{
        ctx.checkpoint()?;
        let points_to_source=layer.metadata.get("interchange.source").is_some_and(|key|
            key.len()<=128&&serde_json::from_str::<String>(key).is_ok_and(|k|k==io::ORIGINAL_KEY));
        if points_to_source&&format!=Format::Tif
            &&(layer.metadata.contains_key("interchange.tiff.samples.v1")||layer.metadata.contains_key("interchange.tiff.page")){
            return Err(CONFLICT.into());
        }
        if !layer.metadata.contains_key("interchange.camera.v1"){continue;}
        let Some(info)=camera::report(layer)else{return Err(CONFLICT.into());};
        if !info.embedded{continue;}
        if format!=Format::Raw{return Err(CONFLICT.into());}
        if hash.is_none(){hash=Some(source::hash(data,ctx)?);}
        let raw=serde_json::to_value(info).map_err(|_|DAMAGED)?;
        if raw["digest"].as_str()!=hash.as_deref(){return Err(CONFLICT.into());}
    }
    Ok(())
}

/// Recover a document-level original, regardless of which layer is active.
/// The source may include hidden pages, other layers and EXIF information.
pub fn extract_original(d:&Document,slot:Attachment,name:&str,budget:usize,ctx:&Context)->Result<Payload>{
    ctx.checkpoint()?;
    if !slot.present(d){return Err(EMPTY.into());}
    if slot==Attachment::NativeCrop{
        let data=native_crop(d,budget,ctx)?;
        drop(decode_crop(data,budget,true,ctx)?);
        let display=filename(name,"mds");
        let base=display.strip_suffix(".mds").ok_or(DAMAGED)?;
        return Ok(Payload{name:format!("{base} - 裁剪前快照.mds"),data:data.clone(),kind:PayloadKind::NativeCrop});
    }
    if slot==Attachment::LegacyCrop{
        let (_,data)=io::legacy_originals::crop(d,budget,ctx)?;
        let display=filename(name,"mds");
        let base=display.strip_suffix(".mds").ok_or(DAMAGED)?;
        return Ok(Payload{name:format!("{base} - 裁剪原稿.mds"),data,kind:PayloadKind::LegacyCrop});
    }
    if let Attachment::Reference(position)=slot{
        let (title,data)=io::legacy_originals::photo(d,position as usize,budget,ctx)?;
        let format=Format::detect(&data).filter(|f|slot.accepts(*f)).ok_or(DAMAGED)?;
        validate(&data,budget,ctx)?;
        let name=filename(&photo_label(position,&title),format.extension());
        return Ok(Payload{name,data,kind:PayloadKind::Reference});
    }
    let bytes=d.assets.get(slot.key().ok_or(EMPTY)?).ok_or(EMPTY)?;
    let format=Format::detect(bytes).filter(|f|slot.accepts(*f)).ok_or(DAMAGED)?;
    if slot==Attachment::Placed{
        let record:PlacedFile=serde_json::from_str(d.metadata.get(PLACED).ok_or(DAMAGED)?).map_err(|_|DAMAGED)?;
        if record.format!=format||record.size!=bytes.len()as u64||record.digest!=source::hash(bytes,ctx)?{
            return Err(DAMAGED.into());
        }
    }
    if slot==Attachment::Document{roles(d,bytes,format,ctx)?;}
    validate(bytes,budget,ctx)?;
    let ext=extension(format,bytes)?;
    let display=filename(name,ext);
    let stem=display.rsplit_once('.').ok_or(DAMAGED)?.0;
    Ok(Payload{name:format!("{stem} - 原件.{ext}"),data:bytes.clone(),kind:PayloadKind::Original})
}

fn compatible(declared:&str,format:Format,ext:&str)->bool{
    match format{
        Format::Jpg=>matches!(declared,"jpg"|"jpeg"),
        Format::Tif=>matches!(declared,"tif"|"tiff"),
        Format::Raw=>camera::extension(declared)&&(ext=="raw"||declared=="raw"||declared==ext),
        _=>declared==ext,
    }
}

fn legacy(d:&Document,l:&Layer,budget:usize,ctx:&Context)->Result<Payload>{
    use io::clipboard::{self,Format as PixelFormat};
    let row=l.metadata.get(effect::OLD_ROW).ok_or(MISS)?;
    if row.len()>8*MIB||row.len().saturating_mul(16)>budget/2{return Err(LIMIT.into());}
    let root:serde_json::Value=serde_json::from_str(row).map_err(|_|BAD)?;
    let object=root.get("smart").filter(|v|v.is_object()).ok_or(MISS)?;
    let developed=!object["develop"].is_null();
    if developed&&(!object["attachment"].is_null()||!object["linked"].is_null()){return Err(DAMAGED.into());}
    let record=if developed{&object["develop"]}else{object};
    if !developed&&record["attachment"].is_null(){
        let n=object["source"].as_u64().and_then(|v|usize::try_from(v).ok()).ok_or(BAD)?;
        drop(root);
        let cache=io::legacy_originals::expand_plane(d,n,budget,ctx)?;
        let free=budget.checked_sub(cache.retained).ok_or(LIMIT)?;
        let raw=clipboard::encode(PixelFormat::Png,cache.size,d.depth,&cache.pixels,free/2,ctx)?;
        return Ok(Payload{name:filename(&l.name,"png"),data:raw.into(),kind:PayloadKind::Pixels});
    }
    let index=record["attachment"].as_u64().ok_or(DAMAGED)?;
    let bytes=d.assets.get(&format!("mds1.asset.{index}")).filter(|b|b.len()<=MAX_SOURCE).ok_or(DAMAGED)?;
    let format=Format::detect(bytes).ok_or(DAMAGED)?;
    let valid=if developed{matches!(format,Format::Png|Format::Tif|Format::Raw)}
        else{matches!(format,Format::Mds|Format::Psd|Format::Psb|Format::Jpg|Format::Webp|Format::Png)};
    let ext=extension(format,bytes)?;
    let declared=record["format"].as_str().filter(|v|v.len()<=12).ok_or(DAMAGED)?.to_ascii_lowercase();
    if !valid||!compatible(&declared,format,ext){return Err(DAMAGED.into());}
    let name=filename(record["name"].as_str().unwrap_or(&l.name),ext);
    drop(root);
    io::legacy_originals::object_slot(d,usize::try_from(index).map_err(|_|DAMAGED)?,budget,ctx)?;
    if bytes.starts_with(mds::MAGIC){io::legacy_originals::embedded(bytes,budget,ctx)?;}
    validate(bytes,budget,ctx)?;
    Ok(Payload{name,data:bytes.clone(),kind:if format==Format::Mds{PayloadKind::Project}else{PayloadKind::Object}})
}

/// Export the active instance's source. Legacy develop attachments are
/// decoded only for validation, never migrated or re-rendered over the layer.
pub fn extract_content(d:&Document,id:u64,budget:usize,ctx:&Context)->Result<Payload>{
    ctx.checkpoint()?;
    let l=d.layer(id).filter(|l|is_smart(l)).ok_or(MISS)?;
    if !l.metadata.contains_key(META){return legacy(d,l,budget,ctx);}
    let (name,data)=export_bytes(d,id,budget,ctx)?;
    let kind=if name.ends_with(".mds"){PayloadKind::Project}else{PayloadKind::Object};
    Ok(Payload{name,data,kind})
}
