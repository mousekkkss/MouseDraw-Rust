//! Page operations and interactive transforms share a transaction boundary.
//! Expensive work is cancellable. A stale worker cannot replace a later edit.
use crate::{Phase,Pointer,Source,View,desk::Desk,edits::Target,display::Projection,widgets};
use egui::{Ui,Pos2,Vec2,Color32 as C,Rect,Stroke,pos2,vec2};
use mousedraw_canvas::{self as canvas,Document,Depth};
use mousedraw_edits::{Work,geometry::{self as metrics,Basis,Kernel,Layout},transform::{self as tx,Scope,Options},crop};
use mousedraw_workset::{Ticket,Context as WorkContext,Priority};
use serde::{Serialize,Deserialize};
use lucide_icons::Icon;

pub(crate) mod frame;
mod draft;
mod input;
mod touch;
mod ui;
mod overlay;
mod creative;
pub(crate) mod page;
mod zones;
#[cfg(test)]
mod tests;
use frame::{Frame,Mode,Handle,Affine,Modifiers,pos,pt};
type Result<T>=std::result::Result<T,String>;

#[derive(Clone,Copy,Debug,Serialize,Deserialize,PartialEq)]
#[serde(default)]
pub(crate) struct Settings{
    pub linked:bool,pub pivot:bool,pub kernel:Kernel,pub auto:bool,pub group:bool,
    pub locked:bool,pub threshold:u8,pub outline:bool,pub integer:bool,
}
impl Default for Settings{
    fn default()->Self{Self{linked:true,pivot:false,kernel:Kernel::Cubic,auto:false,group:false,locked:false,threshold:1,outline:false,integer:true}}
}

struct Begin{
    target:Target,ids:Vec<u64>,options:Options,mode:Mode,task:Ticket<tx::Bounds>,
    movement:Option<Motion>,started:f64,again:Option<Affine>,commit:bool,
    input:Vec<(Pointer,Pos2)>,
}
struct Outline{
    key:(u64,u64,u64),task:Option<Ticket<tx::Bounds>>,bounds:Option<tx::Bounds>,
}
#[derive(Clone,Copy)]
struct Motion{owner:(Source,u64),origin:tx::Pt,current:tx::Pt,up:bool}
struct Drag{
    owner:(Source,u64),original:Frame,base:Frame,
    handle:Handle,origin:tx::Pt,
    last:tx::Pt,second:Option<touch::Pair>,
    press:Option<(Pos2,u64)>,
}
struct Session{
    target:Target,ids:Vec<u64>,options:Options,frame:Frame,drag:Option<Drag>,
    move_tool:bool,selected:Option<usize>,past:Vec<(Frame,bool)>,future:Vec<(Frame,bool)>,
    strip:creative::Strip,
    // The control overlay uses the projection lattice unless a prior warp
    // has already been incorporated. Both are reused across pointer hovers.
    lattice:std::sync::OnceLock<Result<tx::Mesh>>,
    controls:std::sync::OnceLock<Result<tx::Mesh>>,
    preparing:Option<Ticket<draft::Images>>,draft:Option<draft::Textures>,
    precise:Option<Ticket<Document>>,result:Option<Document>,projection:Projection,
    due:Option<f64>,error:String,relative:bool,comparison:bool,drag_change:Option<Frame>,
    last_click:Option<(Source,Pos2,u64)>,committing:bool,
}
impl Session{
    fn new(begin:Begin,bounds:tx::Bounds)->Self{
        let mut frame=Frame::new(begin.mode,bounds);
        if let Some(old)=begin.again{frame.affine=old;}
        let drag=begin.movement.map(|m|Drag{
            owner:m.owner,base:frame.clone(),original:frame.clone(),handle:Handle::Translate,origin:m.origin,
            last:m.origin,second:None,press:None,
        });
        Self{target:begin.target,ids:begin.ids,options:begin.options,frame,drag,
            move_tool:begin.movement.is_some(),selected:None,past:vec![],future:vec![],
            preparing:None,draft:None,precise:None,result:None,projection:Default::default(),
            due:None,error:String::new(),relative:false,comparison:false,drag_change:None,
            last_click:None,committing:false,strip:Default::default(),lattice:Default::default(),controls:Default::default()}
    }
    fn mesh(&self)->Option<&tx::Mesh>{
        if self.frame.carried(){return self.controls.get_or_init(||self.frame.control_mesh()).as_ref().ok();}
        self.lattice.get_or_init(||self.frame.mesh()).as_ref().ok()
    }
    fn choose_mode(&mut self,mode:Mode,creative:bool){
        if self.frame.mode==mode||self.committing||self.drag.is_some(){return;}
        if creative||self.frame.carried(){
            if let Err(e)=self.frame.switch_creative(mode){self.error=e;return;}
        }else{self.frame.switch(mode);}
        self.selected=None;
        self.last_click=None;
    }
    fn changed(&mut self,now:f64){
        self.last_click=None;
        self.lattice.take();
        self.controls.take();
        if self.result.take().is_some(){self.projection=Default::default();}
        self.precise=None;
        self.due=((self.frame.modified()||self.options.copy)&&!self.move_tool&&self.options.scope!=Scope::Selection)
            .then_some(now+0.145);
        self.error.clear();
    }
    fn remember(&mut self,before:Frame){
        self.remember_with_copy(before,self.options.copy);
    }
    fn remember_with_copy(&mut self,before:Frame,copy:bool){
        if before!=self.frame||copy!=self.options.copy{
            if self.past.len()>=100{self.past.remove(0);}
            self.past.push((before,copy));self.future.clear();
        }
    }
    fn step(&mut self,redo:bool,now:f64){
        if let Some(d)=self.drag.take(){self.frame=d.original;self.changed(now);return;}
        let (from,to)=if redo{(&mut self.future,&mut self.past)}else{(&mut self.past,&mut self.future)};
        if let Some((other,copy))=from.pop(){
            to.push((std::mem::replace(&mut self.frame,other),self.options.copy));self.selected=None;
            if self.options.copy!=copy{
                self.options.copy=copy;
                self.draft=None;
                self.preparing=None;
                self.projection=Default::default();
            }
            self.changed(now);
        }
    }
    fn schedule(&mut self,d:&Desk){
        let budget=d.resources.limits.bytes()/if d.low_memory(){6}else{3};
        if self.draft.is_none()&&self.preparing.is_none()&&self.error.is_empty()&&!self.committing{
            let edge=d.max_texture.min(if d.android||d.low_memory(){1440}else{2304}) as u32;
            let doc=d.editor.doc().clone();
            let ids=self.ids.clone();let options=self.options;let rect=self.frame.source_rect();
            let lut=d.filters.display_lut(&doc);
            match d.resources.queue().and_then(|pool|pool.submit(Priority::Interactive,budget.min(128<<20),move|ctx|
                draft::prepare(doc,&ids,options,rect,edge,budget.min(128<<20),ctx,lut.as_ref()))){
                Ok(task)=>self.preparing=Some(task),
                Err(e)=>self.error=e,
            }
        }
        if let Some(task)=&mut self.preparing&&let Some(reply)=task.try_take(){
            self.preparing=None;
            match reply{
                Ok(preview)=>self.draft=Some(preview.upload(&d.context,self.options.kernel)),
                Err(e)=>self.error=e,
            }
        }
        if self.committing{return;}
        if let Some(task)=&mut self.precise&&let Some(reply)=task.try_take(){
            self.precise=None;
            match reply{
                Ok(doc)=>{self.result=Some(doc);self.projection=Default::default();}
                Err(e)=>self.error=e,
            }
        }
        if self.drag.is_none()&&self.drag_change.is_none()&&let Some(due)=self.due{
            if due>d.now{
                d.context.request_repaint_after(std::time::Duration::from_secs_f64((due-d.now).min(0.2)));
            }else{
                self.due=None;
                let mut doc=d.editor.doc().clone();
                let ids=self.ids.clone();let options=self.options;let frame=self.frame.clone();
                match d.resources.queue().and_then(|pool|pool.submit(Priority::Interactive,budget,move|ctx|{
                    let field=frame.field()?;
                    tx::apply(&mut doc,&ids,&field,options,&mut Work::new(ctx,budget))?;
                    Ok(doc)
                })){
                    Ok(ticket)=>self.precise=Some(ticket),
                    Err(e)=>self.error=e,
                }
            }
        }
    }
}
#[derive(Default)]
pub(crate) struct Geometry{
    pub settings:Settings,
    page:Option<Box<page::Page>>,
    regions:zones::Regions,
    begin:Option<Begin>,session:Option<Box<Session>>,last:Option<Affine>,
    options:Option<Settings>,restore:bool,after_paste:bool,
    outline:Option<Outline>,
}
impl Geometry{
    pub fn page_open(&self)->bool{self.page.is_some()||self.regions.open()}
    pub fn modal(&self)->bool{self.options.is_some()||self.restore||self.page_open()}
    pub fn active(&self)->bool{self.begin.is_some()||self.session.is_some()}
    pub fn captured(&self)->bool{self.session.as_ref().is_some_and(|s|s.drag.is_some())
        ||self.begin.as_ref().is_some_and(|b|!b.input.is_empty()||b.movement.is_some_and(|m|!m.up))}
    pub fn reset_graphics(&mut self){
        self.regions.reset();
        if let Some(s)=&mut self.session{
            s.draft=None;s.projection=Default::default();
        }
    }
    pub fn projection(&mut self,ui:&Ui,view:&View,budget:u64,hover:Option<Pos2>,lut:Option<&mousedraw_composite_gpu::Lut>)->Option<bool>{
        let s=self.session.as_mut()?;
        if s.comparison||(!s.options.copy&&!s.frame.modified()){return None;}
        if let Some(doc)=&s.result{return Some(s.projection.draw(ui,doc,view,budget,hover,lut));}
        let draft=s.draft.as_ref()?;
        let mesh=s.lattice.get_or_init(||s.frame.mesh()).as_ref().ok()?;
        let used=s.projection.draw(ui,&draft.backdrop,view,budget,hover,lut);
        draft.draw(ui,view,&s.frame,mesh);
        Some(used)
    }
    pub(crate) fn after_paste(&mut self){self.after_paste=true;}
}
fn options(d:&Desk,code:u16)->Options{
    let scope=if code==203{Scope::Selection}else if d.editor.doc().edit_mask{Scope::Mask}else{Scope::Layers};
    Options{scope,kernel:d.geometry.settings.kernel,copy:matches!(code,53|54)}
}
fn title(s:&Session)->&'static str{
    if s.options.scope==Scope::Selection{"变换选区"}
    else if s.move_tool&&s.options.copy{"复制并移动"}
    else if s.move_tool{"移动"}
    else if s.options.copy{"复制并变换"}
    else{s.frame.mode.title()}
}
impl Desk{
    pub fn geometry_supports(code:u16)->bool{
        matches!(code,45..=51|53..=73|152|168..=170|264..=265|268)
    }
    fn start_transform(&mut self,code:u16,movement:Option<Motion>){
        let again=if matches!(code,46|54){
            let Some(last)=self.geometry.last else{self.message="当前还没有可重复的变换".into();return;};
            Some(last)
        }else{None};
        let ids=self.selected_layers();
        let mut options=options(self,code);
        if movement.is_some(){options.copy=self.raw.modifiers.alt;}
        let doc=self.editor.doc().clone();
        let owned=ids.clone();
        match self.resources.queue().and_then(|pool|pool.submit(Priority::Interactive,256<<10,move|ctx|{
            tx::range(&doc,&owned,options,&Work::new(ctx,256<<10))
        })){
            Ok(task)=>{
                self.geometry.begin=Some(Begin{target:Target::new(self),ids,options,mode:Mode::from_code(code),
                    task,movement,started:self.now,again,commit:again.is_some(),input:vec![]});
                self.message.clear();
            }
            Err(e)=>self.message=e,
        }
        self.context.request_repaint();
    }
    pub fn tick_geometry(&mut self){
        self.tick_regions();
        self.tick_pick_bounds();
        if std::mem::take(&mut self.geometry.after_paste)&&!self.geometry.active(){self.start_transform(45,None);}
        let mut commit=false;
        if let Some(begin)=&mut self.geometry.begin&&let Some(result)=begin.task.try_take(){
            let Some(mut begin)=self.geometry.begin.take()else{return;};
            let bounds=match result{Ok(b)=>b,Err(e)=>{self.message=e;return;}};
            if !begin.target.matches(self){self.message="图层已改变，取消本次操作".into();return;}
            let motion=begin.movement;
            let queued=std::mem::take(&mut begin.input);
            commit=begin.commit;
            let mut session=Session::new(begin,bounds);
            if let Some(m)=motion{
                self.drag_transform(&mut session,m.current);
                if m.up{session.drag=None;commit=true;}
            }
            self.geometry.session=Some(Box::new(session));
            for (pointer,screen) in queued{if self.geometry.session.is_some(){self.geometry_pointer(pointer,screen);}}
        }
        if let Some(mut s)=self.geometry.session.take(){
            if s.committing&&!self.edits.busy(){return;}
            if !s.target.matches(self){
                if !s.committing{self.message="变换源已改变，保留当前图层".into();}
                return;
            }
            if !commit{s.schedule(self);}
            self.geometry.session=Some(s);
            if commit{self.transform_accept();}
        }
    }
    pub fn geometry_interrupt(&mut self){
        self.geometry.regions.interrupt();
        if let Some(p)=&mut self.geometry.page{p.interrupt();}
        if let Some(b)=&mut self.geometry.begin{b.input.clear();}
        if self.geometry.begin.as_ref().is_some_and(|b|b.movement.is_some()){
            self.geometry.begin=None;
        }
        if let Some(s)=&mut self.geometry.session&&let Some(d)=s.drag.take(){
            if s.move_tool{self.geometry.session=None;}
            else{s.frame=d.original;s.changed(self.now);}
        }
    }
    pub fn geometry_finish(&mut self)->bool{
        if self.repeat.active(){self.message="请先确认当前图案，或按 Esc 取消".into();return false;}
        if self.geometry.active()||self.geometry.modal(){
            self.message="请先确认当前变换，或按 Esc 取消".into();return false;
        }
        true
    }
    pub fn geometry_cancel(&mut self)->bool{
        if self.geometry.session.as_mut().is_some_and(|s|s.strip.dismiss()){
            self.context.request_repaint();
            return true
        }
        let hit=self.geometry.regions.cancel()||self.geometry.page.take().is_some()||self.geometry.options.take().is_some()||std::mem::take(&mut self.geometry.restore)
            ||self.geometry.begin.take().is_some()||self.geometry.session.take().is_some();
        if hit{self.context.request_repaint();}
        hit
    }
    pub fn geometry_history(&mut self,redo:bool)->bool{
        if self.geometry.regions.history(redo){return true;}
        if let Some(p)=&mut self.geometry.page{p.history(redo);return true;}
        if let Some(s)=&mut self.geometry.session{
            if !s.committing{s.step(redo,self.now);}
            return true;
        }
        self.geometry.begin.take().is_some()
    }
    pub fn transform_accept(&mut self)->bool{
        if self.geometry.regions.accept(){return true;}
        if let Some(p)=&mut self.geometry.page{p.confirm=true;return true;}
        if let Some(b)=&mut self.geometry.begin{b.commit=true;return true;}
        let Some(mut s)=self.geometry.session.take()else{return false;};
        if s.committing{self.geometry.session=Some(s);return true;}
        if !s.target.matches(self){self.message="图层已变化，请重新开始变换".into();return true;}
        if !s.frame.modified()&&!s.options.copy{return true;}
        let name=title(&s);
        let field=match s.frame.field(){
            Ok(v)=>v,Err(e)=>{s.error=e;self.geometry.session=Some(s);return true;}
        };
        if s.frame.mode==Mode::Free&&!s.frame.carried(){self.geometry.last=Some(s.frame.affine);}
        let action=self.action_transform(name,&s.frame,s.options);
        if let Some(doc)=s.result.take(){
            if let Err(e)=self.editor.edit(name,move|d|{*d=doc;Ok(())}){self.message=e;}
            else{self.action_committed(action);self.after_history();}
            return true;
        }
        s.precise=None;
        let ids=s.ids.clone();let opt=s.options;
        self.edit_recorded(name,action,move|doc,w|tx::apply(doc,&ids,&field,opt,w));
        if self.edits.busy(){
            s.committing=true;
            self.geometry.session=Some(s);
        }
        true
    }
    // These whole-image operations are menu items in the original interface.
    // They share the same transaction and availability as horizontal flip.
    pub(crate) fn turn_image(&mut self, basis: Basis) -> bool {
        if self.geometry.active() || !self.command_available(71) || !self.selection_finish() {
            return false;
        }
        let (title, id) = match basis {
            Basis::FlipX => ("水平翻转图像", "flipX"),
            Basis::FlipY => ("垂直翻转图像", "flipY"),
            Basis::Clockwise => ("顺时针旋转 90°", "right"),
            Basis::Counterclockwise => ("逆时针旋转 90°", "left"),
            Basis::Half => ("旋转 180°", "half"),
            Basis::Upright => return false,
        };
        self.finish_ink();
        let action = self.action_parameter(title, || serde_json::json!({"kind":"command", "id":id}));
        self.edit_recorded(title, action, move |doc, work| {
            if crop::can_reveal(doc) { crop::preserve_for_warp(doc, work)?; }
            Layout::turn(doc.dimensions(), basis).apply(doc, work)
        });
        true
    }
    pub fn geometry_command(&mut self,code:u16)->bool{
        if code==55{return self.transform_accept()||self.paths_enter()||self.selection_enter();}
        if !Self::geometry_supports(code)&&code!=203{return false;}
        if self.geometry.active(){
            let compact=self.creative_active();
            if matches!(code,45|47..=51)&&let Some(s)=&mut self.geometry.session{
                let before=s.frame.clone();
                let carry=compact&&!s.move_tool&&creative::supported(s.frame.mode,s.options.scope);
                s.choose_mode(Mode::from_code(code),carry);
                if s.frame!=before{s.remember(before);s.changed(self.now);}
                self.context.request_repaint();
                return true;
            }
            return false;
        }
        match code {
            71 => return self.turn_image(Basis::FlipX),
            72 => return self.turn_image(Basis::Counterclockwise),
            73 => return self.turn_image(Basis::Clockwise),
            _ => {}
        }
        if !self.selection_finish(){return true;}
        self.finish_ink();
        let title=self.shortcuts.title(code);
        match code{
            45..=51|53|54|203=>self.start_transform(code,None),
            56|57=>{
                let ids=self.selected_layers();let opt=options(self,code);
                self.edit_pixels(title,move|doc,w|{
                    let bounds=tx::range(doc,&ids,opt,w)?;
                    let m=tx::Matrix::scale(if code==56{[-1.,1.]}else{[1.,-1.]}).about(tx::center(bounds));
                    tx::apply(doc,&ids,&tx::Field::mapped(bounds,m)?,opt,w)
                });
            }
            58|59=>self.edit_pixels(title,move|d,w|metrics::change_depth(d,if code==59{Depth::Sixteen}else{Depth::Eight},w)),
            60..=65|268=>self.open_page(code),
            66|69|168..=170=>self.open_regions(code),
            67=>self.edit_pixels(title,crop::reveal),
            68=>{
                if crop::can_restore(self.editor.doc()){self.geometry.restore=true;}
                else{self.message="工程中没有保留可恢复的裁剪源".into();}
            }
            70=>self.edit_pixels(title,|d,w|{
                let [l,t,r,b]=d.selection.as_ref().and_then(|s|s.bounds()).ok_or("请先建立选区")?;
                crop::reframe(d,[r-l,b-t],[-(l as i32),-(t as i32)],true,w)
            }),
            152=>self.geometry.options=Some(self.geometry.settings),
            264=>{
                self.selection_tool_reset();self.input.clear_tools();self.input.extra=Some(code);
                self.shell.chooser=false;
            }
            265=>self.geometry.settings.auto=!self.geometry.settings.auto,
            _=>return false,
        }
        self.context.request_repaint();true
    }
}
