//! All catalog and interchange I/O runs on workers. A selected file is
//! previewed first. Only an explicit save or import modifies the catalog.
use super::*;
use mousedraw_psd::asl;
use mousedraw_workset::Context as Worker;
use serde::{Serialize,Deserialize};
use sha2::{Sha256,Digest};
use std::{fs::{self,File,OpenOptions},io::{Read,Write},path::{Path,PathBuf}};
const MAX_BATCH:usize=64<<20;
const MAX_CATALOG:usize=96<<20;
const TOO_BIG:&str="样式数据超过容量，请减少数量或图案尺寸";
pub(super) type Signature=Option<[u8;32]>;

pub(super) fn bounded(path:&Path,limit:usize)->Result<Vec<u8>,String>{
    let file=File::open(path).map_err(|e|format!("无法打开样式文件，{e}"))?;
    let metadata=file.metadata().map_err(|e|e.to_string())?;
    if !metadata.is_file()||metadata.len()>limit as u64{return Err(TOO_BIG.into())}
    let mut data=Vec::with_capacity(metadata.len()as usize);
    file.take(limit as u64+1).read_to_end(&mut data).map_err(|e|e.to_string())?;
    if data.is_empty(){return Err("样式文件为空".into())}
    if data.len()>limit{return Err(TOO_BIG.into())}
    Ok(data)
}
struct Capped{data:Vec<u8>,limit:usize}
impl Write for Capped{
    fn write(&mut self,b:&[u8])->std::io::Result<usize>{
        if self.data.len().saturating_add(b.len())>self.limit{return Err(std::io::Error::other(TOO_BIG))}
        self.data.extend_from_slice(b);Ok(b.len())
    }
    fn flush(&mut self)->std::io::Result<()>{Ok(())}
}
fn json(value:&impl Serialize,limit:usize)->Result<Vec<u8>,String>{
    let mut w=Capped{data:vec![],limit};
    serde_json::to_writer(&mut w,value).map_err(|e|e.to_string())?;
    Ok(w.data)
}
fn current(file:&Path,limit:usize)->Result<Option<Vec<u8>>,String>{
    if !file.try_exists().map_err(|e|e.to_string())?{return Ok(None)}
    bounded(file,limit).map(Some)
}
fn sign(bytes:&[u8])->[u8;32]{Sha256::digest(bytes).into()}
fn catalog(path:&Path)->Result<PathBuf,String>{
    if !path.is_absolute(){return Err("尚未选择本机数据目录，可试用和导出样式".into())}
    Ok(path.join("layer-styles-v1.json"))
}
pub(super) fn load(path:&Path,budget:usize,ctx:&Worker)->Result<(Book,Signature),String>{
    let file=catalog(path)?;
    let Some(bytes)=current(&file,MAX_CATALOG.min(budget/3))?else{return Ok((Book::default(),None))};
    ctx.checkpoint()?;
    #[derive(Deserialize)]
    struct Header{version:u32,revision:u64}
    let h:Header=serde_json::from_slice(&bytes).map_err(|_|"本机样式库索引无效，未改动原文件")?;
    if h.version!=1||h.revision==0{return Err("无法打开此版本的样式库".into())}
    let book:Book=serde_json::from_slice(&bytes).map_err(|e|format!("样式库数据无效，{e}"))?;
    book.check()?;ctx.checkpoint()?;
    Ok((book,Some(sign(&bytes))))
}
pub(super) fn save(path:&Path,mut book:Book,previous:Signature,budget:usize,ctx:&Worker)->Result<(Book,Signature),String>{
    let file=catalog(path)?;
    book.check()?;
    book.revision=book.revision.checked_add(1).ok_or("样式库版本超出范围")?;
    let limit=MAX_CATALOG.min(budget/3);
    let bytes=json(&book,limit)?;
    ctx.checkpoint()?;
    fs::create_dir_all(path).map_err(|e|e.to_string())?;
    let lock=OpenOptions::new().create(true).truncate(false).read(true).write(true)
        .open(path.join("layer-styles.lock")).map_err(|e|e.to_string())?;
    mousedraw_workset::try_lock_exclusive(&lock).map_err(|_|"样式库正由其他窗口写入，请稍后重试")?;
    if current(&file,limit)?.as_deref().map(sign)!=previous{return Err("样式库已在其他窗口中更改，请重新打开后再保存".into())}
    let mut temp=tempfile::NamedTempFile::new_in(path).map_err(|e|e.to_string())?;
    temp.write_all(&bytes).map_err(|e|e.to_string())?;
    temp.as_file().sync_all().map_err(|e|e.to_string())?;
    ctx.checkpoint()?;
    if previous.is_some(){temp.persist(file).map_err(|e|e.error.to_string())?;}
    else{temp.persist_noclobber(file).map_err(|e|e.error.to_string())?;}
    Ok((book,Some(sign(&bytes))))
}
#[derive(Serialize)]
struct Out<'a>{
    version:u32,name:&'a str,draft:&'a Draft,
    #[serde(skip_serializing_if="Option::is_none")]part:Option<Part>,
}
pub(super) fn encode_one(item:&Preset)->Result<Vec<u8>,String>{
    item.validate()?;
    json(&Out{version:1,name:&item.name,draft:&item.draft,part:(item.part!=Part::Full).then_some(item.part)},fx::MAX_BYTES)
}
pub(super) fn decode_one(bytes:&[u8])->Result<Preset,String>{
    if bytes.len()>fx::MAX_BYTES{return Err("MDSTYLE 文件不能超过 24 MiB".into())}
    #[derive(Deserialize)]
    struct In{version:Option<u32>,name:String,draft:Draft,#[serde(default)]part:Part}
    let value:In=serde_json::from_slice(bytes).map_err(|e|format!("MDSTYLE 预设无效，{e}"))?;
    if value.version.is_some_and(|v|v!=1){return Err("目前支持第 1 版 MDSTYLE 预设".into())}
    let item=Preset::new(&value.name,&value.draft,value.part)?;
    item.validate()?;Ok(item)
}
pub(super) struct Import{
    pub rows:Vec<Preset>,pub folder:String,pub warnings:Vec<String>,
}
fn decode(bytes:&[u8],budget:usize,ctx:&Worker)->Result<(Vec<Preset>,Vec<String>),String>{
    if bytes.starts_with(b"\0\x028BSL"){
        let (entries,warnings)=asl::decode_parts(bytes,budget,ctx)?;
        let mut rows=Vec::with_capacity(entries.len());
        for (e,part)in entries{
            ctx.checkpoint()?;
            let part=match part{asl::Part::Full=>Part::Full,asl::Part::Effects=>Part::Effects,asl::Part::Blend=>Part::Blend};
            let draft=Draft{style:e.style,opacity:e.opacity,fill:e.fill,blend:e.blend};
            let item=Preset::new(&e.name,&draft,part)?;item.validate()?;rows.push(item);
        }
        Ok((rows,warnings))
    }else{Ok((vec![decode_one(bytes.strip_prefix(&[239,187,191]).unwrap_or(bytes))?],vec![]))}
}
pub(super) fn import(paths:Vec<PathBuf>,budget:usize,ctx:&Worker)->Result<Import,String>{
    if !(1..=128).contains(&paths.len()){return Err("一次可选择 1 至 128 个样式文件".into())}
    let folder=if paths.len()==1{folder(paths[0].file_stem().and_then(|v|v.to_str()).unwrap_or(HOME))}
        else{"导入的样式".into()};
    let mut result=Import{rows:vec![],folder,warnings:vec![]};
    let mut left=MAX_BATCH.min(budget/2);
    let mut decoded=0;
    for path in paths{
        ctx.checkpoint()?;
        let name=text(path.file_name().and_then(|n|n.to_str()).unwrap_or("样式文件"),72);
        let bytes=match bounded(&path,left){Ok(bytes)=>bytes,Err(e)=>{result.warnings.push(format!("{name} · {e}"));continue}};
        left-=bytes.len();
        match decode(&bytes,budget.saturating_sub(decoded+bytes.len()),ctx){
            Ok((rows,warnings))=>{
                result.warnings.extend(warnings.into_iter().take(32));
                for mut row in rows{
                    if result.rows.len()>=512{return Err("一次最多载入 512 项样式".into())}
                    decoded+=json(&row,fx::MAX_BYTES)?.len();
                    if decoded>MAX_CATALOG.min(budget/2){return Err(TOO_BIG.into())}
                    row.id=format!("file.{}",result.rows.len());row.folder=result.folder.clone();
                    result.rows.push(row);
                }
            }
            Err(e)=>result.warnings.push(format!("{name} · {e}")),
        }
    }
    ctx.checkpoint()?;
    if result.rows.is_empty(){return Err(result.warnings.into_iter().take(2).collect::<Vec<_>>().join("。"))}
    Ok(result)
}
#[derive(Clone,Copy,PartialEq,Eq)]
pub(super) enum Format{Native,Asl}
impl Format{
    pub fn suffix(self)->&'static str{match self{Self::Native=>"mdstyle",Self::Asl=>"asl"}}
    pub fn name(self,rows:&[Preset])->String{
        let title=if rows.len()==1{&rows[0].name}else{"图层样式"};
        let base=title.replace(['/', '\\', ':', '|','<','>','?','*','"'],"_");
        format!("{base}.{}",self.suffix())
    }
}
pub(super) fn export(mut file:PathBuf,format:Format,rows:&[Preset],budget:usize,ctx:&Worker)->Result<PathBuf,String>{
    if !file.is_absolute(){return Err("请选择导出位置".into())}
    if file.extension().is_none(){file.set_extension(format.suffix());}
    if !file.extension().is_some_and(|v|v.eq_ignore_ascii_case(format.suffix())){return Err("文件扩展名与所选格式不一致".into())}
    if rows.is_empty()||rows.len()>512||format==Format::Native&&rows.len()!=1{return Err("请选择单个 MDSTYLE 或至多 512 项 ASL 样式".into())}
    ctx.checkpoint()?;
    let bytes=if format==Format::Native{encode_one(&rows[0])?}else{
        let entries=rows.iter().enumerate().map(|(i,row)|{
            let d=&row.draft;
            let e=asl::Entry{name:row.name.clone(),id:format!("mousedraw-{}",i+1),style:d.style.clone(),
                opacity:d.opacity,fill:d.fill,blend:d.blend};
            (e,match row.part{Part::Full=>asl::Part::Full,Part::Blend=>asl::Part::Blend,Part::Effects=>asl::Part::Effects})
        }).collect::<Vec<_>>();
        asl::encode_parts(&entries,budget,ctx)?
    };
    let parent=file.parent().ok_or("请选择保存目录")?;
    let mut temp=tempfile::NamedTempFile::new_in(parent).map_err(|e|e.to_string())?;
    temp.write_all(&bytes).map_err(|e|e.to_string())?;
    temp.as_file().sync_all().map_err(|e|e.to_string())?;
    ctx.checkpoint()?;
    temp.persist_noclobber(&file).map_err(|e|format!("导出失败，未覆盖同名文件（{}）",e.error))?;
    Ok(file)
}
