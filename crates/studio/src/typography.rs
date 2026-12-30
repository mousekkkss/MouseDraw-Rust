//! Text editing uses an isolated draft. No drawing page or project history
//! changes until a complete, full-resolution render is ready to commit.
mod library;
mod preview;
mod controls;
mod panel;
mod creative;
#[cfg(test)]
mod tests;

use crate::{Request,Pointer,Phase,Source,desk::Desk,edits::Target,widgets};
use egui::{Context,Rect,Pos2,Vec2,Ui,Color32 as C,Sense,Stroke,Align2,FontId,RichText,Key,Modifiers,vec2,pos2};
use lucide_icons::Icon;
use mousedraw_canvas::{self as canvas,Document,Layer,Tiles,Coord,Depth};
use mousedraw_typography::{self as text,Spec,Range,Character,CharacterPatch,Paragraph,ParagraphPatch,Point,Metrics,Viewport};
use mousedraw_workset::{Context as Work,Ticket,Priority};
use std::{sync::Arc,path::{PathBuf,Path},time::{Duration,Instant},collections::VecDeque};

pub(crate) use text::is_text;
type Result<T>=std::result::Result<T,String>;
const MIB:usize=1<<20;
const CHANGED:&str="图层、选区或工程已经改变，已保留当前画面";
const LOCKED:&str="请先解锁文字图层，或结束原图编辑";

struct Opening{target:Target,id:u64,task:Ticket<Spec>}
#[derive(Default)]
pub(crate) struct Typography{
    dialog:Option<Dialog>,
    opening:Option<Opening>,
    library:library::Library,
    copied:Option<Character>,
}
impl Typography{
    pub fn modal(&self)->bool{self.dialog.is_some()||self.opening.is_some()||self.library.picking()}
    pub fn busy(&self)->bool{self.dialog.as_ref().is_some_and(|f|f.saving.is_some())||self.library.busy()}
    pub fn reset_graphics(&mut self){
        self.library.reset_graphics();
        if let Some(form)=self.dialog.as_mut(){form.preview.reset_graphics();}
    }
    pub fn pointer(&mut self,p:Pointer,ppp:f32){
        if let Some(f)=self.dialog.as_mut()&&f.saving.is_none()&&!self.library.picking(){
            f.creative.observe(p);
            f.preview.pointer(p,ppp);
        }
    }
    fn tick(&mut self,d:&mut Desk){
        if let Some(open)=&mut self.opening&&let Some(result)=open.task.try_take(){
            let Some(job)=self.opening.take()else{return;};
            match result{
                Ok(spec) if job.target.matches(d)=>self.dialog=Some(Dialog::new(d,Some(job.id),spec)),
                Err(e)=>d.message=e,
                _=>d.message=CHANGED.into(),
            }
        }
        self.library.tick(d,self.dialog.as_mut());
        let Some(mut form)=self.dialog.take()else{return;};
        if !form.target.matches(d){
            d.message=CHANGED.into();
            return;
        }
        if let Some(result)=form.saving.as_mut().and_then(Ticket::try_take){
            form.saving=None;
            match result{
                Ok((doc,metrics))=>{
                    let action=if form.creative.raster{"文字转换为图片"}else if form.layer.is_some(){"编辑文字"}else{"添加文字"};
                    if let Err(e)=d.editor.edit(action,move|current|{*current=doc;Ok(())}){
                        form.message=e;
                    }else{
                        d.after_history();
                        d.message=if metrics.missing>0{format!("有 {} 个字形未找到，可在字体页指定字体",metrics.missing)}
                            else if metrics.overflow{"文字超出边框，可双击文字层继续调整".into()}
                            else{String::new()};
                        return;
                    }
                }
                Err(e)=>form.message=e,
            }
        }
        if form.save_requested{
            form.save_requested=false;
            if let Err(e)=form.submit(d,&self.library){form.message=e;}
        }
        if form.saving.is_none(){form.preview.tick(d,form.layer,&form.spec,form.serial,&self.library);}
        self.dialog=Some(form);
    }
}
fn can_edit(doc:&Document,id:u64)->bool{
    doc.editable(id)&&doc.layer(id).is_some_and(|l|is_text(l)&&!l.lock_pixels&&!l.alpha_lock
        &&!canvas::effect::editing(l)&&!canvas::effect::has_stack(l)&&!canvas::effect::adjustment(l))
}
impl Desk{
    #[cfg(test)]
    pub(crate) fn typography_example(&mut self){
        self.add_text([260.,250.]);
        let Some(mut f)=self.typography.dialog.take()else{return;};
        f.spec.value="MouseDraw\nSketchbook  01".into();
        f.spec.character=Character{size:203.,weight:true,color:"#a62642".into(),outline:"#ffe9d3".into(),
            stroke:4.,tracking:18.,..Default::default()};
        f.spec.paragraph.spacing=1.36;
        f.spec.warp=text::Warp{style:text::Envelope::Arch,bend:0.17,..Default::default()};
        f.spec.set_character(Range::new(10,text::units(&f.spec.value)),CharacterPatch{
            size:Some(101.),weight:Some(false),color:Some("#264f64".into()),tracking:Some(144.),stroke:Some(0.),..Default::default()
        });
        f.focus=false;f.record("");
        f.preview.example(self,&f.spec,f.serial,&self.typography.library);
        self.typography.dialog=Some(f);
    }
    fn begin_type(&mut self)->bool{
        if self.typography.modal()||self.edits.modal()||self.gallery.open||!self.selection_finish(){return false;}
        self.finish_ink();
        if self.editor.drawing()||self.paint.busy(){self.message="请先完成当前笔画".into();return false;}
        self.message.clear();
        self.context.request_repaint();
        true
    }
    pub(crate) fn add_text(&mut self,at:[f32;2]){
        if !self.begin_type(){return;}
        let t=Spec::at(Point::new(at[0],at[1]),self.editor.doc().width,self.color,self.background);
        self.typography.dialog=Some(Dialog::new(self,None,t));
    }
    pub(crate) fn measure_label(&self,spec:Spec)
        ->impl FnOnce(&mut Document,usize,&Work)->Result<Metrics>+Send+'static+use<>{
        let fonts=self.typography.library.bundle(self,&spec);
        move|doc,cap,ctx|fonts.use_faces(cap,ctx,|faces,budget|text::apply(doc,None,&spec,faces,budget,ctx))
    }
    pub(crate) fn edit_text(&mut self,id:u64){
        if !self.begin_type(){return;}
        let Some(layer)=self.editor.doc().layer(id).filter(|l|is_text(l)).cloned()else{
            self.message="请选择可编辑的文字图层".into();return;
        };
        match self.resources.queue().and_then(|q|q.submit(Priority::Interactive,24*MIB,move|ctx|{
            ctx.checkpoint()?;
            text::read(&layer)
        })){
            Ok(task)=>self.typography.opening=Some(Opening{task,target:Target::new(self),id}),
            Err(e)=>self.message=e,
        }
    }
    pub(crate) fn rasterize_text(&mut self,id:u64){
        if !self.begin_type(){return;}
        self.submit_edit("栅格化文字",move|mut doc,_,ctx|{
            ctx.checkpoint()?;
            if !doc.editable(id){return Err(LOCKED.into());}
            let layer=doc.layer_mut(id).ok_or(CHANGED)?;
            if layer.lock_pixels||layer.alpha_lock||canvas::effect::editing(layer){return Err(LOCKED.into());}
            if !text::rasterize(layer)?{return Err("未找到文字内容".into());}
            Ok(crate::edits::Outcome::update(doc))
        });
    }
    pub(crate) fn tick_typography(&mut self){
        let mut state=std::mem::take(&mut self.typography);
        state.tick(self);self.typography=state;
    }
    pub(crate) fn typography_back(&mut self)->bool{
        let state=&mut self.typography;
        if state.library.cancel_picker(){return true;}
        if state.opening.take().is_some(){return true;}
        if let Some(form)=state.dialog.as_mut(){
            if let Some(task)=&form.saving{task.cancel();}
            else if form.cancel_compact_gesture(){self.context.request_repaint();}
            else if !state.library.back()&&!form.creative.back(){state.dialog=None;}
            return true;
        }
        false
    }
    pub(crate) fn typography_open(&mut self,path:Option<PathBuf>)->bool{
        let picked=self.typography.library.open(path);
        if picked{self.context.request_repaint();}
        picked
    }
    pub(crate) fn typography_save(&mut self,path:Option<PathBuf>)->bool{
        let picked=self.typography.library.save(path);
        if picked{self.context.request_repaint();}
        picked
    }
    pub(crate) fn typography_key(&mut self,key:Key,m:Modifiers)->bool{
        if self.typography.library.picking(){return false;}
        let Some(f)=self.typography.dialog.as_mut()else{return false;};
        if f.saving.is_some(){return false;}
        if f.creative.dragging(){return true;}
        if f.key(key,m){self.context.request_repaint();return true;}
        false
    }
    pub(crate) fn typography_ui(&mut self,ctx:&Context){
        let mut state=std::mem::take(&mut self.typography);
        if state.opening.is_some(){
            let result=egui::Modal::new("opening-type".into()).show(ctx,|ui|{
                ui.horizontal(|ui|{ui.spinner();ui.label("读取文字排版…");});
                ui.button("取消").clicked()
            });
            if result.should_close()||result.inner{state.opening=None;}
        }else if let Some(mut dialog)=state.dialog.take(){
            if let Some(task)=&dialog.saving{
                egui::Modal::new("render-type".into()).show(ctx,|ui|{
                    ui.horizontal(|ui|{ui.spinner();ui.label("按工程分辨率绘制文字…");});
                    if ui.button("取消").clicked(){task.cancel();}
                });
                state.dialog=Some(dialog);
            }else if dialog.show(self,ctx,&mut state.library,&mut state.copied){
                state.dialog=Some(dialog);
            }
        }
        self.typography=state;
    }
}

struct Step{spec:Arc<Spec>,range:Range,cost:usize}
impl Step{
    fn new(spec:Arc<Spec>,range:Range)->Self{
        let cost=spec.value.len()+spec.runs.len()*512+spec.paragraphs.len()*96+spec.ruby.len()*512
            +spec.path.as_ref().map_or(0,|p|p.nodes.len()*32)+2048;
        Self{spec,range,cost}
    }
}
struct Dialog{
    creative:creative::Bar,
    spec:Spec,
    initial:Arc<Spec>,
    history:VecDeque<Step>,
    cursor:usize,
    last:Option<(&'static str,Instant)>,
    target:Target,
    layer:Option<u64>,
    selection:Range,
    reselect:bool,
    focus:bool,
    body_focus:bool,
    fixed:bool,
    locked:bool,
    tab:usize,
    serial:u64,
    preview:preview::Preview,
    controls:controls::Controls,
    message:String,
    save_requested:bool,
    saving:Option<Ticket<(Document,Metrics)>>,
}
impl Dialog{
    fn new(d:&Desk,layer:Option<u64>,spec:Spec)->Self{
        let doc=d.editor.doc();
        let fixed=layer.is_some_and(|id|doc.layer(id).is_some_and(|l|l.lock_position)||doc.ancestors(id).any(|l|l.lock_position));
        let locked=layer.is_some_and(|id|!can_edit(doc,id));
        let initial=Arc::new(spec.clone());
        let history=VecDeque::from([Step::new(initial.clone(),Range::default())]);
        Self{creative:creative::Bar::new(d.creative_active()&&layer.is_none()),spec,initial,history,cursor:0,last:None,target:Target::new(d),layer,selection:Range::default(),
            reselect:false,focus:true,body_focus:true,fixed,locked,tab:0,serial:1,
            preview:Default::default(),controls:Default::default(),message:String::new(),save_requested:false,saving:None}
    }
    fn submit(&mut self,d:&Desk,library:&library::Library)->Result<()>{
        if self.locked{return Err(LOCKED.into());}
        if !self.target.matches(d){return Err(CHANGED.into());}
        if self.spec.value.trim().is_empty(){return Err("请先输入文字".into());}
        if self.saving.is_some(){return Ok(());}
        self.preview.pause();
        self.spec.validate()?;
        let (_,mut doc)=d.editor.snapshot();
        let layer=self.layer;let spec=self.spec.clone();
        let raster=self.creative.raster;
        let fonts=library.bundle(d,&spec);
        let pool=d.resources.queue()?;
        let cap=pool.stats().memory_limit.min(if d.android{384*MIB}else{1024*MIB});
        self.saving=Some(pool.submit(Priority::Interactive,cap,move|ctx|{
            let result=fonts.use_faces(cap,ctx,|faces,budget|text::apply(&mut doc,layer,&spec,faces,budget,ctx))?;
            if raster{
                ctx.checkpoint()?;
                if !text::rasterize(doc.active_mut())?{return Err("未能转换文字，原图层未更改".into());}
                doc.validate()?;
            }
            Ok((doc,result))
        })?);
        Ok(())
    }
    fn select(&mut self,range:Range){
        self.selection=range;self.reselect=true;self.focus=true;
    }
    fn step(&mut self,delta:i32){
        let at=self.cursor.saturating_add_signed(delta as isize);
        if at>=self.history.len()||at==self.cursor{return;}
        let item=&self.history[at];
        self.spec=(*item.spec).clone();
        let range=item.range;
        self.select(range);
        self.cursor=at;self.serial+=1;self.last=None;self.message.clear();
    }
    fn record(&mut self,key:&'static str){
        if *self.history[self.cursor].spec==self.spec{
            self.history[self.cursor].range=self.selection;
            return;
        }
        self.history.truncate(self.cursor+1);
        let stamp=Instant::now();
        let merge=!key.is_empty()&&self.cursor!=0&&self.last.is_some_and(|(k,t)|k==key&&stamp.saturating_duration_since(t)<Duration::from_millis(470));
        if merge{self.history.pop_back();}
        let item=Step::new(Arc::new(self.spec.clone()),self.selection);
        self.history.push_back(item);
        let mut cost=self.history.iter().map(|item|item.cost).sum::<usize>();
        while self.history.len()>2&&(cost>16*MIB||self.history.len()>90){
            if let Some(step)=self.history.pop_front(){cost=cost.saturating_sub(step.cost);}
        }
        self.cursor=self.history.len()-1;
        self.serial+=1;self.last=Some((key,stamp));self.message.clear();
    }
    fn key(&mut self,key:Key,m:Modifiers)->bool{
        let command=m.command||m.ctrl;
        if command&&key==Key::Enter{self.save_requested=true;return true;}
        if !self.body_focus{return false;}
        if command&&(key==Key::Z||key==Key::Y){
            self.step(if key==Key::Y||m.shift{1}else{-1});
            return true;
        }
        let range=self.selection;
        let before=self.spec.selected_character(range);
        let para=self.spec.selected_paragraph(range);
        let mut c=before.clone();let mut p=para.clone();
        match key{
            Key::B if command&&!m.alt=>c.weight=!c.weight,
            Key::I if command&&!m.alt=>c.italic=!c.italic,
            Key::U if command&&!m.alt=>c.underline=!c.underline,
            Key::L|Key::C|Key::R|Key::J if command&&m.shift=>{
                p.align=match key{Key::C=>text::Align::Center,Key::R=>text::Align::Right,_=>text::Align::Left};
                p.justify=if key==Key::J{text::Justify::ExceptLast}else{text::Justify::None};
            }
            Key::Comma|Key::Period if command&&m.shift=>{
                let delta=if m.alt{10.}else{2.};
                c.size=(c.size+if key==Key::Comma{-delta}else{delta}).clamp(1.,4096.);
            }
            Key::Q if command&&m.shift=>c.tracking=0.,
            Key::X if command&&m.shift=>if m.alt{c.stretch_y=1.}else{c.stretch_x=1.},
            Key::A if command&&m.shift&&m.alt=>p.spacing=1.25,
            Key::ArrowLeft|Key::ArrowRight|Key::ArrowUp|Key::ArrowDown if m.alt=>{
                let n=if matches!(key,Key::ArrowUp|Key::ArrowLeft){-1.}else{1.}*if command{5.}else{1.};
                if matches!(key,Key::ArrowLeft|Key::ArrowRight){
                    c.tracking=(c.tracking+n*20.).clamp(-1000.,10000.);
                }else if m.shift{c.shift=(c.shift-n*2.).clamp(-4096.,4096.);}
                else{p.spacing=(p.spacing+n*2./c.size).clamp(0.1,10.);}
            }
            _=>return false,
        }
        self.spec.set_character(range,CharacterPatch::between(&before,&c));
        self.spec.set_paragraph(range,ParagraphPatch::between(&para,&p));
        self.record("keys");
        true
    }
}
