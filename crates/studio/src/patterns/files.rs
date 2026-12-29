//! Read selected pattern files into a staging area. Format selection is by
//! the actual signature so a GIMP and a Photoshop .pat can coexist.
use super::*;
use std::io::{Read,Write};
use mousedraw_fill::{Swatch,Work};
use mousedraw_psd::pat;
const UNKNOWN:&str="请选择 Photoshop PAT、GIMP PAT、PNG、JPEG 或 WebP 图案";
const MAX:usize=512<<20;
fn label(path:&Path)->String{
    let s=store::clean(path.file_stem().and_then(|s|s.to_str()).unwrap_or(""),150);
    if s.is_empty(){"图案".into()}else{s}
}
pub(super) fn write_gimp(mut out:impl Write,p:&Pattern,ctx:&Worker)->Result<(),String>{
    store::valid([p.width,p.height])?;
    let name=store::clean(&p.name,150);
    let mut bytes=Vec::with_capacity(p.width as usize*4+1024);
    for n in [25+name.len()as u32,1,p.width,p.height,4]{bytes.extend_from_slice(&n.to_be_bytes());}
    bytes.extend_from_slice(b"GPAT");bytes.extend_from_slice(name.as_bytes());bytes.push(0);
    out.write_all(&bytes).map_err(|e|e.to_string())?;
    for y in 0..p.height{
        if y%32==0{ctx.checkpoint()?}
        bytes.clear();
        for x in (0..p.width).step_by(SIDE){
            for &c in p.pixels.row(x,y,p.width){bytes.extend_from_slice(&canvas::rgba8(c));}
        }
        out.write_all(&bytes).map_err(|e|e.to_string())?;
    }
    Ok(())
}
#[derive(Default)]
pub(super) struct Pack{pub entries:Vec<Pattern>,pub folder:String,pub warnings:Vec<String>}
pub(super) fn parse(data:&[u8],name:String,budget:usize,ctx:&Worker)->Result<Pack,String>{
    let mut list=Pack{folder:store::clean(&name,48),..Pack::default()};
    let memory=budget.checked_sub(data.len()).ok_or(store::LIMIT)?;
    if data.starts_with(b"8BPT")||data.get(20..24)==Some(&b"GPAT"[..]){
        let mut work=Work::new(ctx,memory);
        let (entries,warnings)=pat::decode_with_warnings(data,&mut work)?;
        list.warnings=warnings;
        for (mut desc,pixels)in entries{
            store::valid([desc.width,desc.height])?;
            if desc.name.is_empty(){desc.name=name.clone()}
            list.entries.push(Pattern{width:desc.width,height:desc.height,name:desc.name,pixels});
        }
    }else if data.starts_with(b"\x89PNG\r\n\x1a\n")||data.starts_with(&[255,216,255])
        ||data.starts_with(b"RIFF")&&data.get(8..12)==Some(&b"WEBP"[..]){
        let loaded=mousedraw_interchange::from_bytes(data,memory,ctx)?;
        store::valid(loaded.doc.dimensions())?;
        let p=&loaded.doc;
        // Raster import activates a fresh paint layer above the bitmap.
        // The direct composite keeps hidden RGB and shares its sparse pages.
        let pixels=mousedraw_interchange::flatten(p,false,memory,ctx)?;
        list.entries.push(Pattern{width:p.width,height:p.height,pixels,name});
        list.warnings=loaded.warnings;
    }else{return Err(UNKNOWN.into())}
    if list.entries.is_empty(){return Err("没有可载入的图案".into())}
    Ok(list)
}
pub(super) fn load(paths:Vec<PathBuf>,budget:usize,ctx:&Worker)->Result<Pack,String>{
    if !(1..=128).contains(&paths.len()){return Err("一次请选择 1 至 128 个图案文件".into())}
    let mut pack=Pack::default();let mut left=budget;
    for path in paths{
        ctx.checkpoint()?;
        let name=label(&path);
        let file=std::fs::File::open(&path).map_err(|e|format!("无法打开 {name}，{e}"))?;
        let meta=file.metadata().map_err(|e|e.to_string())?;
        let limit=left.min(MAX);
        if !meta.is_file()||meta.len()==0||meta.len()>limit as u64{return Err(store::LIMIT.into())}
        let mut bytes=Vec::with_capacity(meta.len()as usize);
        file.take(limit as u64+1).read_to_end(&mut bytes).map_err(|e|e.to_string())?;
        if bytes.len()!=meta.len()as usize{return Err("图案文件在载入过程中发生变化".into())}
        let mut loaded=parse(&bytes,name,left,ctx)?;
        if pack.entries.len()+loaded.entries.len()>512{return Err("一次最多载入 512 个图案".into())}
        for p in &loaded.entries{left=left.checked_sub(store::resident(p)).ok_or(store::LIMIT)?;}
        if pack.entries.is_empty(){pack.folder=loaded.folder}
        pack.entries.append(&mut loaded.entries);pack.warnings.append(&mut loaded.warnings);
    }
    Ok(pack)
}

#[derive(Clone,Copy,Default,PartialEq,Eq)]
pub(super) enum Format{#[default]Photoshop,Gimp,Png}
impl Format{
    pub const ALL:[Self;3]=[Self::Photoshop,Self::Gimp,Self::Png];
    pub fn name(self)->&'static str{match self{Self::Photoshop=>"Photoshop PAT",Self::Gimp=>"GIMP PAT · 8 位",Self::Png=>"PNG · 16 位"}}
    pub fn suffix(self)->&'static str{if self==Self::Png{"png"}else{"pat"}}
    pub fn filename(self,rows:&[Pattern])->String{
        let title=if rows.len()==1{rows[0].name.as_str()}else{"MouseDraw 图案"};
        let clean=store::clean(title,100).replace(['/', '\\', ':','?','*','|','<','>','"'],"_");
        let base=clean.trim_matches([' ','.']);
        format!("{}.{}",if base.is_empty(){"图案"}else{base},self.suffix())
    }
}
pub(super) fn save(mut path:PathBuf,format:Format,items:&[Pattern],budget:usize,ctx:&Worker)->Result<PathBuf,String>{
    if !(1..=512).contains(&items.len())||format!=Format::Photoshop&&items.len()!=1{return Err("多选导出支持 1 至 512 个 Photoshop PAT 图案".into())}
    if path.extension().is_none(){path.set_extension(format.suffix());}
    if !path.extension().is_some_and(|e|e.eq_ignore_ascii_case(format.suffix())){return Err("扩展名与选定的图案格式不一致".into())}
    let dir=path.parent().filter(|d|d.is_absolute()).ok_or("请选择图案保存位置")?;
    for p in items{store::valid([p.width,p.height])?}
    let mut temp=tempfile::NamedTempFile::new_in(dir).map_err(|e|e.to_string())?;
    match format{
        Format::Photoshop=>{
            let tiles=items.iter().map(|p|(Swatch::new(p.name.clone(),[p.width,p.height]),p.pixels.clone())).collect::<Vec<_>>();
            let data=pat::encode(&tiles,&mut Work::new(ctx,budget))?;
            temp.write_all(&data).map_err(|e|e.to_string())?;
        }
        Format::Gimp=>write_gimp(&mut temp,&items[0],ctx)?,
        Format::Png=>{
            let p=&items[0];let mut doc=Document::new(p.width,p.height,canvas::Depth::Sixteen)?;
            doc.paper=None;doc.active_mut().pixels=p.pixels.clone();
            mousedraw_output::png(temp.as_file_mut(),&doc,true,budget,ctx)?;
        }
    }
    temp.as_file().sync_all().map_err(|e|e.to_string())?;ctx.checkpoint()?;
    temp.persist_noclobber(&path).map_err(|e|format!("无法导出，已有同名文件不会被覆盖（{}）",e.error))?;
    Ok(path)
}
