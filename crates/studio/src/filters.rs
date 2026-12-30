//! Filter dialogs are local to one project and never edit the main document
//! while dragging. Workers consume immutable revisions and return transactions.
mod browser;
mod tablet;
mod profiles;
mod gallery;
mod develop;
mod liquify;
mod matte;
mod adjust;
mod manager;
mod proof;
mod mask;
use crate::{desk::Desk,dock::chrome::Chrome};
use egui::{Color32 as C,Context,Rect,Ui,vec2,pos2,Stroke,Sense,Frame,ScrollArea,RichText,TextureHandle};
use mousedraw_canvas::{effect,tiles::TilesToken,Blend,Document,SelectionToken};
use mousedraw_filters as fx;
use fx::{Job,Mask,Op,Output,Recipe,Stack,Step,Quality};
use mousedraw_workset::{Priority,Ticket};
use std::{collections::BTreeSet,time::Duration};

struct Origin{
    project:u64,
    revision:u64,
    layer:u64,
    pixels:TilesToken,
    selected:Option<SelectionToken>,
    target_mask:bool,
    mask:Option<TilesToken>
}
impl Origin{
    fn capture(d:&Desk)->Self{
        let doc=d.editor.doc();
        let l=doc.active_layer();
        Self{project:d.projects.current.key,revision:d.editor.revision(),layer:l.id,pixels:l.pixels.token(),
            selected:doc.selection.as_ref().map(|s|s.token()),target_mask:doc.edit_mask,mask:l.mask.as_ref().map(|m|m.token())}
    }
    fn matches(&self,d:&Desk)->bool{
        let doc=d.editor.doc();
        let l=doc.active_layer();
        !d.gallery.open&&!d.editor.drawing()&&self.project==d.projects.current.key&&self.revision==d.editor.revision()
            &&self.layer==doc.active&&self.target_mask==doc.edit_mask&&self.pixels.matches(&l.pixels)
            &&match (&self.selected,&doc.selection){(None,None)=>true,(Some(a),Some(b))=>a.matches(b),_=>false}
            &&match (&self.mask,&l.mask){(None,None)=>true,(Some(a),Some(b))=>a.matches(b),_=>false}
    }
}
#[derive(PartialEq,Eq,Clone,Copy)]
enum Page{Browser,Manage,Mask}
#[derive(Clone,Copy,PartialEq,Eq)]
enum Pane{Catalog,Parameters,Hidden}
struct Session{
    origin:Origin,
    page:Page,
    stack:Stack,
    locked:bool,
    output:Output,
    visible:bool,
    edit:Option<usize>,
    nested:bool,
    step:Step,
    search:String,
    group:String,
    list:bool,
    pane:Pane,
    gallery:gallery::Panel,
    matte:matte::Panel,
    develop:develop::Panel,
    liquid:liquify::Panel,
    tablet:Option<Box<tablet::Panel>>,
    parameters:bool,
    compare:proof::Display,
    stamp:u64,
    changed:bool,
    proof:Option<Ticket<(u64,fx::Preview,fx::Proof)>>,
    cache:Option<fx::Preview>,
    error:String,
    painter:Option<Box<mask::Painter>>,
    draft:bool,
    confirm:bool,
}
impl Session{
    fn new(d:&Desk,page:Page)->Result<Self,String>{
        let doc=d.editor.doc();let l=doc.active_layer();
        if doc.edit_mask&&page==Page::Manage{return Err("请先选中图层缩略图".into())}
        if page==Page::Manage&&(l.group||effect::adjustment(l)||effect::text(l)){return Err("请选择普通图层".into())}
        let locked=!doc.editable(l.id)||!doc.edit_mask&&(l.lock_pixels||l.group||effect::adjustment(l)||effect::text(l));
        let stack=if doc.edit_mask{None}else{Stack::read(doc,l.id)?}.unwrap_or_else(||
            Stack{base:l.pixels.clone(),steps:vec![],editing:false});
        let visible=!doc.edit_mask&&stack.steps.is_empty()&&(l.group||effect::adjustment(l)||l.pixels.is_empty()&&doc.layers.len()>1);
        let output=if doc.edit_mask{
            if locked{Output::New}else{Output::Replace}
        }else if locked||visible{Output::NewStack}else{Output::Stack};
        let op=Op::Filter(fx::definition(1).unwrap().defaults(d.color,d.background));
        Ok(Self{origin:Origin::capture(d),page,stack,output,visible,locked,nested:false,edit:None,
            step:Step::new(op,doc.selection.as_ref()),search:String::new(),group:"全部".into(),
            list:true,pane:Pane::Catalog,gallery:gallery::Panel::default(),matte:matte::Panel::default(),develop:develop::Panel::default(),liquid:liquify::Panel::default(),tablet:None,parameters:true,compare:Default::default(),cache:None,stamp:1,changed:true,
            proof:None,error:String::new(),painter:None,draft:false,confirm:false})
    }
    fn invalidate(&mut self){
        self.stamp=self.stamp.wrapping_add(1);
        self.changed=true;
        self.error.clear();
        if let Some(t)=self.proof.take(){t.cancel()}
    }
    fn job(&self,d:&Document)->Result<(Job,usize),String>{
        if self.develop.sensor_pending(){return Err("等待相机原稿解码完成，或恢复打开时的设置".into());}
        if self.page!=Page::Browser{
            return Ok((Job::stack(d,&self.stack),self.stack.steps.len()))
        }
        if self.output.editable()&&!self.visible{
            let mut stack=self.stack.clone();
            let k=self.edit.unwrap_or(stack.steps.len());
            if let Some(s)=stack.steps.get_mut(k){*s=self.step.clone()}else{stack.steps.push(self.step.clone())}
            let mut job=Job::stack(d,&stack);
            job.output=if self.develop.sensor_output(){Output::NewStack}else{self.output};
            job.validate(d)?;
            Ok((job,k))
        }else{
            let mut j=Job::single(d,self.step.op.clone(),self.output,self.visible)?;
            j.steps[0]=self.step.clone();
            j.validate(d)?;
            Ok((j,0))
        }
    }
    fn refresh(&mut self,d:&Desk,ctx:&Context){
        if self.page!=Page::Browser{self.changed=false;return}
        if matches!(self.step.op,Op::Develop(_))&&self.develop.update_print(d){self.invalidate()}
        if let Some(sensor)=self.develop.sensor.as_mut(){
            match sensor.update(d,&mut self.stack){
                Ok(true)=>{self.cache=None;self.invalidate();}
                Ok(false) if sensor.pending()=>return,
                Ok(false)=>{}
                Err(e)=>{self.changed=false;self.error=e;return;}
            }
        }
        let ready=self.proof.as_mut().and_then(Ticket::try_take);
        if let Some(result)=ready{
            self.proof=None;
            match result{
                Ok((stamp,cache,mut p)) if stamp==self.stamp=>{
                    if matches!(self.step.op,Op::Develop(_)){self.develop.mark_clipping(&mut p,&cache)}
                    self.cache=Some(cache);
                    self.compare.show_proof(ctx,p);
                    self.error.clear()
                }
                Ok(_)=>{}
                Err(e)=>self.error=e,
            }
        }
        if !self.changed{return}
        self.changed=false;
        let submit=||->Result<_,String>{
            let doc=d.editor.doc().clone();
            let (job,index)=self.job(&doc)?;
            let limit=if d.android{540}else{780};
            let bytes=job.working_bytes(&doc,Quality::Preview(limit))?;
            let prior=self.cache.clone().filter(|p|p.accepts(&job));
            let stamp=self.stamp;
            let table=if matches!(self.step.op,Op::Develop(_)){self.develop.print.table.clone()}else{None};
            let raw=if matches!(self.step.op,Op::Develop(_)){self.develop.overlay()}else{None};
            let mesh=if matches!(self.step.op,Op::Liquify(_)){self.liquid.guide()}else{None};
            let overlay=if matches!(self.step.op,Op::Gallery(_)){self.gallery.overlay()}else{None};
            d.resources.queue()?.submit(Priority::Background,bytes,move|ctx|{
                let mut cached=match prior{Some(c)=>c,None=>fx::Preview::build(&doc,&job,limit,bytes,ctx)?};
                let mut proof=if let Some(depth)=overlay{
                    cached.gallery_overlay(&job.steps[index],depth,ctx)?
                }else{cached.render_display(&job,index,raw,table.as_ref(),ctx)?};
                if let Some(guide)=mesh{guide.paint(&job.steps[index],&doc,&mut proof,ctx)?;}
                Ok((stamp,cached,proof))
            })
        };
        match submit(){Ok(t)=>self.proof=Some(t),Err(e)=>self.error=e}
    }
}
struct Pending {
    capture:Option<Job>,
    sensor:Option<mousedraw_interchange::camera::Report>,
    new_sensor:bool,
    origin:Origin,
    task:Ticket<(fx::Prepared,Option<mousedraw_canvas::Tiles>)>,
    last:Option<Recipe>,
}
#[derive(Default)]
pub struct Filters{
    display:profiles::DisplayCache,
    profiles:profiles::State,
    panel:Option<Box<Session>>,
    adjust:Option<Box<adjust::Panel>>,
    layer_job:Option<adjust::ApplyLayer>,
    pending:Option<Pending>,
    last:Option<(u64,Recipe,Option<fx::Focus>,u16)>,
    focus:Option<(u64,[u32;2],fx::Focus)>,
    last_mesh:Option<std::sync::Arc<fx::liquify::Liquify>>,
    favorites:BTreeSet<u16>,
    clipboard:Option<([u32;2],Vec<Step>)>,
}
impl Filters{
    #[cfg(test)]
    pub(crate) fn preview_ready(&self)->std::result::Result<bool,String>{
        if self.profiles.modal(){return self.profiles.ready()}
        if let Some(p)=&self.panel{
            if !p.error.is_empty(){return Err(p.error.clone())}
            if let Some(t)=&p.tablet&&t.grid{return t.shelf_ready();}
            return Ok(p.page==Page::Browser&&!p.changed&&p.proof.is_none()&&p.cache.is_some()&&!p.develop.print.busy()&&!p.develop.sensor_pending()&&!p.liquid.busy())
        }
        if let Some(p)=&self.adjust{
            if !p.error.is_empty(){return Err(p.error.clone())}
            return Ok(!p.busy())
        }
        Err("未打开滤镜参数窗口".into())
    }
    pub(crate) fn has_open_draft(&self) -> bool {
        self.panel.is_some() || self.adjust.is_some() || self.profiles.modal()
    }
    pub fn paints_mask(&self)->bool{self.panel.as_ref().is_some_and(|p|p.page==Page::Mask||p.page==Page::Browser&&(matches!(p.step.op,Op::Liquify(_))||p.tablet.is_some()))}
    pub fn modal(&self)->bool{self.profiles.modal()||self.adjust.is_some()||self.layer_job.is_some()||self.panel.is_some()||self.pending.is_some()}
    pub fn busy(&self)->bool{self.profiles.busy()||self.layer_job.is_some()||self.adjust.as_ref().is_some_and(|p|p.busy())||self.pending.is_some()||self.panel.as_ref().is_some_and(|p|p.proof.is_some()||p.develop.sensor_busy()||p.develop.transfer.busy()||p.page==Page::Browser&&(p.develop.print.busy()||p.liquid.busy()))}
    pub fn reset_graphics(&mut self){
        self.profiles.reset_graphics();
        if let Some(p)=self.adjust.as_mut(){p.reset_graphics()}
        if let Some(p)=self.panel.as_mut(){
            p.compare=Default::default();p.invalidate();
            if let Some(t)=p.tablet.as_deref_mut(){t.reset_graphics();}
            if let Some(m)=p.painter.as_mut(){m.reset()}
        }
    }
    fn run(&mut self,d:&Desk,job:Job,last:Option<Recipe>)->Result<(),String>{
        let doc=d.editor.doc().clone();
        let panel=self.panel.as_ref().filter(|s|s.page==Page::Browser&&matches!(s.step.op,Op::Develop(_)));
        let new_sensor=panel.is_some_and(|s|s.develop.sensor_output());
        if new_sensor&&job.output!=Output::NewStack{return Err("请将重新显影的原稿输出到新图层".into());}
        let sensor=panel.and_then(|s|s.develop.sensor.as_ref()).map(|v|v.report().clone());
        let capture=(d.actions.recording()&&!new_sensor).then(||job.clone());
        let mut bytes=job.working_bytes(&doc,Quality::Final)?;
        let save=self.panel.as_ref().is_some_and(|p|p.page==Page::Browser&&!p.nested&&p.gallery.save_mask&&matches!(p.step.op,Op::Gallery(_)));
        if save{
            let pages=doc.width.div_ceil(128) as usize*doc.height.div_ceil(128) as usize;
            bytes=bytes.saturating_add(pages.saturating_mul(mousedraw_canvas::tiles::BYTES));
        }
        let task=d.resources.queue()?.submit(Priority::Background,bytes,move |ctx|{
            let prepared=fx::render(&doc,&job,bytes,ctx)?;
            let channel=if save{
                let step=job.steps.last().ok_or("未找到模糊步骤")?;
                Some(fx::gallery_map(step,doc.dimensions(),false,ctx)?)
            }else{None};
            Ok((prepared,channel))
        })?;
        self.pending=Some(Pending{origin:Origin::capture(d),task,last,capture,sensor,new_sensor});
        Ok(())
    }
    fn poll(&mut self,d:&mut Desk){
        let Some(done)=self.pending.as_mut().and_then(|p|p.task.try_take())else{return};
        let task=self.pending.take().unwrap();
        let result=done.and_then(|(p,channel)|{
            if !task.origin.matches(d){return Err("图层或选区已变化，未应用滤镜".into())}
            let label=p.label().to_owned();
            d.editor.edit(&label,|doc|{
                p.apply(doc)?;
                if let Some(report)=&task.sensor{
                    mousedraw_interchange::camera::attach(doc.active_mut(),report)?;
                }
                if let Some(tiles)=channel{mousedraw_selection::add_channel(doc,mousedraw_selection::Channel::new("模糊蒙版"),tiles)?;}
                Ok(())
            })?;
            if let Some(panel)=&self.panel&&panel.page==Page::Browser&&let Op::Liquify(mesh)=&panel.step.op{
                self.last_mesh=Some(mesh.clone());
            }
            if let Some(p)=self.panel.as_ref()&&p.tablet.is_some()&&p.page==Page::Browser&&!matches!(p.step.op,Op::Tone(_)){
                self.focus=p.step.focus.map(|f|(d.projects.current.key,d.editor.doc().dimensions(),f));
            }
            if task.new_sensor{d.action_external_source();}
            if let Some(capture)=task.capture{d.action_filter(&capture);}
            if let Some(last)=task.last{
                let (mask,amount)=self.panel.as_ref().map_or((None,65535),|p|(p.step.focus,p.step.opacity));
                self.last=Some((d.projects.current.key,last,mask,amount));
            }
            d.after_history();d.message=format!("已应用「{label}」");
            self.panel=None;self.adjust=None;
            Ok(())
        });
        if let Err(e)=result{self.error(d,e)}
    }
    fn error(&mut self,d:&mut Desk,e:String){
        if let Some(p)=self.adjust.as_mut(){p.error=e.clone()}
        if let Some(p)=self.panel.as_mut(){p.error=e.clone()}
        d.message=e;
    }
    fn cancel(&mut self)->bool{
        if self.profiles.cancel(){return true}
        if let Some(task)=self.pending.take(){task.task.cancel();return true}
        if self.layer_job.take().is_some(){return true}
        if let Some(p)=self.adjust.as_ref(){if !p.transfer.busy(){self.adjust=None}return true}
        let Some(p)=self.panel.as_mut()else{return false};
        if p.develop.transfer.busy()||p.liquid.picking(){return true}
        if let Some(t)=p.tablet.as_deref_mut()&&t.back_to_grid(&mut p.step){p.proof=None;return true;}
        if p.page==Page::Mask||p.nested{
            p.tablet=None;p.liquid=liquify::Panel::default();p.painter=None;p.edit=None;p.nested=false;p.page=Page::Manage;p.invalidate()
        }else{self.panel=None}
        true
    }
    fn command(&mut self,d:&mut Desk,code:u16)->Result<(),String>{
        if self.modal(){return Ok(())}
        let doc=d.editor.doc();
        match code{
            74..=77=>{
                let op=[fx::Automatic::Tone,fx::Automatic::Contrast,fx::Automatic::Color,fx::Automatic::Desaturate][(code-74) as usize];
                let j=Job::single(doc,Op::Automatic(op),Output::Replace,false)?;
                self.run(d,j,None)?
            }
            79|84|319 if d.creative_active()=>{
                let mut session=Session::new(d,Page::Browser)?;
                if code!=79&&let Some((key,size,f))=self.focus&&key==d.projects.current.key&&size==doc.dimensions(){session.step.focus=Some(f);}
                session.tablet=Some(tablet::Panel::open(code,&mut session.step,d)?);
                self.panel=Some(Box::new(session));
            }
            78..=95|112=>self.adjust=Some(adjust::Panel::new(d,code,false)?),
            147..=150=>self.panel=Some(Box::new(Session::matte(d,code)?)),
            395..=400=>self.profiles.command(d,code)?,
            284=>self.panel=Some(Box::new(Session::liquid(d,self.last_mesh.clone())?)),
            287=>self.panel=Some(Box::new(Session::development(d)?)),
            348..=353=>{
                let mut session=Session::new(d,Page::Browser)?;
                let g=fx::Gallery::new(fx::Mode::command(code).unwrap(),doc.dimensions());
                session.step.op=Op::Gallery(g.into());
                self.panel=Some(Box::new(session));
            }
            319..=321=>{
                if code==320{
                    if let Some((tab,r,mask,amount))=&self.last&&*tab==d.projects.current.key{
                        let mut job=Job::single(doc,Op::Filter(r.clone()),Output::Replace,false)?;
                        job.steps[0].focus=*mask;job.steps[0].opacity=*amount;
                        return self.run(d,job,None)
                    }
                }
                let page=if code==321{Page::Manage}else{Page::Browser};
                self.panel=Some(Box::new(Session::new(d,page)?));
            }
            _=>return Err("该调整尚未支持".into())
        }
        Ok(())
    }
}
#[derive(Default)]
enum Action{
    #[default] None,Cancel,Apply,ApplyTone,EditSource,Bake,UpdateSource(bool),
}
impl Desk{
    pub(crate) fn new_tone_layer(&mut self,code:u16){
        if !matches!(code,78..=95)||self.filters.modal()||self.gallery.open||self.editor.doc().edit_mask{return;}
        self.finish_ink();
        match adjust::Panel::new_layer(self,code){
            Ok(model)=>self.filters.adjust=Some(model),
            Err(e)=>self.message=e,
        }
        self.context.request_repaint();
    }
    pub fn supports_filter_command(&self,code:u16)->bool{matches!(code,74..=95|112|147..=150|284|287|319..=321|348..=353|395..=400)}
    pub fn filter_command(&mut self,code:u16)->bool{
        if !self.supports_filter_command(code)||self.gallery.open{return false}
        self.finish_ink();
        let mut f=std::mem::take(&mut self.filters);
        if let Err(e)=f.command(self,code){f.error(self,e)}
        self.filters=f;true
    }
    pub fn cancel_filter(&mut self)->bool{self.filters.cancel()}
    pub fn filter_windows(&mut self,ctx:&Context){
        let mut f=std::mem::take(&mut self.filters);
        f.poll(self);f.poll_tone(self);
        f.update_display(self,ctx);
        if f.panel.as_ref().is_some_and(|p|!p.origin.matches(self)&&!p.develop.transfer.busy()&&!p.liquid.picking()){
            f.panel=None;
            if let Some(pending)=f.pending.take(){pending.task.cancel()}
            self.message="图层或选区已变化，已关闭滤镜预览".into();
        }
        if f.adjust.as_ref().is_some_and(|p|!p.origin.matches(self)&&!p.transfer.busy()){
            f.adjust=None;f.layer_job=None;
            if let Some(pending)=f.pending.take(){pending.task.cancel()}
            self.message="图层或选区已变化，已关闭调整预览".into()
        }
        let action=if f.pending.is_some()||f.layer_job.is_some(){
            let mut a=Action::None;
            egui::Modal::new("applying-fx".into()).show(ctx,|ui|{
                ui.horizontal(|ui|{ui.spinner();ui.label("正在应用滤镜");if ui.button("取消").clicked(){a=Action::Cancel}});
            });a
        }else if f.profiles.modal(){
            f.profiles.windows(self,ctx);Action::None
        }else if let Some(p)=f.adjust.as_mut(){
            match p.show(self,ctx){adjust::Done::Open=>Action::None,adjust::Done::Close=>Action::Cancel,adjust::Done::Apply=>Action::ApplyTone}
        }else if let Some(p)=f.panel.as_mut(){
            if !p.tablet.as_ref().is_some_and(|t|t.grid){p.refresh(self,ctx);}
            if p.tablet.is_some()&&p.page==Page::Browser{p.tablet_window(self,ctx)}
            else if p.creative_liquid_open(self){p.creative_liquid(self,ctx)}
            else{p.window(self,ctx,&mut f.favorites,&mut f.clipboard)}
        }else if !self.gallery.open&&effect::editing(self.editor.doc().active_layer()){
            manager::source_bar(ctx)
        }else{Action::None};
        let result=(||->Result<(),String>{
            match action{
                Action::None=>{}
                Action::Cancel=>{f.cancel();}
                Action::ApplyTone=>f.apply_tone(self)?,
                Action::Apply=>{
                    let Some(p)=f.panel.as_ref()else{return Ok(())};
                    let (j,_)=p.job(self.editor.doc())?;
                    let last=match &p.step.op{Op::Filter(r) if p.page==Page::Browser=>Some(r.clone()),_=>None};
                    f.run(self,j,last)?
                }
                Action::EditSource|Action::Bake=>{
                    if matches!(action,Action::EditSource){self.editor.edit("编辑滤镜原图",fx::edit_source)?}
                    else{self.editor.edit("栅格化滤镜",fx::bake)?}
                    f.panel=None;self.after_history();
                }
                Action::UpdateSource(revert)=>{
                    self.finish_ink();
                    let doc=self.editor.doc();
                    let mut stack=Stack::read(doc,doc.active)?.ok_or("没有原图编辑记录")?;
                    if revert{stack.editing=false}
                    f.run(self,Job::stack(doc,&stack),None)?
                }
            }
            Ok(())
        })();
        if let Err(e)=result{f.error(self,e)}
        if f.busy(){ctx.request_repaint_after(Duration::from_millis(40))}
        self.filters=f;
    }
}
#[cfg(test)]
mod tests;
