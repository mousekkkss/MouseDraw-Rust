//! Current-session grants are deliberately isolated from object metadata.
//! Reading an MDS, PSD or shared project can never register a local path.
use super::*;
use mousedraw_smart as smart;
use std::{collections::BTreeMap,fs,io::Write};
mod session;
mod view;
#[cfg(test)]
mod tests;
use session::{Sessions,Intent};
use view::Dialog;
use crate::edits::Target;
const MISSING:&str="请选择智能对象图层";
const RELINK:&str="源文件不可用或位置已更改，请重新链接到文件";
#[derive(Clone,Copy,PartialEq,Eq)]
enum Input{Embedded,Linked,Replace,Update}
impl Input{
    fn label(self)->&'static str{
        match self{
            Self::Embedded=>"置入嵌入的智能对象",Self::Linked=>"置入链接的智能对象",
            Self::Replace=>"替换智能对象内容",Self::Update=>"更新链接的内容",
        }
    }
    fn linked(self)->bool{matches!(self,Self::Linked|Self::Update)}
    fn replacing(self)->bool{matches!(self,Self::Replace|Self::Update)}
}
struct Pick{kind:Input,target:Target}
struct Save{target:Target,content:smart::Payload}
struct Prompt{target:Target,dialog:Dialog}
struct Job{target:Target,label:String,task:Ticket<Done>}
enum Done{
    Change(Document,String,Option<(String,Option<PathBuf>)>),
    Child(u64,String,Document),
    Originals(Vec<(smart::Attachment,String)>),
    Export(smart::Payload),
    Saved(PathBuf,smart::PayloadKind),
    List(Input,Vec<PathBuf>),
}
#[derive(Default)]
pub(super) struct Hub{
    picker:Option<Pick>,
    output:Option<Save>,
    job:Option<Job>,
    prompt:Option<Prompt>,
    sessions:Sessions,
    grants:BTreeMap<(u64,String),PathBuf>,
}
fn file(path:&Path)->Result<PathBuf>{
    if !path.is_absolute(){return Err(RELINK.into());}
    let meta=fs::symlink_metadata(path).map_err(|_|RELINK)?;
    if !meta.is_file()||meta.file_type().is_symlink(){return Err(RELINK.into());}
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        if meta.file_attributes()&0x400!=0{return Err(RELINK.into());}
    }
    fs::canonicalize(path).map_err(|_|RELINK.into())
}
fn publish(path:&Path,data:&[u8],ctx:&Work)->Result<()>{
    ctx.checkpoint()?;
    if !path.is_absolute()||path.try_exists().map_err(|e|e.to_string())?{
        return Err("请使用新的文件名，现有文件已保留".into());
    }
    let dir=path.parent().ok_or("找不到保存目录")?;
    if path.components().any(|c|matches!(c,std::path::Component::ParentDir))
        ||path.file_name().and_then(|n|n.to_str()).is_none_or(|s|s.contains([':', '/', '\\'])||s.ends_with([' ','.'])){
        return Err("请使用普通本地文件名和新位置".into());
    }
    #[cfg(windows)]
    for component in dir.ancestors(){
        use std::os::windows::fs::MetadataExt;
        let metadata=fs::symlink_metadata(component).map_err(|e|e.to_string())?;
        if !metadata.is_dir()||metadata.file_attributes()&0x400!=0{return Err("请另选普通目录保存原件".into());}
    }
    let mut out=tempfile::NamedTempFile::new_in(dir).map_err(|e|e.to_string())?;
    for part in data.chunks(256<<10){
        ctx.checkpoint()?;
        out.write_all(part).map_err(|e|e.to_string())?;
    }
    out.as_file().sync_all().map_err(|e|e.to_string())?;
    ctx.checkpoint()?;
    out.persist_noclobber(path).map_err(|e|e.error.to_string())?;
    Ok(())
}
fn list(root:&Path,ctx:&Work)->Result<Vec<PathBuf>>{
    if !root.is_absolute(){return Err("请先选择工程目录或使用本地文件".into());}
    let mut rows=vec![];
    if !root.try_exists().map_err(|e|e.to_string())?{return Ok(rows);}
    for f in fs::read_dir(root).map_err(|e|e.to_string())?.take(16384){
        ctx.checkpoint()?;
        let entry=f.map_err(|e|e.to_string())?;
        if !entry.file_type().is_ok_and(|t|t.is_file()){continue;}
        let path=entry.path();
        let ext=path.extension().and_then(|s|s.to_str()).unwrap_or("").to_ascii_lowercase();
        if mousedraw_interchange::camera::extension(&ext)||matches!(ext.as_str(),"mds"|"mdraw"|"psd"|"psb"|"clip"|"png"|"jpg"|"jpeg"|"webp"|"ora"|"bmp"|"gif"|"tif"|"tiff"|"svg"){
            rows.push(path);
        }
    }
    rows.sort_by_cached_key(|p|p.file_name().unwrap_or_default().to_string_lossy().to_lowercase());
    Ok(rows)
}
impl Hub{
    pub(super) fn tab(&self,key:u64)->bool{self.sessions.tab(key)}
    pub(super) fn child(&self,key:u64)->bool{self.sessions.child(key)}
    pub(super) fn depth(&self,key:u64)->usize{self.sessions.depth(key)}
    pub(super) fn descendant(&self,key:u64)->Option<u64>{self.sessions.descendant(key)}
    pub(super) fn busy(&self)->bool{self.job.is_some()||self.sessions.active()}
    pub(super) fn modal(&self)->bool{
        self.picker.is_some()||self.output.is_some()||self.job.is_some()||self.prompt.is_some()||self.sessions.modal()
    }
    pub(super) fn picking(&self)->bool{self.picker.is_some()}
    pub(super) fn saving(&self)->bool{self.output.is_some()}
    pub(super) fn back(&mut self)->bool{
        if self.prompt.take().is_some(){return true;}
        if let Some(job)=&self.job{job.task.cancel();return true;}
        self.modal()
    }
    fn launch(&mut self,d:&mut Desk,label:&str,f:impl FnOnce(Document,usize,&Work)->Result<Done>+Send+'static)->Result<()>{
        if self.job.is_some()||self.sessions.modal(){return Err("请先等待当前操作完成".into());}
        let target=Target::new(d);
        let (_,doc)=d.editor.try_snapshot().ok_or("工作内存不足，原稿未更改，请稍后重试")?;
        let pool=d.resources.queue()?;
        let cap=pool.stats().memory_limit.min(if d.android{512*MIB}else{1536*MIB});
        let task=pool.submit(Priority::Interactive,cap,move|ctx|{ctx.checkpoint()?;f(doc,cap,ctx)})?;
        self.job=Some(Job{target,label:label.into(),task});
        d.context.request_repaint();Ok(())
    }
    fn ask(&mut self,d:&Desk,dialog:Dialog){
        self.prompt=Some(Prompt{target:Target::new(d),dialog});
        d.context.request_repaint();
    }
    fn picker(&mut self,d:&mut Desk,kind:Input){
        self.picker=Some(Pick{target:Target::new(d),kind});
        d.requests.push(Request::Open);
    }
    fn browse(&mut self,d:&mut Desk,kind:Input)->Result<()>{
        let directory=d.projects.current.directory.clone();
        if !directory.is_absolute(){self.picker(d,kind);return Ok(());}
        self.launch(d,"读取工程目录",move|_,_,ctx|Ok(Done::List(kind,list(&directory,ctx)?)))
    }
    pub(super) fn open(&mut self,d:&mut Desk,path:Option<PathBuf>)->Result<()>{
        let Some(req)=self.picker.take()else{return Ok(());};
        if let Some(path)=path{
            if !req.target.matches(d){return Err(CHANGED.into());}
            self.ask(d,Dialog::file(req.kind,path));
        }
        Ok(())
    }
    pub(super) fn save(&mut self,d:&mut Desk,path:Option<PathBuf>)->Result<()>{
        let Some(Save{target,content})=self.output.take()else{return Ok(());};
        let Some(path)=path else{return Ok(());};
        if !target.matches(d){return Err(CHANGED.into());}
        let ext=content.name.rsplit_once('.').map_or("",|(_,s)|s);
        if !d.android&&!path.extension().and_then(|s|s.to_str()).is_some_and(|s|s.eq_ignore_ascii_case(ext)){
            return Err(format!("请以 .{ext} 为文件后缀另存"));
        }
        self.launch(d,"另存内嵌内容",move|_,_,ctx|{
            publish(&path,&content.data,ctx)?;
            Ok(Done::Saved(path,content.kind))
        })
    }
    fn original(&mut self,d:&mut Desk,slot:smart::Attachment)->Result<()>{
        let title=d.projects.current.title.clone();
        self.launch(d,"检查内嵌原件",move|doc,cap,ctx|{
            smart::extract_original(&doc,slot,&title,cap,ctx).map(Done::Export)
        })
    }
    pub(super) fn recover(&mut self,d:&mut Desk)->Result<()>{
        if !smart::has_original(d.editor.doc()){
            return Err("此工程没有可取回的内嵌原件。请另存当前图像，或查找导入时保留的原始文件。".into());
        }
        let title=d.projects.current.title.clone();
        self.launch(d,"检查内嵌原件",move|doc,cap,ctx|{
            let choices=smart::original_choices(&doc,cap,ctx)?;
            if let [(slot,_)]=choices.as_slice(){
                return smart::extract_original(&doc,*slot,&title,cap,ctx).map(Done::Export);
            }
            Ok(Done::Originals(choices))
        })
    }
    fn confirm(&mut self,d:&mut Desk,content:smart::Payload){
        d.requests.push(Request::SaveAs{name:content.name.clone()});
        self.output=Some(Save{target:Target::new(d),content});
    }
    fn input(&mut self,d:&mut Desk,kind:Input,path:PathBuf,fit:smart::Fit,keep:bool,reuse:bool)->Result<()>{
        self.launch(d,kind.label(),move|mut doc,cap,ctx|{
            let allowed=file(&path)?;
            if reuse&&allowed!=path{return Err(RELINK.into());}
            let input=smart::Source::open(&allowed,cap,ctx)?;
            if file(&path)?!=allowed{return Err(RELINK.into());}
            let note=input.warnings.join(" · ");
            let (id,count)=if kind.replacing(){
                let id=doc.active;
                let count=smart::replace(&mut doc,id,input,(!keep).then_some(fit),kind.linked(),cap,ctx)?;
                (id,count)
            }else{
                (smart::place(&mut doc,input,fit,kind.linked(),cap,ctx)?,1)
            };
            let item=smart::info(&doc,id)?;
            let grant=(item.id,kind.linked().then_some(allowed));
            let message=if !note.is_empty(){note}else if kind.replacing(){format!("已更新 {count} 个智能对象实例")}
                else{format!("已置入 {} × {} 像素的原稿",item.dimensions[0],item.dimensions[1])};
            Ok(Done::Change(doc,message,Some(grant)))
        })
    }
    fn edit(&mut self,d:&mut Desk)->Result<()>{
        let id=d.editor.doc().active;
        if let Some(existing)=self.sessions.existing(d.projects.current.key,id){
            d.choose_tab(existing);return Ok(());
        }
        self.launch(d,"打开智能对象原稿",move|mut doc,cap,ctx|{
            smart::upgrade(&mut doc,id,cap,ctx)?;
            let (name,child)=smart::edit_source(&doc,id,cap,ctx)?;
            Ok(Done::Child(id,name,child))
        })
    }
    pub(super) fn command(&mut self,d:&mut Desk,id:&str)->Result<()>{
        if id=="sourceOriginal"{return self.recover(d);}
        if matches!(id,"placeEmbedded"|"placeLinked"){
            return self.browse(d,if id=="placeLinked"{Input::Linked}else{Input::Embedded});
        }
        if id=="smart"{
            let ids=d.selected_layers();
            return self.launch(d,"转换为智能对象",move|mut doc,cap,ctx|{
                smart::convert(&mut doc,&ids,cap,ctx)?;
                Ok(Done::Change(doc,"已转换为智能对象，双击缩略图可编辑内容".into(),None))
            });
        }
        let l=d.editor.doc().active_layer();
        if id=="smartExport"&&!smart::is_smart(l){return self.recover(d);}
        if !smart::is_smart(l){return Err(MISSING.into());}
        let layer=l.id;
        let item=smart::info(d.editor.doc(),layer).ok();
        match id{
            "smartCopy"=>self.launch(d,"通过拷贝新建智能对象",move|mut doc,cap,ctx|{
                smart::independent(&mut doc,layer,cap,ctx)?;
                Ok(Done::Change(doc,"已建立独立副本".into(),None))
            }),
            "smartEdit"=>{
                if item.as_ref().is_some_and(|v|v.linked){
                    self.ask(d,Dialog::Edit);Ok(())
                }else{self.edit(d)}
            }
            "smartReplace"=>self.browse(d,Input::Replace),
            "smartUpdate"=>{
                if item.as_ref().is_some_and(|v|!v.linked){return Err("当前对象没有外部链接".into());}
                let grant=item.and_then(|v|self.grants.get(&(d.projects.current.key,v.id)).cloned());
                self.ask(d,Dialog::Update(grant));Ok(())
            }
            "smartExport"=>self.launch(d,"读取智能对象内容",move|doc,cap,ctx|{
                smart::extract_content(&doc,layer,cap,ctx).map(Done::Export)
            }),
            "smartReset"=>self.launch(d,"重置智能对象变换",move|mut doc,cap,ctx|{
                smart::reset(&mut doc,layer,cap,ctx)?;
                Ok(Done::Change(doc,"已从原稿恢复初始位置和尺寸".into(),None))
            }),
            "smartUnpack"=>self.launch(d,"智能对象转换为图层",move|mut doc,cap,ctx|{
                let (_,backup)=smart::unpack(&mut doc,layer,cap,ctx)?;
                let note=if backup{"已展开原稿，请核对外观。要取回源文件，请选中组下方的隐藏对象并使用“导出内容”。"}else{"已展开为图层组"};
                Ok(Done::Change(doc,note.into(),None))
            }),
            "smartEmbed"=>self.launch(d,"嵌入链接的智能对象",move|mut doc,cap,ctx|{
                let n=smart::embed(&mut doc,layer,cap,ctx)?;
                let key=smart::info(&doc,layer)?.id;
                Ok(Done::Change(doc,format!("已嵌入 {n} 个实例并解除链接"),Some((key,None))))
            }),
            _=>Err("此命令不适用于智能对象".into()),
        }
    }
    pub(super) fn raster(&mut self,d:&mut Desk,id:u64)->Result<()>{
        self.launch(d,"栅格化图层",move|mut doc,_,ctx|{
            ctx.checkpoint()?;
            if !smart::rasterize(&mut doc,id)?{return Err(MISSING.into());}
            Ok(Done::Change(doc,"已将当前实例转换为像素图层".into(),None))
        })
    }
    pub(super) fn action(&mut self,d:&mut Desk,back:bool)->Result<()>{
        if self.modal()&&!self.sessions.modal(){return Ok(());}
        self.sessions.request(d,if back{Intent::Return}else{Intent::Save})
    }
    pub(super) fn tick(&mut self,d:&mut Desk,allowed:bool)->Result<()>{
        if let Some(result)=self.job.as_mut().and_then(|j|j.task.try_take()){
            let job=self.job.take().ok_or(CHANGED)?;
            if !job.target.matches(d){return Err(CHANGED.into());}
            match result?{
                Done::Change(doc,message,grant)=>{
                    d.editor.edit_document(&job.label,doc)?;
                    if let Some((id,path))=grant{
                        let key=(d.projects.current.key,id);
                        if let Some(file)=path{self.grants.insert(key,file);}else{self.grants.remove(&key);}
                    }
                    d.after_history();
                    d.message=message;
                }
                Done::Child(layer,name,doc)=>{
                    let original=smart::Attachment::Placed.present(&doc);
                    self.sessions.open(d,layer,name,doc)?;
                    if original{d.message="正在编辑智能对象 · 原件随原稿保留，可用「另存内嵌原件」取回。分享前请检查原文件信息。".into();}
                }
                Done::Originals(choices)=>self.ask(d,Dialog::Originals(choices)),
                Done::Export(data)=>self.ask(d,Dialog::Confirm(data)),
                Done::Saved(file,kind)=>{
                    if d.android{d.requests.push(Request::Share(file));}
                    d.message=match kind{
                        smart::PayloadKind::Original=>"已另存导入时的原件",
                        smart::PayloadKind::Project=>"已另存内嵌 MDS 快照",
                        smart::PayloadKind::Pixels=>"已将缓存图层像素另存为 PNG",
                        smart::PayloadKind::Object=>"已另存智能对象原稿",
                        smart::PayloadKind::NativeCrop=>"已另存裁剪或变形前的 MDS 2 快照",
                        smart::PayloadKind::LegacyCrop=>"已另存旧版裁剪前工程",
                        smart::PayloadKind::Reference=>"已另存旧版参考图",
                    }.into();
                }
                Done::List(kind,files)=>self.ask(d,Dialog::Library(kind,files,String::new())),
            }
        }
        if self.job.is_some(){d.context.request_repaint_after(Duration::from_millis(32));}
        self.grants.retain(|(key,_),_|*key==d.projects.current.key||d.projects.tabs.iter().any(|t|t.file.key==*key));
        let enabled=allowed&&!self.modal();
        self.sessions.tick(d,enabled)
    }
}
