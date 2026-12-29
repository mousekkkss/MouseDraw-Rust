//! Color management is bound to the active project and an immutable revision.
//! A full-screen proof uses an independent red-fastest cube. It is never
//! committed to raster layers, editable sources or export data.
use super::*;
use crate::{Event,Request,dock::chrome::{cell,section},widgets::icon};
use fx::icc::{self,Settings,Kind,Profile,Lut,View,Spot,ASSIGNED,TARGET,SETTINGS,LEGACY};
use lucide_icons::Icon;
use std::{sync::Arc,collections::BTreeMap};
mod file;
mod window;

#[derive(Clone,Default)]
pub(super) struct DisplayCache{
    source:Option<Arc<[u8]>>,proof:Option<Arc<[u8]>>,settings:Option<Arc<str>>,legacy:Option<Arc<str>>,table:Option<Lut>
}
fn same<T:?Sized>(a:Option<&Arc<T>>,b:Option<&Arc<T>>)->bool{
    match (a,b){(Some(x),Some(y))=>Arc::ptr_eq(x,y),(None,None)=>true,_=>false}
}
impl DisplayCache{
    fn matches(&self,d:&Document)->bool{
        same(self.source.as_ref(),d.assets.get(ASSIGNED))&&same(self.proof.as_ref(),d.assets.get(TARGET))
            &&same(self.settings.as_ref(),d.metadata.get(SETTINGS))&&same(self.legacy.as_ref(),d.metadata.get(LEGACY))
    }
    fn new(d:&Document,table:Option<Lut>)->Self{
        Self{source:d.assets.get(ASSIGNED).cloned(),proof:d.assets.get(TARGET).cloned(),settings:d.metadata.get(SETTINGS).cloned(),legacy:d.metadata.get(LEGACY).cloned(),table}
    }
    fn empty(&self)->bool{self.source.is_none()&&self.settings.is_none()&&self.legacy.is_none()}
}
#[cfg(test)]
fn lattice(transform:impl Fn([u16;3])->[u16;3])->Lut{
    const SIDE:usize=icc::SIDE;
    (0..SIDE.pow(3)).map(|i|{
        let q=[i%SIDE,i/SIDE%SIDE,i/(SIDE*SIDE)].map(|x|((x*65535+16)/32) as u16);
        let [r,g,b]=transform(q);[r,g,b,65535]
    }).collect::<Vec<_>>().into()
}

#[derive(Clone,Copy,Debug,PartialEq,Eq)]
enum Mode{Assign,Convert,Proof,Samples}
impl Mode{
    fn label(self)->&'static str{
        match self{Self::Assign=>"指定",Self::Convert=>"转换",Self::Proof=>"校样",Self::Samples=>"取样"}
    }
    fn title(self)->&'static str{
        match self{Self::Assign=>"指定配置文件",Self::Convert=>"转换配置文件",Self::Proof=>"校样设置",Self::Samples=>"颜色取样器"}
    }
}
#[derive(Clone,PartialEq)]
struct Draft{
    mode:Mode,assigned:Profile,destination:Profile,options:Settings,view:View,copy:bool,convert_intent:u8,convert_bpc:bool,
}
impl Draft{
    fn new(s:&Settings,mode:Mode,view:View,force:bool)->Self{
        let destination=if matches!(s.assigned.kind,Kind::None|Kind::Srgb){Kind::P3}else{Kind::Srgb};
        Self{mode,assigned:s.assigned.clone(),destination:Profile::builtin(destination),options:s.clone(),view,copy:force,convert_intent:1,convert_bpc:true}
    }
    fn settings(&self,initial:&Settings)->Settings{
        match self.mode{
            Mode::Assign=>Settings{assigned:self.assigned.clone(),embed:self.options.embed,..initial.clone()},
            Mode::Convert=>Settings{embed:self.options.embed,..initial.clone()},
            Mode::Proof=>Settings{samples:initial.samples.clone(),embed:initial.embed,..self.options.clone()},
            Mode::Samples=>Settings{embed:initial.embed,..self.options.clone()},
        }
    }
    fn view(&self)->View{
        match self.mode{
            Mode::Proof=>self.view,Mode::Samples=>View{proof:true,gamut:self.view.gamut},
            _=>View::default(),
        }
    }
}
enum Decision{Wait,Cancel,Apply}
struct Panel{
    origin:Origin,
    initial:Settings,
    draft:Draft,
    reading:Option<Ticket<Settings>>,
    transfer:file::Transfer,
    id:usize,
    size:u32,
    moving:Option<usize>,
    dirty:bool,
    display:proof::Display,
    image:Option<icc::Image>,
    preview:Option<Ticket<(icc::Image,icc::PreviewColors)>>,
    conversion:Option<Ticket<Document>>,
    samples:Vec<icc::Sample>,
    outside:f64,
    error:String,
    note:String,
    force:bool,
}
impl Panel{
    fn new(d:&Desk,mode:Mode,view:View)->Result<Self,String>{
        let doc=d.editor.doc().clone();
        let force=icc::issue(&doc).is_some();
        let source=d.resources.queue()?.submit(Priority::Background,48<<20,move|ctx|{
            ctx.checkpoint()?;Settings::read(&doc)
        })?;
        let initial=Settings::default();
        let draft=Draft::new(&initial,mode,view,force);
        Ok(Self{origin:Origin::capture(d),initial,draft,reading:Some(source),transfer:Default::default(),id:0,size:1,moving:None,
            dirty:true,display:Default::default(),image:None,preview:None,conversion:None,samples:vec![],outside:0.,error:String::new(),note:String::new(),force})
    }
    fn busy(&self)->bool{
        self.reading.is_some()||self.transfer.busy()||self.preview.is_some()||self.conversion.is_some()
    }
    fn invalidate(&mut self){
        if let Some(ticket)=self.preview.take(){ticket.cancel()}
        self.error.clear();self.dirty=true
    }
    fn refresh(&mut self,d:&mut Desk,ctx:&Context){
        self.receive_file(d);
        if let Some(settings)=self.reading.as_mut().and_then(Ticket::try_take){
            self.reading=None;
            match settings{
                Ok(s)=>{
                    self.initial=s;
                    self.draft=Draft::new(&self.initial,self.draft.mode,self.draft.view,self.force);
                    if let Some(p)=self.initial.samples.first(){self.size=p.size}
                }
                Err(e)=>{
                    self.note=format!("{e}。可重新指定 RGB 工作空间。取消会保留原始数据。");
                    self.draft.mode=Mode::Assign
                }
            }
        }
        if let Some(result)=self.preview.as_mut().and_then(Ticket::try_take){
            self.preview=None;
            match result{
                Ok((image,proof))=>{
                    self.image=Some(image);self.display.show_proof(ctx,proof.picture);self.samples=proof.samples;
                    self.outside=proof.outside;self.error.clear()
                }
                Err(e)=>self.error=e,
            }
        }
        if !self.dirty||self.reading.is_some()||self.conversion.is_some(){return}
        self.dirty=false;
        let prior=self.image.clone();
        let doc=d.editor.doc().clone();
        let draft=self.draft.clone();let source=self.initial.clone();
        let limit=if d.android{440}else{680};
        let submit=d.resources.queue().and_then(|q|q.submit(Priority::Background,92<<20,move|ctx|{
            let image=if let Some(img)=prior{img}else{icc::Image::new(&doc,limit,ctx)?};
            let target=(draft.mode==Mode::Convert).then_some((&draft.destination,draft.convert_intent,draft.convert_bpc));
            let preview=icc::preview(&doc,&image,&source,&draft.settings(&source),draft.view(),target,ctx)?;
            Ok((image,preview))
        }));
        match submit{Ok(t)=>self.preview=Some(t),Err(e)=>self.error=e}
    }
    fn convert(&mut self,d:&Desk)->Result<(),String>{
        let doc=d.editor.doc().clone();
        let draft=self.draft.clone();
        let src=draft.settings(&self.initial);
        let budget=icc::working_bytes(&doc,draft.copy);
        self.conversion=Some(d.resources.queue()?.submit(Priority::Background,budget,move|ctx|{
            icc::convert(&doc,&src,draft.destination,draft.convert_intent,draft.convert_bpc,draft.copy,budget,ctx)
        })?);
        Ok(())
    }
}

#[derive(Default)]
pub(super) struct State{
    flags:BTreeMap<u64,View>,
    applied:Option<(u64,View)>,
    job:Option<Ticket<Option<Lut>>>,
    panel:Option<Box<Panel>>,
}
impl State{
    pub fn modal(&self)->bool{self.panel.is_some()}
    pub fn busy(&self)->bool{self.job.is_some()||self.panel.as_ref().is_some_and(|p|p.busy()||p.dirty)}
    pub fn reset_graphics(&mut self){
        if let Some(p)=self.panel.as_mut(){p.display=Default::default();p.invalidate()}
    }
    pub fn cancel(&mut self)->bool{
        let Some(p)=self.panel.as_mut()else{return false};
        if !p.transfer.busy(){
            if let Some(t)=p.conversion.take(){t.cancel();p.note="已取消转换".into()}
            else{self.panel=None}
        }
        true
    }
    fn set(&mut self,project:u64,view:View){
        if view==View::default(){self.flags.remove(&project);}
        else{self.flags.insert(project,view);}
    }
    pub fn command(&mut self,d:&mut Desk,code:u16)->Result<(),String>{
        let project=d.projects.current.key;
        let mut flags=self.flags.get(&project).copied().unwrap_or_default();
        let mode=match code{
            395=>Mode::Assign,396=>Mode::Convert,397=>Mode::Proof,398=>Mode::Samples,
            399|400=>{
                let (flag,name)=if code==399{(&mut flags.proof,"校样颜色")}else{(&mut flags.gamut,"色域警告")};
                *flag=!*flag;
                d.message=format!("{}{}",if *flag{"已开启"}else{"已关闭"},name);
                self.set(project,flags);return Ok(())
            }
            _=>return Err("未知色彩操作".into()),
        };
        self.panel=Some(Box::new(Panel::new(d,mode,flags)?));Ok(())
    }
    fn apply(&mut self,d:&mut Desk)->Result<(),String>{
        let Some(p)=self.panel.as_mut()else{return Ok(())};
        if !p.origin.matches(d){return Err("工程内容有变化，未更新颜色设置".into())}
        if p.draft.mode==Mode::Convert{return p.convert(d)}
        let settings=p.draft.settings(&p.initial);
        if p.initial!=settings||!p.note.is_empty()&&p.draft.mode==Mode::Assign{
            d.editor.edit(p.draft.mode.title(),|doc|settings.apply(doc))?;
            d.after_history();
        }
        if p.draft.mode==Mode::Proof{
            let flags=p.draft.view;self.set(d.projects.current.key,flags)
        }
        self.panel=None;Ok(())
    }
    fn finish(&mut self,d:&mut Desk,out:Document)->Result<(),String>{
        let Some(p)=self.panel.as_ref()else{return Ok(())};
        if !p.origin.matches(d){return Err("工程内容有变化，未覆盖原稿".into())}
        if p.draft.copy{d.open_generated(out,"颜色转换副本".into());}
        else{
            d.editor.edit("转换配置文件",|doc|{*doc=out;Ok(())})?;
            d.after_history();
        }
        self.panel=None;
        Ok(())
    }
    pub fn windows(&mut self,d:&mut Desk,ctx:&Context){
        let Some(p)=self.panel.as_mut()else{return};
        if !p.origin.matches(d)&&!p.transfer.busy(){
            self.panel=None;d.message="工程或选择已变化，已关闭颜色设置".into();return
        }
        p.refresh(d,ctx);
        let result=if let Some(done)=p.conversion.as_mut().and_then(Ticket::try_take){
            p.conversion=None;done.and_then(|out|self.finish(d,out))
        }else{
            match p.window(d,ctx){
                Decision::Apply=>self.apply(d),
                Decision::Cancel=>{self.cancel();Ok(())}
                Decision::Wait=>Ok(())
            }
        };
        if let Err(e)=result&&let Some(p)=self.panel.as_mut(){p.note=e}
    }
    #[cfg(test)]
    pub fn ready(&self)->std::result::Result<bool,String>{
        let p=self.panel.as_ref().ok_or("色彩窗口尚未打开")?;
        if !p.error.is_empty(){return Err(p.error.clone())}
        Ok(p.image.is_some()&&!p.busy()&&!p.dirty)
    }
}
impl Filters{
    pub fn display_lut(&self,doc:&Document)->Option<Lut>{
        if self.display.matches(doc){self.display.table.clone()}else{None}
    }
    pub(super) fn update_display(&mut self,d:&mut Desk,ctx:&Context){
        let project=d.projects.current.key;
        let state=&mut self.profiles;
        let doc=d.editor.doc();
        let flags=state.flags.get(&project).copied().unwrap_or_default();
        if state.applied!=Some((project,flags))||!self.display.matches(doc){
            if let Some(ticket)=state.job.take(){ticket.cancel()}
            state.applied=Some((project,flags));self.display=DisplayCache::new(doc,None);
            ctx.request_repaint();
            if !self.display.empty()||flags!=View::default(){
                let source=doc.clone();
                match d.resources.queue().and_then(|q|q.submit(Priority::Background,72<<20,move|ctx|{
                    ctx.checkpoint()?;let s=Settings::read(&source)?;
                    icc::display_lut(&s,flags,ctx)
                })){
                    Ok(ticket)=>state.job=Some(ticket),
                    Err(e)=>d.message=e,
                }
            }
        }
        if let Some(result)=state.job.as_mut().and_then(Ticket::try_take){
            state.job=None;
            match result{Ok(table)=>self.display.table=table,Err(e)=>d.message=format!("屏幕色彩转换未应用，{e}")}
            ctx.request_repaint();
        }
    }
}
#[cfg(test)]
mod tests{
    use super::*;
    use mousedraw_canvas::Depth;
    #[test]
    fn display_lut_is_red_fastest_and_never_changes_alpha_or_source(){
        let mut d=Document::new(2,1,Depth::Sixteen).unwrap();
        d.active_mut().pixels.row_mut(0,0,2)[0]=[103,204,305,406];
        let mut f=Filters::default();
        let toy=lattice(|[r,g,b]|[65535-r,b,g]);
        f.display=DisplayCache::new(&d,Some(toy.clone()));
        let map=f.display_lut(&d).unwrap();
        assert_eq!(map.len(),35937);
        assert_eq!(map[32],[0,0,0,65535]);
        assert_eq!(map[32*33],[65535,0,65535,65535]);
        assert_eq!(map[32*33*33],[65535,65535,0,65535]);
        assert!(map.iter().all(|p|p[3]==65535));
        assert_eq!(d.active_layer().pixels.pixel(0,0),[103,204,305,406]);
        d.metadata.insert(SETTINGS.into(),"{}".into());
        assert!(f.display_lut(&d).is_none());
    }
}
