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

#[derive(Clone,Copy,Debug,PartialEq,Eq)]
pub enum Attachment{Document,Photoshop,Svg}
impl Attachment{
    pub const ALL:[Self;3]=[Self::Document,Self::Photoshop,Self::Svg];
    fn key(self)->&'static str{
        match self{Self::Document=>io::ORIGINAL_KEY,Self::Photoshop=>io::photoshop::ORIGINAL_KEY,Self::Svg=>SVG}
    }
    pub fn present(self,d:&Document)->bool{
        d.assets.get(self.key()).is_some_and(|v|(8..=MAX_ARCHIVE).contains(&v.len()))
    }
    fn accepts(self,format:Format)->bool{
        match self{
            Self::Document=>matches!(format,Format::Png|Format::Jpg|Format::Tif|Format::Raw|Format::Clip
                |Format::Gif|Format::Webp|Format::Bmp|Format::Ora),
            Self::Photoshop=>matches!(format,Format::Psd|Format::Psb),
            Self::Svg=>format==Format::Svg,
        }
    }
}
/// Only a presence check. Decoding, hashing and name selection run on a worker.
pub fn has_original(d:&Document)->bool{Attachment::ALL.into_iter().any(|k|k.present(d))}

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
    let bytes=d.assets.get(slot.key()).ok_or(EMPTY)?;
    let format=Format::detect(bytes).filter(|f|slot.accepts(*f)).ok_or(DAMAGED)?;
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
        let n=object["source"].as_u64().ok_or(BAD)?;
        let plane=d.planes.get(&format!("mds1.plane.{n}")).ok_or(BAD)?;
        let raw=clipboard::encode(PixelFormat::Png,d.dimensions(),d.depth,plane,budget/2,ctx)?;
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
