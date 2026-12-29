use super::*;
use std::{fs,io::{Read,Write},path::Path};
enum Await{Import,Export(Format,Vec<Preset>)}

#[derive(Default)]
pub(super) struct Shelf{
    pub builtin:Vec<Preset>,pub library:Library,pub query:String,pub group:String,pub folder:String,
    pub title:String,pub error:String,pub size:f32,
    pub ready:bool,loading:Option<Ticket<Library>>,saving:Option<Ticket<()>>,dirty:bool,
    incoming:Option<Ticket<Vec<Preset>>>,outgoing:Option<Ticket<PathBuf>>,pending:Option<Await>,
}
impl Shelf{
    pub fn all(&self)->impl Iterator<Item=&Preset>{self.library.rows.iter().chain(&self.builtin)}
    pub fn current(&self,id:&str)->Option<&Preset>{
        self.all().find(|v|v.id==id).or_else(||self.builtin.last())
    }
    pub fn waiting(&self)->bool{self.pending.is_some()||self.incoming.is_some()||self.outgoing.is_some()||self.loading.is_some()}
    pub fn changed(&mut self){self.dirty=true;self.error.clear();}
}
fn read(p:&Path)->Result<Vec<u8>,String>{
    let file=fs::File::open(p).map_err(|e|e.to_string())?;
    if !file.metadata().is_ok_and(|m|m.is_file()&&m.len()<=presets::FILE_LIMIT as u64){
        return Err("请选择不超过 32 MiB 的形状文件".into());
    }
    let mut bytes=Vec::new();
    file.take(presets::FILE_LIMIT as u64+1).read_to_end(&mut bytes).map_err(|e|e.to_string())?;
    if bytes.len()>presets::FILE_LIMIT{return Err("文件超出读取范围".into());}
    Ok(bytes)
}
fn save_copy(path:&Path,bytes:&[u8])->Result<(),String>{
    let mut tmp=tempfile::NamedTempFile::new_in(path.parent().ok_or("没有目标目录")?).map_err(|e|e.to_string())?;
    tmp.write_all(bytes).and_then(|_|tmp.as_file().sync_all()).map_err(|e|e.to_string())?;
    tmp.persist_noclobber(path).map_err(|e|e.to_string())?;Ok(())
}
impl Paths{
    pub fn saving(&self)->bool{
        let s=&self.shelf;
        s.dirty||s.saving.is_some()||s.outgoing.is_some()||s.incoming.is_some()
    }
}
impl Desk{
    pub(super) fn ensure_presets(&mut self){
        let s=&mut self.paths.shelf;
        if s.builtin.is_empty(){s.builtin=presets::builtins();s.size=84.;s.folder=presets::MINE.into();}
        if s.ready||s.loading.is_some(){return;}
        let file=self.data.join("shapes.mdshape");
        match self.resources.queue().and_then(|q|q.submit(Priority::Interactive,64*MIB,move|ctx|{
            ctx.checkpoint()?;
            if !file.try_exists().map_err(|e|e.to_string())?{return Ok(Library::default());}
            Library::decode(&read(&file)?)
        })){
            Ok(t)=>s.loading=Some(t),Err(e)=>s.error=e,
        }
    }
    pub(super) fn poll_path_files(&mut self){
        let s=&mut self.paths.shelf;
        if let Some(result)=s.loading.as_mut().and_then(|t|t.try_take()){
            s.loading=None;
            match result{
                Ok(l)=>{s.library=l;s.ready=true;s.error.clear();}
                Err(e)=>s.error=format!("形状库未载入，原文件保留。{e}"),
            }
        }
        if let Some(result)=s.incoming.as_mut().and_then(|t|t.try_take()){
            s.incoming=None;
            match result.and_then(|rows|s.library.extend(rows)){
                Ok(())=>{
                    if let Some(row)=s.library.rows.last(){self.paths.prefs.current_preset=row.id.clone();}
                    s.group.clear();s.query.clear();s.changed();
                }
                Err(e)=>s.error=e,
            }
        }
        if let Some(result)=s.outgoing.as_mut().and_then(|t|t.try_take()){
            s.outgoing=None;
            match result{
                Ok(p)=>if self.android{self.requests.push(Request::Share(p));}else{self.message="形状已导出".into();},
                Err(e)=>{self.message=e.clone();s.error=e;}
            }
        }
        if let Some(result)=s.saving.as_mut().and_then(|t|t.try_take()){
            s.saving=None;
            if let Err(e)=result{
                s.error=format!("形状库未能写入。{e}");self.message=s.error.clone();
            }
        }
        if s.dirty&&s.ready&&s.saving.is_none(){
            let file=self.data.join("shapes.mdshape");
            let library=s.library.clone();
            s.dirty=false;
            match self.resources.queue().and_then(|q|q.submit(Priority::Interactive,96*MIB,move|ctx|{
                let data=library.encode()?;ctx.checkpoint()?;
                crate::brushes::atomic_write(&file,&data)
            })){
                Ok(t)=>s.saving=Some(t),Err(e)=>{s.error=e.clone();self.message=e;}
            }
        }
    }
    pub(super) fn import_presets(&mut self){
        let s=&mut self.paths.shelf;
        if !s.ready||s.waiting(){return;}
        s.pending=Some(Await::Import);s.error.clear();self.requests.push(Request::Open);
    }
    pub(super) fn define_preset(&mut self,title:String,folder:String,selection:bool,keep:bool)->Result<(),String>{
        let s=&mut self.paths.shelf;
        if !s.ready||s.waiting(){return Err("请等待形状库载入完成".into());}
        let target=self.paths.current.clone();let doc=self.editor.doc().clone();
        let tolerance=self.paths.prefs.tolerance;
        let budget=(self.resources.limits.bytes()/3).min(128*MIB);
        let ticket=self.resources.queue()?.submit(Priority::Interactive,budget,move|ctx|{
            let src=if selection{
                let current=doc.selection.as_ref().ok_or("请先建立选区")?;
                path::trace(current,32768,tolerance,Work::new(ctx,budget))?
            }else{operations::source(&doc,&target)?};
            ctx.checkpoint()?;
            Ok(vec![Preset::define(&title,&folder,&src,keep)?])
        })?;
        s.incoming=Some(ticket);
        self.paths.show_dialog(Dialog::Library);
        Ok(())
    }
    pub(super) fn export_presets(&mut self,rows:Vec<Preset>,format:Format){
        let s=&mut self.paths.shelf;
        if rows.is_empty()||s.waiting(){return;}
        s.pending=Some(Await::Export(format,rows));s.error.clear();
        self.requests.push(Request::SaveAs{name:format!("MouseDraw-Shape.{}",format.extension())});
    }
    pub fn paths_file(&mut self,event:&Event)->bool{
        let s=&mut self.paths.shelf;
        match (&s.pending,event){
            (Some(Await::Import),Event::OpenCancelled)|(Some(Await::Export(..)),Event::SavePath(None))=>s.pending=None,
            (Some(Await::Import),Event::Open(file))=>{
                let file=file.clone();s.pending=None;
                match self.resources.queue().and_then(|q|q.submit(Priority::Interactive,128*MIB,move|ctx|{
                    ctx.checkpoint()?;
                    let bytes=read(&file)?;
                    presets::import(file.file_name().and_then(|v|v.to_str()).unwrap_or_default(),&bytes)
                })){
                    Ok(t)=>s.incoming=Some(t),Err(e)=>s.error=e,
                }
            }
            (Some(Await::Export(..)),Event::SavePath(Some(file)))=>{
                let Some(Await::Export(format,rows))=s.pending.take()else{return false;};
                let file=file.clone();
                match self.resources.queue().and_then(|q|q.submit(Priority::Interactive,96*MIB,move|ctx|{
                    let bytes=presets::export(&rows,format)?;ctx.checkpoint()?;
                    save_copy(&file,&bytes)?;Ok(file)
                })){
                    Ok(t)=>s.outgoing=Some(t),Err(e)=>s.error=e,
                }
            }
            _=>return false,
        }
        true
    }
}
