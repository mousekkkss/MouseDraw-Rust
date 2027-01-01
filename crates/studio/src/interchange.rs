//! Native file exchange. UI owns only plans, immutable snapshots and previews.
//! File bytes, color conversion and encoding stay on the workset scheduler.
mod panel;
mod proof;
pub(crate) mod placing;
mod roundtrip;
mod smart;
#[cfg(test)]
mod tests;
use crate::{desk::Desk,Request,Pointer,Phase,widgets};
use egui::{Context,Ui,Rect,Pos2,Vec2,Color32 as C,RichText,vec2,pos2};
use mousedraw_canvas::{Depth,Document,Layer};
use mousedraw_output::{self as output,Axis,Batch,Destination,Fit,Format,Mode,Plan,Settings,Size,Source,Sampler};
use mousedraw_workset::{Context as Work,Ticket,Priority};
use serde::{Serialize,Deserialize};
use std::{
    io::Write,path::{Path,PathBuf},sync::{Arc,atomic::{Ordering,AtomicUsize}},
    time::{Duration,Instant},
};
type Result<T>=std::result::Result<T,String>;
const CHANGED:&str="工程已切换或修改，请在当前画面重新发起操作";
const MIB:usize=1<<20;

#[derive(Clone,Default,Serialize,Deserialize)]
#[serde(default)]
struct Preferences{
    settings:Settings,
    library:bool,
    pin_embed:bool,
}
impl Preferences{
    fn for_document(&self,doc:&Document)->Self{
        let mut p=self.clone();
        if !p.pin_embed{
            #[derive(Deserialize)]
            struct ColorChoice{embed:bool}
            p.settings.embed=doc.metadata.get(mousedraw_filters::icc::SETTINGS)
                .filter(|v|v.len()<=65536)
                .and_then(|v|serde_json::from_str::<ColorChoice>(v).ok())
                .map_or_else(||doc.assets.contains_key(mousedraw_interchange::ICC_KEY),|v|v.embed);
        }
        p
    }
    fn normalize(&mut self){
        let s=&mut self.settings;
        if s.format.layered()||s.format==Format::Tiff{s.format=Format::Png;}
        s.source=Source::Composite;
        s.area=None;s.image=None;s.canvas=None;s.trim=false;
        s.quality=s.quality.clamp(1,100);
        if s.rights.len()>4096{s.rights.clear();}
        if s.contact.len()>4096{s.contact.clear();}
    }
}
#[derive(Clone,Copy)]
struct Owner{key:u64,revision:u64}
impl Owner{
    fn new(d:&Desk)->Self{Self{key:d.projects.current.key,revision:d.editor.revision()}}
    fn matches(self,d:&Desk)->bool{
        self.key==d.projects.current.key&&self.revision==d.editor.revision()&&!d.paint.busy()&&!d.editor.drawing()
    }
}
struct Pick{
    owner:Owner,
    plan:Plan,
    name:String,
}
struct Exporting{
    owner:Owner,
    task:Ticket<output::Report>,
    share:Option<PathBuf>,
    progress:Arc<AtomicUsize>,
    total:usize,
    changed:bool,
}
#[derive(Default)]
pub(crate) struct Interchange{
    smart:smart::Hub,
    exchange:Option<roundtrip::Dialog>,
    watch:roundtrip::Watch,
    form:Option<panel::Form>,
    selected:Option<Pick>,
    picking:Option<(Owner,u64)>,
    placement:Option<placing::Place>,
    job:Option<Exporting>,
    prefs:Preferences,
    defaults:Option<Preferences>,
    initial:bool,
    changed:bool,
    loading:Option<Ticket<Preferences>>,
    saving:Option<Ticket<()>>,
    problem:Option<String>,
}
impl Interchange{
    #[cfg(test)]
    pub fn preview_ready(&self)->Result<bool>{
        self.form.as_ref().ok_or("导出面板未打开")?.proof.ready()
    }
    pub fn smart_tab(&self,key:u64)->bool{self.smart.tab(key)}
    pub fn smart_child(&self,key:u64)->bool{self.smart.child(key)}
    pub fn smart_depth(&self,key:u64)->usize{self.smart.depth(key)}
    pub fn smart_descendant(&self,key:u64)->Option<u64>{self.smart.descendant(key)}
    pub fn busy(&self)->bool{self.smart.busy()||self.job.is_some()||self.saving.is_some()||self.changed||self.exchange.as_ref().is_some_and(roundtrip::Dialog::busy)}
    pub fn psd_updated(&self)->bool{self.watch.changed}
    pub fn modal(&self)->bool{
        self.smart.modal()||self.form.is_some()||self.defaults.is_some()||self.placement.is_some()||self.job.is_some()
            ||self.problem.is_some()||self.selected.is_some()||self.picking.is_some()||self.exchange.is_some()
    }
    pub fn reset_graphics(&mut self){
        if let Some(form)=self.form.as_mut(){form.proof=Default::default();}
    }
    pub fn pointer(&mut self,p:Pointer,ppp:f32){
        if self.job.is_none()&&self.defaults.is_none()&&let Some(f)=self.form.as_mut(){f.proof.pointer(p,ppp);}
    }
    pub fn quick_name(&self)->&'static str{self.prefs.settings.format.label()}
    fn tick_prefs(&mut self,d:&mut Desk){
        if !d.data.is_absolute(){self.changed=false;return;}
        let path=d.data.join("export-preferences.json");
        if let Some(result)=self.loading.as_mut().and_then(Ticket::try_take){
            self.loading=None;
            match result{
                Ok(mut prefs) if !self.changed=>{prefs.normalize();self.prefs=prefs;}
                Err(e)=>d.message=e,
                _=>{}
            }
        }
        if let Some(result)=self.saving.as_mut().and_then(Ticket::try_take){
            self.saving=None;
            if let Err(e)=result{self.problem=Some(e);}
        }
        if !self.initial{
            if let Ok(pool)=d.resources.queue()&&let Ok(t)=pool.submit(Priority::Background,256<<10,move|ctx|{
                ctx.checkpoint()?;
                if !path.try_exists().map_err(|e|e.to_string())?{return Ok(Preferences::default());}
                let file=std::fs::File::open(path).map_err(|e|e.to_string())?;
                if file.metadata().map_err(|e|e.to_string())?.len()>65536{return Err("导出设置过大，已忽略".into());}
                serde_json::from_reader(file).map_err(|_|"导出设置无法读取，已使用默认值".to_owned())
            }){
                self.loading=Some(t);
            }
            self.initial=true;
        }else if self.changed&&self.saving.is_none()&&self.loading.is_none(){
            self.changed=false;
            let prefs=self.prefs.clone();
            let task=d.resources.queue().and_then(|pool|pool.submit(Priority::Save,256<<10,move|ctx|{
                ctx.checkpoint()?;
                let parent=path.parent().ok_or("找不到配置目录")?;
                std::fs::create_dir_all(parent).map_err(|e|e.to_string())?;
                let mut tmp=tempfile::NamedTempFile::new_in(parent).map_err(|e|e.to_string())?;
                serde_json::to_writer(&mut tmp,&prefs).map_err(|e|e.to_string())?;
                tmp.flush().map_err(|e|e.to_string())?;
                tmp.as_file().sync_all().map_err(|e|e.to_string())?;
                ctx.checkpoint()?;
                tmp.persist(path).map_err(|e|e.error.to_string())?;
                Ok(())
            }));
            match task{Ok(t)=>self.saving=Some(t),Err(e)=>self.problem=Some(e)}
        }
    }
    fn tick(&mut self,d:&mut Desk){
        self.tick_prefs(d);
        self.watch.tick(d);
        if let Some(mut dialog)=self.exchange.take()&&dialog.tick(d){self.exchange=Some(dialog);}
        if let Some(job)=&mut self.job{
            if !job.owner.matches(d)&&!job.changed{job.changed=true;job.task.cancel();}
            if let Some(result)=job.task.try_take(){
                let changed=job.changed;
                let share=job.share.take();
                let total=job.total;
                let done=job.progress.load(Ordering::Relaxed);
                self.job=None;
                match result{
                    Ok(report)=>{
                        if let Some(path)=share{d.requests.push(Request::Share(path));}
                        self.form=None;
                        d.gallery.refresh();
                        d.message=format!("已导出 {} 个文件 · {}",report.count,amount(report.bytes));
                        if !report.warnings.is_empty(){self.problem=Some(report.warnings.join("\n"));}
                    }
                    Err(e)=>{
                        let message=if changed{CHANGED.into()}else{e};
                        self.problem=Some(if done>0&&total>1{
                            format!("{message}\n已处理 {done} 项，工程目录中已完成的文件会保留。")
                        }else{message});
                    }
                }
            }
        }
        if self.form.as_ref().is_some_and(|f|!f.owner.matches(d))&&self.job.is_none(){
            self.form=None;
            self.problem=Some(CHANGED.into());
        }
        let enabled=!self.modal();
        if let Err(e)=self.smart.tick(d,enabled){self.problem=Some(e);}
    }
    fn begin(&mut self,d:&mut Desk,plan:Plan,format:Format,title:&str,library:bool)->Result<()>{
        let owner=Owner::new(d);
        let name=output::safe_name(title);
        let name=if plan.total()>1{format!("{name}.zip")}else{
            // Resolving trimmed pixel bounds is a worker operation.
            format!("{}.{}",name,format.extension())
        };
        let selected=Pick{owner,plan,name:name.clone()};
        if library{
            let dir=d.projects.current.directory.clone();
            if !dir.is_absolute(){return Err("请先在工程库选择本机目录".into());}
            self.launch(d,selected,dir,true)
        }else{
            self.selected=Some(selected);
            d.requests.push(Request::SaveAs{name});Ok(())
        }
    }
    fn launch(&mut self,d:&mut Desk,pick:Pick,path:PathBuf,library:bool)->Result<()>{
        let Pick{owner,plan,name}=pick;
        if !owner.matches(d){return Err(CHANGED.into());}
        if !library&&(d.projects.current.path.as_ref()==Some(&path)||d.projects.current.source.as_ref()==Some(&path)){
            return Err("请勿覆盖打开的工程或原始文件".into());
        }
        if !library&&!d.android{
            let extension=path.extension().and_then(|s|s.to_str()).unwrap_or("").to_ascii_lowercase();
            let expected=name.rsplit_once('.').map_or("",|(_,ext)|ext);
            if expected!=extension&&!matches!((expected,extension.as_str()),("jpg","jpeg")|("tiff","tif")){
                return Err(format!("请使用 .{expected} 文件名保存"));
            }
        }
        let (_,doc)=d.editor.try_snapshot().ok_or("内存不足，无法创建导出快照。画稿未修改，请稍后重试")?;
        let total=plan.total();
        let share=(d.android&&!library).then(||path.clone());
        let android=d.android;
        let progress=Arc::new(AtomicUsize::new(0));
        let count=progress.clone();
        let pool=d.resources.queue()?;
        let cap=pool.stats().memory_limit.min(if android{512*MIB}else{1536*MIB});
        let task=pool.submit(Priority::Background,cap,move|ctx|{
            let dest=if library{library_target(&path,&name,total,ctx)?}
                else if total==1{Destination::File(path)}
                else{Destination::Archive(path,if android{144<<20}else{512<<20})};
            output::deliver(&dest,&doc,&plan,cap,ctx,move|done,_,_|{count.store(done,Ordering::Relaxed);})
        })?;
        self.job=Some(Exporting{owner,task,share,progress,total,changed:false});
        d.context.request_repaint();
        Ok(())
    }
}
fn library_target(dir:&Path,name:&str,total:usize,ctx:&Work)->Result<Destination>{
    ctx.checkpoint()?;
    std::fs::create_dir_all(dir).map_err(|e|e.to_string())?;
    let (stem,ext)=name.rsplit_once('.').ok_or("缺少导出格式")?;
    for i in 0..10000{
        if i%16==0{ctx.checkpoint()?;}
        let extra=if i==0{String::new()}else{format!(" ({})",i+1)};
        let path=if total==1{dir.join(format!("{stem}{extra}.{ext}"))}else{dir.join(format!("{stem} · 导出{extra}"))};
        if !path.try_exists().map_err(|e|e.to_string())?{
            return Ok(if total==1{Destination::File(path)}else{Destination::Directory(path)});
        }
    }
    Err("请换个文件名前缀".into())
}
fn amount(n:u64)->String{
    if n<1024{format!("{n} B")}else if n<1<<20{format!("{:.1} KB",n as f64/1024.)}
    else{format!("{:.2} MB",n as f64/1048576.)}
}

impl Desk{
    fn smart_action(&mut self,back:bool)->bool{
        if !self.interchange.smart.child(self.projects.current.key){return false;}
        if self.interchange.modal(){return true;}
        let mut state=std::mem::take(&mut self.interchange);
        if let Err(e)=state.smart.action(self,back){state.problem=Some(e);}
        self.interchange=state;
        self.context.request_repaint();
        true
    }
    pub fn smart_save(&mut self)->bool{self.smart_action(false)}
    pub fn smart_back(&mut self)->bool{self.smart_action(true)}
    pub fn has_embedded_source(&self)->bool{mousedraw_smart::has_original(self.editor.doc())}
    pub fn rasterize_smart(&mut self,id:u64)->bool{
        if !self.editor.doc().layer(id).is_some_and(mousedraw_smart::is_smart){return false;}
        if self.interchange.modal()||!self.selection_finish(){return true;}
        self.finish_ink();
        if self.editor.drawing()||self.paint.busy(){self.message="请先完成当前笔画".into();return true;}
        let mut state=std::mem::take(&mut self.interchange);
        if let Err(e)=state.smart.raster(self,id){state.problem=Some(e);}
        self.interchange=state;
        self.context.request_repaint();
        true
    }
    pub fn export_regions(&mut self,items:Vec<(String,[i32;4])>){
        if self.interchange.modal()||self.gallery.open||self.edits.modal()||!self.selection_finish(){return;}
        self.finish_ink();
        if self.editor.drawing()||self.paint.busy(){self.message="请先完成当前笔画".into();return;}
        if self.editor.doc().layers.iter().any(mousedraw_canvas::effect::editing){
            self.message="请先结束原图编辑，使导出包含完整效果".into();return;
        }
        match panel::Form::regions(self,items,&self.interchange.prefs){
            Ok(form)=>self.interchange.form=Some(form),
            Err(e)=>self.interchange.problem=Some(e),
        }
        self.context.request_repaint();
    }
    pub fn tick_interchange(&mut self){
        let mut state=std::mem::take(&mut self.interchange);
        state.tick(self);
        self.interchange=state;
    }
    pub fn delivery(&mut self,id:&str){
        if self.interchange.modal()||self.gallery.open||self.edits.modal(){return;}
        if !self.selection_finish(){return;}
        self.finish_ink();
        if self.editor.drawing()||self.paint.busy(){self.message="请先完成当前笔画".into();return;}
        if self.editor.doc().layers.iter().any(mousedraw_canvas::effect::editing){
            self.message="请先结束原图编辑，使导出包含完整效果".into();return;
        }
        let mut state=std::mem::take(&mut self.interchange);
        match id{
            "exchange"=>state.exchange=Some(roundtrip::Dialog::new(self)),
            "placeEmbedded"|"placeLinked"|"smart"|"smartCopy"|"smartEdit"|"smartReplace"|"smartExport"|"sourceOriginal"
            |"smartReset"|"smartUnpack"|"smartUpdate"|"smartEmbed"=>{
                if let Err(e)=state.smart.command(self,id){state.problem=Some(e);}
            }
            "place"=>{
                state.picking=Some((Owner::new(self),self.editor.doc().active));
                self.requests.push(Request::Open);
            }
            "exportSettings"=>state.defaults=Some(state.prefs.for_document(self.editor.doc())),
            "quick"|"layerPng"|"layerPngCanvas"=>{
                let layer=self.editor.doc().active_layer();
                let current=id!="quick";
                let (settings,name)=if current{
                    (Settings::layer(layer.id,id=="layerPng"),output::safe_name(layer.name.trim_end_matches(".png")))
                }else{(state.prefs.for_document(self.editor.doc()).settings,self.projects.current.title.clone())};
                let format=settings.format;
                let recipe=Batch{prefix:name.clone(),formats:vec![format],settings,..Default::default()};
                if let Err(e)=Plan::new(self.editor.doc(),recipe)
                    .and_then(|p|state.begin(self,p,format,&name,!current&&state.prefs.library)){
                    state.problem=Some(e);
                }
            }
            "export"|"exportWeb"|"exportLayers"|"batchExport"|"exportLayer"=>{
                state.form=Some(panel::Form::new(self,id,&state.prefs));
            }
            _=>{}
        }
        self.interchange=state;
        self.context.request_repaint();
    }
    pub fn interchange_open(&mut self,path:Option<PathBuf>)->bool{
        if self.interchange.smart.picking(){
            let mut state=std::mem::take(&mut self.interchange);
            if let Err(e)=state.smart.open(self,path){state.problem=Some(e);}
            self.interchange=state;
            self.context.request_repaint();
            return true;
        }
        if let Some(dialog)=self.interchange.exchange.as_mut()&&dialog.picker{
            dialog.receive(path);
            self.context.request_repaint();
            return true;
        }
        let Some((owner,layer))=self.interchange.picking.take()else{return false;};
        if let Some(path)=path{
            if owner.matches(self)&&layer==self.editor.doc().active{
                self.interchange.placement=Some(placing::Place::new(owner,layer,path));
            }else{self.interchange.problem=Some(CHANGED.into());}
        }
        true
    }
    pub fn interchange_save(&mut self,path:Option<PathBuf>)->bool{
        if self.history_tools.picking_comps(){
            self.resolve_comp_export(path);
            return true;
        }
        if self.interchange.smart.saving(){
            let mut state=std::mem::take(&mut self.interchange);
            if let Err(e)=state.smart.save(self,path){state.problem=Some(e);}
            self.interchange=state;
            self.context.request_repaint();
            return true;
        }
        let Some(pick)=self.interchange.selected.take()else{return false;};
        if let Some(path)=path{
            let mut state=std::mem::take(&mut self.interchange);
            if let Err(e)=state.launch(self,pick,path,false){state.problem=Some(e);}
            self.interchange=state;
        }
        true
    }
    pub fn interchange_back(&mut self)->bool{
        let state=&mut self.interchange;
        if state.problem.take().is_some(){return true;}
        if state.smart.back(){return true;}
        if let Some(dialog)=state.exchange.as_mut(){
            if dialog.back(){state.exchange=None;}
            return true;
        }
        if let Some(job)=&mut state.job{job.task.cancel();return true;}
        state.selected.take().is_some()||state.picking.take().is_some()||state.defaults.take().is_some()
            ||state.placement.take().is_some()||state.form.take().is_some()
    }
    pub fn interchange_ui(&mut self,ctx:&Context){
        let mut state=std::mem::take(&mut self.interchange);
        if let Some(message)=&state.problem{
            let mut close=false;
            let response=egui::Modal::new("export-note".into()).show(ctx,|ui|{
                ui.set_width((ctx.screen_rect().width()-48.).clamp(160.,410.));
                panel::heading(ui,"文件交换");
                ui.label(message);
                if ui.button("知道了").clicked(){close=true;}
            });
            if close||response.should_close(){state.problem=None;}
        }else if state.smart.modal(){
            if let Err(e)=state.smart.ui(self,ctx){state.problem=Some(e);}
        }else if let Some(job)=&state.job{
            egui::Modal::new("export-active".into()).show(ctx,|ui|{
                ui.set_width((ctx.screen_rect().width()-48.).clamp(160.,384.));
                panel::heading(ui,"正在导出");
                let done=job.progress.load(Ordering::Relaxed);
                ui.horizontal(|ui|{ui.spinner();ui.label(format!("已处理 {done} / {} 项",job.total));});
                ui.add(egui::ProgressBar::new(done as f32/job.total as f32).animate(true));
                if ui.button("取消").clicked(){job.task.cancel();}
            });
        }else if let Some(mut dialog)=state.exchange.take(){
            if dialog.show(self,ctx){state.exchange=Some(dialog);}
        }else if let Some(mut defaults)=state.defaults.take(){
            match panel::preferences(ctx,&mut defaults){
                panel::Decision::Accept=>{
                    defaults.normalize();
                    state.prefs=defaults;
                    state.changed=self.data.is_absolute();
                    self.message="导出首选项已更新".into();
                }
                panel::Decision::Stay=>state.defaults=Some(defaults),
                _=>{}
            }
        }else if let Some(mut p)=state.placement.take(){
            match p.show(ctx){
                panel::Decision::Accept=>p.begin(self),
                panel::Decision::Stay=>state.placement=Some(p),
                _=>{}
            }
        }else if state.selected.is_none()&&let Some(mut f)=state.form.take(){
            match f.show(self,ctx){
                panel::Decision::Close=>{},
                panel::Decision::Original=>{
                    if let Err(e)=state.smart.recover(self){state.problem=Some(e);}
                }
                panel::Decision::Defaults=>{state.defaults=Some(state.prefs.for_document(self.editor.doc()));state.form=Some(f);}
                action=>{
                    if action==panel::Decision::Accept{
                        let plan=f.plan(self.editor.doc());
                        if let Err(e)=plan.and_then(|p|state.begin(self,p,f.format(),&f.recipe.prefix,f.library)){
                            state.problem=Some(e);
                        }
                    }
                    state.form=Some(f);
                }
            }
        }
        if !state.modal()&&let Err(e)=state.smart.toolbar(self,ctx){state.problem=Some(e);}
        self.interchange=state;
    }
}
