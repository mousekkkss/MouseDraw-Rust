use super::*;
use std::sync::atomic::{AtomicUsize,Ordering};
use serde_json::{json,Value};
use output::{Destination,Format,Settings};
pub(super) struct Delivery{
    entries:Vec<Item>,extension:String,
    task:Option<Ticket<output::Report>>,share:Option<PathBuf>,done:Arc<AtomicUsize>,
    cancelled:bool,
}
impl Delivery{
    pub(super) fn cancel(&mut self){
        self.cancelled=true;
        if let Some(t)=&self.task{t.cancel();}
    }
    pub(super) fn status(&self)->String{
        if self.cancelled{"正在取消导出".into()}else if self.task.is_none(){"选择保存位置".into()}
        else{format!("正在导出　{} / {}",self.done.load(Ordering::Relaxed),self.entries.len())}
    }
    fn start(&mut self,d:&Desk,path:PathBuf)->Result<()>{
        if d.projects.current.path.as_ref()==Some(&path)||d.projects.current.source.as_ref()==Some(&path){return Err("请勿覆盖打开的工程".into());}
        if !d.android&&!path.extension().and_then(|v|v.to_str()).is_some_and(|v|v.eq_ignore_ascii_case(&self.extension)){
            return Err(format!("本次输出需要 .{} 扩展名",self.extension));
        }
        if self.cancelled{return Err("已取消导出".into());}
        if d.android{self.share=Some(path.clone());}
        let queue=d.resources.queue()?;
        let cap=queue.stats().memory_limit.min(if d.android{512*MIB}else{1536*MIB});
        let doc=d.editor.doc().clone();
        let items=self.entries.clone();
        let done=self.done.clone();
        let dest=if self.extension=="zip"{Destination::Archive(path,if d.android{2u64<<30}else{8u64<<30})}else{Destination::File(path)};
        self.task=Some(queue.submit(Priority::Background,cap,move |ctx|{
            output::deliver_with(&dest,items.len(),cap,ctx,
                |i,budget,ctx|prepare(&doc,&items[i],budget,ctx),
                |n,_,_|done.store(n,Ordering::Relaxed))
        })?);
        Ok(())
    }
}
fn encoding(v:&str)->Result<Option<Format>>{
    if v=="none"{return Ok(None);}
    Format::ALL.into_iter().find(|f|f.extension()==v).map(Some).ok_or_else(||"请选择支持的输出格式".into())
}
fn filter_layers(doc:&mut Document,ids:&[String])->Result<()>{
    let requested:BTreeSet<_>=ids.iter().collect();
    let keep:BTreeSet<_>=doc.layers.iter().filter(|l|requested.contains(&data::layer_key(l))).map(|l|l.id).collect();
    if keep.is_empty(){return Err("画板中没有指定图层，请重新选择".into());}
    let mut include=keep.clone();
    for l in &doc.layers{
        if keep.contains(&l.id){include.extend(doc.ancestors(l.id).map(|q|q.id));}
        if doc.ancestors(l.id).any(|q|keep.contains(&q.id)){include.insert(l.id);}
    }
    doc.layers.retain(|l|include.contains(&l.id));
    let Some(active)=doc.layers.iter().rev().find(|l|!l.group)else{return Err("指定范围内没有普通图层".into());};
    doc.active=active.id;doc.edit_mask=false;
    let mut seen=BTreeSet::new();
    for l in &mut doc.layers{
        if seen.insert(l.parent)&&l.clip{l.clip=false;}
        if l.link.is_some_and(|id|!include.contains(&id)){l.link=None;}
    }
    mousedraw_smart::prune(doc);
    canvas::effect::prune(doc);
    canvas::vector_mask::prune(doc);
    doc.canonicalize()?;doc.validate()
}
pub(super) fn prepare(doc:&Document,item:&Item,budget:usize,ctx:&WorkContext)->Result<(Option<output::Item>,Value)>{
    ctx.checkpoint()?;
    let [x,y,w,h]=item.area;
    let mut metadata=json!({"id":item.id,"title":item.name,"x":x,"y":y,"w":w,"h":h,"bleed":item.bleed,
        "alt":item.alt,"url":item.url,"text":item.text,"message":item.message,"target":item.target,"scale":item.scale});
    let Some(format)=encoding(&item.format)?else{return Ok((None,metadata));};
    let mut scene=doc.clone();
    scene.selection=None;
    if let Some(ids)=&item.layers{filter_layers(&mut scene,ids)?;}
    let [left,top,a,b]=item.export_area();
    if a<=0||b<=0||!item.scale.is_finite()||!(0.05..=8.).contains(&item.scale){return Err("区域尺寸或倍率无效".into());}
    let size=[a,b].map(|v|((v as f64*f64::from(item.scale)).round() as u32).max(1));
    if size.iter().any(|&n|n>canvas::MAX_SIDE){return Err("输出尺寸超过上限，请缩小倍率".into());}
    scene.paper=item.background.map(|[r,g,b]|canvas::rgba16([r,g,b,255]));
    let mut settings=Settings{format,alpha:format!=Format::Jpeg,paper:scene.paper.is_some(),quality:item.quality.clamp(1,100),
        embed:scene.assets.contains_key(mousedraw_interchange::ICC_KEY),..Default::default()};
    if format.layered()||scene.paper.is_some(){
        // Preserve all native masks and layer order for PSD, PSB and ORA.
        let mut work=Work::new(ctx,budget.saturating_mul(3)/4);
        let layout=Layout::canvas(scene.dimensions(),[a as u32,b as u32],[-left,-top]);
        if scene.dimensions()!=layout.size||left!=0||top!=0{layout.apply(&mut scene,&mut work)?;}
        if scene.dimensions()!=size{metrics::resize(&mut scene,size,Kernel::Cubic,&mut work)?;}
    }else{
        settings.area=Some([left,top,a,b]);
        if size!=[a as u32,b as u32]{settings.image=Some(size);}
    }
    if let Some(bg)=item.background{metadata["background"]=json!(bg);}
    let name=format!("{}.{}",output::safe_name(&item.name),format.extension());
    Ok((Some(output::Item{doc:scene,settings,size,name,variant:item.name.clone()}),metadata))
}
impl Panel{
    pub(super) fn export_list(&self,all:bool)->Result<Vec<Item>>{
        let draft=&self.draft;
        let mut items=draft.book.items.iter().enumerate().filter(|(i,_)|all||draft.selected.contains(i))
            .map(|(_,v)|v.clone()).collect::<Vec<_>>();
        if items.is_empty(){return Err("请选择要输出的区域".into());}
        if items.iter().any(|r|r.name.trim().is_empty()){return Err("请填写区域名称".into());}
        if all&&draft.book.automatic{
            for (i,b) in data::gaps(&draft.book.items,self.size,1024)?.into_iter().enumerate(){
                let mut entry=Item::new(Kind::Slices,i,b);entry.id=format!("auto-{}",i+1);
                entry.name=format!("自动切片 {:02}",i+1);items.push(entry);
            }
        }
        Ok(items)
    }
    pub(super) fn export(&mut self,d:&mut Desk,all:bool)->Result<()>{
        if self.delivery.is_some()||self.awaiting{return Err("请先完成上一次导出".into());}
        if d.editor.doc().layers.iter().any(canvas::effect::editing){return Err("请先完成图层的原稿编辑".into());}
        let items=self.export_list(all)?;
        let archive=all||items.len()>1;
        let title=if archive{format!("{} - {}",d.projects.current.title,self.draft.book.kind.noun())}else{items[0].name.clone()};
        let ext=if archive{"zip"}else{encoding(&items[0].format)?.map_or("json",Format::extension)};
        self.delivery=Some(Delivery{entries:items,extension:ext.into(),task:None,share:None,done:Default::default(),cancelled:false});
        d.requests.push(Request::SaveAs{name:format!("{}.{ext}",output::safe_name(&title))});
        self.message.clear();Ok(())
    }
    pub(super) fn poll_delivery(&mut self,d:&mut Desk){
        let Some(job)=&mut self.delivery else{return;};
        let Some(task)=&mut job.task else{
            if job.cancelled{self.message="已取消导出".into();self.delivery=None;}
            return;
        };
        let Some(result)=task.try_take()else{d.context.request_repaint_after(Duration::from_millis(30));return;};
        match result{
            Ok(report)=>{
                if let Some(path)=job.share.take(){d.requests.push(Request::Share(path));}
                self.message=format!("已导出 {} 项  {}",report.count,report.warnings.join(" · "));
            }
            Err(e)=>self.message=e,
        }
        self.delivery=None;
    }
    pub(super) fn handle_files(&mut self,d:&mut Desk,event:&Event)->bool{
        if self.awaiting&&matches!(event,Event::OpenCancelled){self.awaiting=false;return true;}
        if self.draft.spec.is_some()&&let Event::Open(path)=event{
            self.awaiting=false;
            let old=self.draft.clone();self.draft.source=Contents::File(path.clone());
            if let Some(spec)=&mut self.draft.spec{spec.reset();spec.fit=picture::Fit::Cover;}
            self.remember(old);self.tool=LayoutTool::Content;self.tab=1;
            return true;
        }
        if let Some(job)=&mut self.delivery&&job.task.is_none()&&let Event::SavePath(path)=event{
            if let Some(path)=path{
                if let Err(e)=job.start(d,path.clone()){self.message=e;self.delivery=None;}
            }else{self.delivery=None;self.message="已取消导出".into();}
            return true;
        }
        false
    }
}
