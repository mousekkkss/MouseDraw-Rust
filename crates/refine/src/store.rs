//! A read captures only immutable identities in this document. Writing a
//! draft from an earlier tab, load or edit cannot retarget a slot by number.
use super::*;
use guards::{ROOT_LIMIT,Work};
use mousedraw_canvas::tiles::TilesToken;
use std::io::{self,Write};

#[derive(Clone)]
pub(crate) struct Revision{
    size:[u32;2],
    root:Option<Arc<str>>,
    parts:Option<Arc<str>>,
    blank:Option<(u64,TilesToken)>,
    images:album::Index,
}
fn same(a:Option<&Arc<str>>,b:Option<&Arc<str>>)->bool{
    match (a,b){(None,None)=>true,(Some(a),Some(b))=>Arc::ptr_eq(a,b),_=>false}
}
impl Revision{
    fn capture(doc:&Document,images:album::Index)->Self{
        let root=doc.metadata.get(ROOT).cloned();
        let blank=if root.is_none(){doc.layers.first().map(|l|(l.id,l.pixels.token()))}else{None};
        Self{size:doc.dimensions(),root,parts:doc.metadata.get(PARTS).cloned(),blank,images}
    }
    fn matches(&self,doc:&Document)->bool{
        self.size==doc.dimensions()&&same(self.root.as_ref(),doc.metadata.get(ROOT))&&
            same(self.parts.as_ref(),doc.metadata.get(PARTS))&&self.images.matches(doc)&&
            self.blank.as_ref().is_none_or(|(id,token)|doc.layer(*id).is_some_and(|l|token.matches(&l.pixels)))
    }
}
fn present(doc:&Document)->bool{
    doc.metadata.get(ROOT).is_some_and(|v|v.contains("\"boxes\"")||v.contains("\"nai\"")||v.contains("\\u"))
}
fn root(doc:&Document,w:&mut Work<'_>)->Result<Value>{
    let Some(raw)=doc.metadata.get(ROOT)else{return Ok(json!({}));};
    let result=w.parse(raw,ROOT_LIMIT)?;
    guards::object(&result)?;
    if !result["extra"].is_null(){guards::object(&result["extra"])?;}
    Ok(result)
}
fn open(doc:&Document,w:&mut Work<'_>)->Result<Project>{
    if !present(doc){
        return Ok(Project{revision:Mutex::new(Some(Revision::capture(doc,album::Index::default()))),..Project::default()});
    }
    let mut manifest=root(doc,w)?;
    let mut reader=album::Reader::new(doc);
    let mut field=|key:&str|manifest.get_mut("extra").and_then(|s|s.get_mut(key)).map(Value::take).unwrap_or_default();
    let boxes=codec::frames(field("boxes"),doc.dimensions(),None,&mut reader,w)?;
    let board=codec::board(field("nai"),&mut reader,w)?;
    if !reader.images.is_empty(){
        album::check_catalog(doc,w)?;
        reader.images.unique(doc,&manifest,w)?;
    }
    let revision=Revision::capture(doc,reader.images);
    w.ctx.checkpoint()?;
    Ok(Project{boxes,board,warnings:std::mem::take(&mut w.warnings),revision:Mutex::new(Some(revision))})
}
pub(crate) fn read(doc:&Document,budget:usize,ctx:&Context)->Result<Project>{
    open(doc,&mut Work::new(budget,ctx)?)
}

pub(crate) struct Text{
    pub raw:Vec<u8>,
    pub cap:usize,
}
impl Write for Text{
    fn write(&mut self,bytes:&[u8])->io::Result<usize>{
        let end=self.raw.len().saturating_add(bytes.len());
        if end>self.cap{return Err(io::Error::other(BUDGET));}
        if end>self.raw.capacity(){
            let cap=end.max(self.raw.capacity().saturating_mul(2)).max(1024).min(self.cap);
            self.raw.try_reserve_exact(cap-self.raw.len()).map_err(|_|io::Error::other(BUDGET))?;
        }
        self.raw.extend_from_slice(bytes);
        Ok(bytes.len())
    }
    fn flush(&mut self)->io::Result<()>{Ok(())}
}
fn publish(doc:&mut Document,manifest:&Value,w:&mut Work<'_>)->Result<()>{
    let mut out=Text{raw:vec![],cap:ROOT_LIMIT.min(w.left/2)};
    serde_json::to_writer(&mut out,manifest).map_err(|_|BUDGET)?;
    w.claim(out.raw.len()+out.raw.capacity())?;
    let text=String::from_utf8(out.raw).map_err(|_|BAD)?;
    if doc.metadata.get(ROOT).is_none_or(|old|old.as_ref()!=text){
        doc.metadata.insert(ROOT.into(),text.into());
    }
    Ok(())
}
fn apply(project:&Project,doc:&mut Document,w:&mut Work<'_>)->Result<()>{
    let mut saved=project.revision.lock().map_err(|_|STALE)?;
    let mut manifest=root(doc,w)?;
    let empty=album::Index::default();
    let prior=if let Some(s)=&*saved{
        if !s.matches(doc){return Err(STALE.into());}
        &s.images
    }else{
        if !manifest["extra"]["nai"].is_null()||manifest["extra"]["boxes"].as_array().is_some_and(|v|!v.is_empty()){
            return Err(STALE.into());
        }
        &empty
    };
    prior.unique(doc,&manifest,w)?;
    if let Some(b)=&project.board&&(b.boxes.len()>MAX_BOXES||b.count()>MAX_TOTAL){return Err(BIG.into());}
    let boxes=codec::write_frames(&project.boxes,doc.dimensions(),None,w)?;
    let mut next=doc.clone();
    let mut slots=if project.board.is_some()||!prior.is_empty(){
        Some(album::Writer::new(doc,project.board.as_ref(),prior,w)?)
    }else{None};
    if manifest["extra"].is_null(){manifest["extra"]=json!({});}
    let extra=manifest["extra"].as_object_mut().ok_or(BAD)?;
    if !project.boxes.is_empty()||extra.contains_key("boxes"){extra.insert("boxes".into(),boxes);}
    if let Some(board)=&project.board{
        let payload=codec::write_board(board,slots.as_mut().ok_or(MISSING)?,w)?;
        extra.insert("nai".into(),payload);
    }else{extra.remove("nai");}
    let images=if let Some(writer)=slots{writer.finish(&mut next,w)?}else{album::Index::default()};
    if !extra.is_empty()||doc.metadata.contains_key(ROOT){publish(&mut next,&manifest,w)?;}
    w.ctx.checkpoint()?;
    *saved=Some(Revision::capture(&next,images));
    *doc=next;
    Ok(())
}
pub(crate) fn write(project:&Project,doc:&mut Document,budget:usize,ctx:&Context)->Result<()>{
    apply(project,doc,&mut Work::new(budget,ctx)?)
}
/// Run on a newly opened document before creating a recovery journal. The
/// source file and unrelated fields remain untouched. If nothing needs to
/// be sanitized, the original indices and every shared pointer are retained.
pub fn sanitize(doc:&mut Document)->Result<Vec<String>>{
    sanitize_with_limit(doc,DEFAULT_BUDGET,&Context::standalone())
}
pub fn sanitize_with_limit(doc:&mut Document,budget:usize,ctx:&Context)->Result<Vec<String>>{
    ctx.checkpoint()?;
    if !present(doc){return Ok(vec![]);}
    let mut work=Work::new(budget,ctx)?;
    let project=open(doc,&mut work)?;
    if project.warnings.iter().any(|s|s==PRIVATE||s==MEDIA){apply(&project,doc,&mut work)?;}
    Ok(project.warnings)
}

/// For a recovery copy only. A malformed outer manifest may contain data
/// belonging to other tools. Never replace such a manifest with defaults.
pub fn repair_with_limit(doc:&mut Document,budget:usize,ctx:&Context)->Result<Vec<String>>{
    match sanitize_with_limit(doc,budget,ctx){
        Ok(warnings)=>return Ok(warnings),
        Err(e) if e==BUDGET||e==BIG=>return Err(e),
        Err(_)=>ctx.checkpoint()?,
    }
    let mut w=Work::new(budget,ctx)?;
    let mut manifest=root(doc,&mut w)?;
    let mut reader=album::Reader::recovering(doc,&manifest,&mut w)?;
    let extra=manifest.get_mut("extra").and_then(Value::as_object_mut).ok_or(BAD)?;
    let boxes=extra.remove("boxes").unwrap_or_default();
    let board=extra.remove("nai").unwrap_or_default();
    let refs=reader.references(&board);
    drop(manifest);
    let boxes=codec::repair::rows(boxes,doc.dimensions(),None,&mut reader,&mut w)?;
    let board=codec::repair::workspace(board,&mut reader,&mut w)?;
    let mut next=doc.clone();
    reader.restore_slots(&mut next,refs,&mut w)?;
    let revision=Revision::capture(&next,reader.images);
    let project=Project{board,boxes,warnings:vec![],revision:Mutex::new(Some(revision))};
    apply(&project,&mut next,&mut w)?;
    w.warn("已在修复副本中重建可读取的精修目录，请检查候选和蒙版");
    ctx.checkpoint()?;
    *doc=next;
    Ok(w.warnings)
}
