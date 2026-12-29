//! The page editor owns a draft only. Drag, distribution, undo and export
//! do not mutate the project. Apply publishes one checked transaction.
use super::*;
use mousedraw_edits::regions::{self as data,Kind,Item,BoxPx,Book,Division,frame as picture};
use mousedraw_output as output;
use crate::{Event,Request,dock::chrome::section,widgets::{color,icon,sep}};
use egui::{Align2,Context,FontId,Key,Modifiers,Painter,Sense};
use std::{collections::BTreeSet,sync::Arc,path::PathBuf,time::Duration};
mod board;
mod controls;
mod model;
mod export;
mod preview;
#[cfg(test)]mod tests;
use model::{Draft,LayoutTool,Contents};
use board::{Drag,Pinch};
use export::Delivery;
use preview::Proof;

const MIB:usize=1<<20;
type Point=[f64;2];
const ROOT:&str=mousedraw_paths::ROOT;
struct Row{
    id:u64,key:String,name:String,area:Option<BoxPx>,hidden:bool,indent:usize,
}
struct Setup{
    boards:Book,slices:Book,layers:Vec<Row>,selected:Vec<u64>,selection:Option<BoxPx>,
    extent:Option<BoxPx>,old:Option<picture::Spec>,
}
impl Setup{
    fn scan(doc:&Document,selected:Vec<u64>,all:bool,ctx:&WorkContext)->Result<Self>{
        let boards=Book::read(doc,Kind::Boards)?;
        let mut slices=Book::read(doc,Kind::Slices)?;
        let size=doc.dimensions();
        let mut layers=vec![];
        let mut extent=None;
        if all||slices.items.iter().any(|s|s.linked.is_some()){
            let w=Work::new(ctx,4*MIB);
            for l in &doc.layers{
                ctx.checkpoint()?;
                let key=data::layer_key(l);
                if !all&&!slices.items.iter().any(|v|v.linked.as_ref()==Some(&key)){continue;}
                let area=if l.group{None}else{
                    metrics::bounds(&l.pixels,size,&w)?.and_then(|r|data::intersect(r.map(f64::from),size))
                };
                layers.push(Row{id:l.id,key,area,name:l.name.clone(),hidden:!l.visible,indent:doc.ancestors(l.id).count()});
            }
            for i in 0..layers.len(){
                let id=layers[i].id;
                if doc.layer(id).is_some_and(|l|l.group){
                    layers[i].area=data::union(layers.iter().filter(|v|doc.inside(v.id,id)).filter_map(|v|v.area));
                }
            }
            for v in &mut slices.items{
                if let Some(ref k)=v.linked&&let Some(b)=layers.iter().find(|l|&l.key==k).and_then(|l|l.area){v.area=b;}
            }
            extent=data::union(layers.iter().filter(|v|selected.contains(&v.id)).filter_map(|v|v.area));
        }
        let selection=if all{doc.selection.as_ref().and_then(|v|v.bounds()).and_then(|b|data::intersect(b.map(f64::from),size))}else{None};
        let old=picture::Spec::read(doc.active_layer(),size);
        Ok(Self{boards,slices,layers,selected,selection,extent,old})
    }
}
#[derive(Default)]
struct Overlay{
    key:u64,stamp:u64,root:Option<Arc<str>>,size:[u32;2],linked:bool,
    ready:Option<Setup>,reading:Option<Ticket<Setup>>,auto:Vec<BoxPx>,
}
impl Overlay{
    fn sync(&mut self,d:&Desk){
        if let Some(job)=&mut self.reading{
            if let Some(r)=job.try_take(){
                self.reading=None;
                self.ready=r.ok();
                if let Some(set)=&self.ready{
                    self.linked=set.slices.items.iter().any(|i|i.linked.is_some());
                    if set.slices.automatic{
                        self.auto=data::gaps(&set.slices.items,self.size,1024).unwrap_or_default();
                    }
                }
            }else{d.context.request_repaint_after(Duration::from_millis(32));}
        }
        let doc=d.editor.doc();
        let key=d.projects.current.key;
        let root=doc.metadata.get(ROOT);
        let stable=match (root,&self.root){(None,None)=>true,(Some(a),Some(b))=>Arc::ptr_eq(a,b),_=>false};
        if self.key==key&&stable&&self.size==doc.dimensions()&&(!self.linked||self.stamp==d.editor.revision()){return;}
        if d.paint.busy()||d.editor.drawing(){return;}
        self.key=key;self.size=doc.dimensions();self.stamp=d.editor.revision();
        self.root=root.cloned();
        self.reading=None;self.auto.clear();
        if !stable||root.is_none(){self.ready=None;self.linked=false;}
        if let Some(v)=root&& (v.contains("\"artboards\"")||v.contains("\"slices\"")){
            let copy=doc.clone();
            let cap=v.len().saturating_mul(6).max(4*MIB);
            self.reading=d.resources.queue().and_then(|q|q.submit(Priority::Background,cap,
                move|ctx|Setup::scan(&copy,vec![],false,ctx))).ok();
            if self.reading.is_some(){d.context.request_repaint_after(Duration::from_millis(30));}
        }
    }
}
#[derive(Default)]
pub(super) struct Regions{
    opening:Option<(Target,u16,Ticket<Setup>)>,panel:Option<Box<Panel>>,overlay:Overlay,
}
impl Regions{
    pub fn open(&self)->bool{self.opening.is_some()||self.panel.is_some()}
    pub fn cancel(&mut self)->bool{
        if self.opening.take().is_some(){return true;}
        let Some(mut p)=self.panel.take()else{return false;};
        if p.drag.is_some()||p.pinch.is_some(){p.interrupt();self.panel=Some(p);}
        else if let Some(batch)=p.delivery.as_mut(){batch.cancel();self.panel=Some(p);}
        else if p.awaiting{self.panel=Some(p);}
        true
    }
    pub fn reset(&mut self){
        if let Some(panel)=&mut self.panel{panel.proof=Default::default();}
    }
    pub fn interrupt(&mut self){if let Some(p)=&mut self.panel{p.interrupt();}}
    pub fn history(&mut self,redo:bool)->bool{
        if let Some(p)=&mut self.panel{p.undo(redo);return true;}
        false
    }
    pub fn accept(&mut self)->bool{if let Some(p)=&mut self.panel{p.apply=true;return true;}false}
}
struct Panel{
    target:Target,setup:Setup,draft:Draft,
    size:[u32;2],view:View,title:String,left:bool,inspector:bool,tab:usize,tool:LayoutTool,
    scale:Division,align:usize,snap:bool,zoom_fit:bool,
    drag:Option<Drag>,pinch:Option<Pinch>,hover:Option<Pos2>,
    history:Vec<Draft>,redo:Vec<Draft>,control:Option<Draft>,auto:Vec<BoxPx>,
    delivery:Option<Delivery>,awaiting:bool,proof:Proof,
    message:String,apply:bool,dismiss:bool,advanced:bool,
}
impl Desk{
    pub(super) fn open_regions(&mut self,cmd:u16){
        let doc=self.editor.doc().clone();
        if cmd==69{
            self.edit_pixels("显示切片",|d,_|{
                let mut book=Book::read(d,Kind::Slices)?;
                if book.items.is_empty(){return Err("请先新建切片".into());}
                book.visible=!book.visible;book.save(d)
            });
            return;
        }
        let target=Target::new(self);
        let ids=self.selected_layers();
        let cap=doc.metadata.get(ROOT).map_or(0,|t|t.len()).saturating_mul(8).max(12*MIB);
        match self.resources.queue().and_then(|q|q.submit(Priority::Interactive,cap,move|ctx|{
            Setup::scan(&doc,ids,true,ctx)
        })){
            Ok(task)=>self.geometry.regions.opening=Some((target,cmd,task)),
            Err(e)=>self.message=e,
        }
        self.context.request_repaint();
    }
    pub(super) fn tick_regions(&mut self){
        if self.geometry.regions.opening.is_some(){
            let state=self.geometry.regions.opening.as_mut().and_then(|(_,_,job)|job.try_take());
            if let Some(result)=state{
                let Some((target,cmd,_))=self.geometry.regions.opening.take()else{return;};
                if !target.matches(self){self.message="原工程已改变，请重新打开区域编辑".into();return;}
                match result.and_then(|s|Panel::new(self,target,cmd,s)){
                    Ok(panel)=>self.geometry.regions.panel=Some(Box::new(panel)),
                    Err(e)=>self.message=e,
                }
            }else{self.context.request_repaint_after(Duration::from_millis(12));}
        }
        if self.geometry.regions.open(){return;}
        let mut overlay=std::mem::take(&mut self.geometry.regions.overlay);
        overlay.sync(self);
        self.geometry.regions.overlay=overlay;
    }
    pub(crate) fn regions_file(&mut self,event:&Event)->bool{
        let Some(mut panel)=self.geometry.regions.panel.take()else{return false;};
        let handled=panel.handle_files(self,event);
        self.geometry.regions.panel=Some(panel);
        handled
    }
    pub(super) fn regions_ui(&mut self,ctx:&Context){
        if self.geometry.regions.opening.is_some(){
            egui::Modal::new("loading-regions".into()).show(ctx,|ui|{
                ui.horizontal(|ui|{
                    ui.spinner();ui.label("正在读取图层边界");
                    if ui.button("取消").clicked(){self.geometry.regions.opening=None;}
                });
            });
            return;
        }
        let Some(mut p)=self.geometry.regions.panel.take()else{return;};
        if !p.target.matches(self){self.message="画布已改变，保留原工程".into();ctx.request_repaint();return;}
        p.poll_delivery(self);
        p.show(self,ctx);
        if p.delivery.is_some()||p.awaiting{p.dismiss=false;p.apply=false;p.advanced=false;}
        if p.dismiss{return;}
        if p.advanced{
            p.advanced=false;
            let items=p.export_list(false).and_then(|v|{
                if v.iter().any(|a|a.layers.is_some()||a.background.is_some()||a.format=="none"){
                    return Err("独立图层、底色和清单请选择直接导出".into());
                }
                Ok(v.into_iter().map(|a|(a.name.clone(),a.export_area())).collect())
            });
            match items{Ok(v)=>{self.export_regions(v);return;},Err(e)=>p.message=e}
        }
        if std::mem::take(&mut p.apply){
            if let Err(e)=p.confirm(self){p.message=e;}
            else{return;}
        }
        self.geometry.regions.panel=Some(p);
    }
    pub(crate) fn region_overlay(&self,ui:&Ui){
        if self.geometry.active()||self.geometry.modal(){return;}
        let state=&self.geometry.regions.overlay;
        let Some(loaded)=&state.ready else{return;};
        let painter=ui.painter_at(self.view.rect);
        if loaded.boards.visible{board::overlay(&painter,&self.view,&loaded.boards,&[],None,false);}
        if loaded.slices.visible{board::overlay(&painter,&self.view,&loaded.slices,&state.auto,None,false);}
    }
    pub(super) fn regions_pointer(&mut self,p:Pointer,pos:Pos2)->bool{
        let Some(panel)=&mut self.geometry.regions.panel else{return false;};
        if panel.drag.is_none()&&panel.pinch.is_none()&&(self.input.ui.is_some()||self.context.memory(|m|m.any_popup_open())){return false;}
        let result=panel.pointer(p,pos,self.raw.modifiers,self.input.space);
        if result{self.context.request_repaint();}
        result
    }
}
