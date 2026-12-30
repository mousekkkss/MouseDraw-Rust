//! Layout snapping and constrained ink use separate input paths. Neither
//! a visible grid nor an ordinary alignment hint changes freehand samples.
use crate::{desk::Desk,View,Phase,Pointer,Source,widgets};
use egui::{Ui,Pos2,Vec2,Color32 as C,Rect,Stroke,Context,Align2,FontId,Sense,pos2,vec2};
use mousedraw_canvas::{Brush,InkPoint,Document};
use mousedraw_ink::Symmetry;
use mousedraw_guides::{self as core,Axis,Bounds,Point,Book,State,Layout,Unit,Style,Grid,Line,Snap,Hit,Targets,
    Ruler,Rulers,Kind,Camera,Projection,Constraint,Class};
use mousedraw_workset::{Ticket,Priority};
use serde::{Serialize,Deserialize};
use std::sync::Arc;
use lucide_icons::Icon;
mod input;
mod draw;
mod ui;
#[cfg(test)]
mod tests;
use input::{Drag,StrokeLock};
use ui::Dialog;
const ROOT:&str=mousedraw_paths::ROOT;
const MIB:usize=1<<20;
fn point(p:Pos2)->Point{Point::new(p.x as f64,p.y as f64)}
fn pos(p:Point)->Pos2{pos2(p.x as f32,p.y as f32)}
fn bounds(r:Rect)->Bounds{Bounds::new(point(r.min),point(r.max))}
fn screen(v:&View,p:Point)->Pos2{v.screen(pos(p))}
fn pixel(v:&View)->f64{1./f64::from(v.zoom.max(0.00001))}
fn full(d:&Document)->Bounds{Bounds::new(Point::ZERO,Point::new(d.width as f64,d.height as f64))}

#[derive(Clone,Debug,PartialEq,Serialize,Deserialize)]
#[serde(default)]
pub struct Preferences{
    pub show:bool,pub locked:bool,pub smart:bool,pub pixel_grid:bool,pub scaled:bool,pub snaps:Snap,
    pub guide:[u8;3],pub indicator:[u8;3],pub symmetry_axis:bool,pub symmetry_origin:Option<[f32;2]>,pub angle:f32,
}
impl Default for Preferences{
    fn default()->Self{
        Self{show:true,locked:false,smart:true,pixel_grid:false,scaled:false,snaps:Snap::default(),
            guide:[18,201,228],indicator:[232,46,150],symmetry_axis:true,symmetry_origin:None,angle:0.}
    }
}
#[derive(Default)]
pub struct Guides{
    prefs:Preferences,key:u64,active:u64,layer:String,root:Option<Arc<str>>,state:State,
    pending:Option<Ticket<(State,String)>>,writer:Option<Ticket<Arc<str>>>,error:Option<String>,
    drag:Option<Drag>,stroke:Option<StrokeLock>,dialog:Option<Box<Dialog>>,
    targets:Targets,version:Option<u64>,collect:Option<(u64,Ticket<Targets>)>,align:Option<(Hit,f64)>,
}
impl Guides{
    pub fn release_textures(&mut self){if let Some(panel)=&mut self.dialog{panel.release_preview();}}
    pub fn preferences(&self)->&Preferences{&self.prefs}
    pub(crate) fn snap_checked(&self,code:u16)->bool {
        let r=&self.display().rulers;
        match code { 231=>r.ordinary, 232=>r.special, 233=>r.grid, 234=>r.snap, _=>false }
    }
    pub fn restore_preferences(&mut self,mut p:Preferences){
        p.snaps.strength=p.snaps.strength.clamp(0.,100.);p.snaps.radius=p.snaps.radius.clamp(1.,64.);
        p.angle=if p.angle.is_finite(){p.angle.rem_euclid(360.)}else{0.};
        p.symmetry_origin=p.symmetry_origin.map(|v|v.map(|n|if n.is_finite(){n.clamp(0.,1.)}else{0.5}));
        self.prefs=p;
    }
    pub fn modal(&self)->bool{self.dialog.is_some()}
    pub fn busy(&self)->bool{self.writer.is_some()}
    fn same(&self,doc:&Document,key:u64)->bool{
        self.key==key&&self.active==doc.active&&match (&self.root,doc.metadata.get(ROOT)){
            (None,None)=>true,(Some(a),Some(b))=>Arc::ptr_eq(a,b),_=>false,
        }
    }
    fn open(&mut self,code:u16,doc:&Document,symmetry:Symmetry,grid:bool,rulers:bool){
        let mut draft=Dialog::new(code,self,doc,symmetry);
        draft.grid=grid;draft.scales=rulers;
        self.dialog=Some(Box::new(draft));
    }
    fn display(&self)->&State{
        if let Some(stage)=&self.dialog{return &stage.state;}
        if let Some(drag)=&self.drag{return &drag.value;}
        &self.state
    }
}
impl Desk{
    #[cfg(test)]
    pub(crate) fn guide_example(&mut self){
        self.guides_command(230);
        if let Some(p)=self.aids.dialog.as_mut(){p.example();}
    }
    pub fn guides_supports(code:u16)->bool{(215..=234).contains(&code)}
    pub fn guides_captured(&self)->bool{self.aids.drag.is_some()||self.creative_dragging()}
    pub(crate) fn guide_locked(&self)->bool{self.aids.stroke.is_some()}
    pub fn guides_cancel(&mut self)->bool{
        if self.creative_abort_drag(){return true;}
        if self.aids.dialog.take().is_some(){return true;}
        if self.aids.drag.take().is_some(){return true;}
        if self.aids.writer.take().is_some(){self.message="已取消辅助线修改".into();return true;}
        false
    }
    pub fn guides_interrupt(&mut self){self.creative_abort_drag();self.aids.drag=None;self.aids.stroke=None;self.aids.align=None;}
    pub fn guides_finish(&mut self)->bool{
        if self.aids.modal()||self.guides_captured()||self.aids.busy(){self.message="请先完成参考线或尺规设置".into();return false;}
        true
    }
    pub fn guide_brush(&self,brush:&mut Brush){
        brush.symmetry_center=self.aids.prefs.symmetry_origin.map(|[x,y]|[x*self.view.size.x,y*self.view.size.y]);
        brush.symmetry_angle=self.aids.prefs.angle.to_radians();
    }
    fn sync_guides(&mut self){
        let doc=self.editor.doc();
        let key=self.projects.current.key;
        if !self.aids.same(doc,key){
            // The queued writer serializes the entire metadata envelope. Drop
            // its ticket before swapping the snapshot so it can never replace
            // a concurrent path edit or an undo with the previous envelope.
            if self.aids.writer.take().is_some(){self.message="原工程已变化，未写入过期的辅助线设置".into();}
            if self.aids.key!=key{
                let prefs=self.aids.prefs.clone();
                self.aids=Guides{prefs,..Default::default()};
            }
            let a=&mut self.aids;
            a.key=key;a.active=doc.active;a.layer.clear();a.root=doc.metadata.get(ROOT).cloned();
            a.state=State::default();a.drag=None;a.dialog=None;a.stroke=None;a.pending=None;a.error=None;
            a.targets=Targets::canvas(doc.dimensions());a.version=None;a.collect=None;a.align=None;
            let n=a.root.as_ref().map_or(0,|v|v.len());
            let load=|doc:&Document|->Result<_,String>{
                let state=State::load(doc)?;
                let layer=if state.rulers.items.iter().any(|r|r.layer.is_some()){core::layer_name(doc,doc.active)}else{String::new()};
                Ok((state,layer))
            };
            if n<=64*1024{
                match load(doc){
                    Ok((state,layer))=>{a.state=state;a.layer=layer;}
                    Err(e)=>a.error=Some(e),
                }
            }else{
                let copy=doc.clone();
                match self.resources.queue().and_then(|q|q.submit(Priority::Interactive,(n*3).max(2*MIB),move|ctx|{
                    ctx.checkpoint()?;load(&copy)
                })){
                    Ok(ticket)=>a.pending=Some(ticket),Err(e)=>a.error=Some(e),
                }
            }
        }
        if let Some(done)=self.aids.pending.as_mut().and_then(|t|t.try_take()){
            self.aids.pending=None;
            match done{
                Ok((state,layer))=>{self.aids.state=state;self.aids.layer=layer;}
                Err(e)=>self.aids.error=Some(e),
            }
        }
    }
    fn save_guides(&mut self,state:State,title:&'static str)->Result<(),String>{
        if !self.aids.same(self.editor.doc(),self.projects.current.key)||self.aids.pending.is_some()||self.aids.busy(){
            return Err("原工程已变化或辅助线仍在载入，请重试".into());
        }
        if let Some(e)=&self.aids.error{return Err(e.clone());}
        if self.aids.state==state{return Ok(());}
        state.validate()?;
        let n=self.aids.root.as_ref().map_or(0,|v|v.len());
        if n<96*1024&&state.guides.items.len()<256{
            self.editor.edit(title,move|d|state.save(d))?;
            self.sync_guides();return Ok(());
        }
        let mut snapshot=self.editor.doc().clone();
        let ticket=self.resources.queue()?.submit(Priority::Interactive,(n*8).max(8*MIB),move|ctx|{
            ctx.checkpoint()?;state.save(&mut snapshot)?;ctx.checkpoint()?;
            snapshot.metadata.remove(ROOT).ok_or_else(||"保存尺规失败".into())
        })?;
        self.aids.writer=Some(ticket);
        Ok(())
    }
    pub fn tick_guides(&mut self){
        if let Some(done)=self.aids.writer.as_mut().and_then(|t|t.try_take()){
            self.aids.writer=None;
            let result=done.and_then(|root|{
                if !self.aids.same(self.editor.doc(),self.projects.current.key)||self.paint.busy()||self.editor.drawing(){
                    return Err("原工程已变化，本次参考线修改未应用".into());
                }
                self.editor.edit("调整参考线与尺规",move|d|{d.metadata.insert(ROOT.into(),root);Ok(())})
            });
            if let Err(e)=result{self.message=e;}
        }
        self.sync_guides();
        if self.aids.align.as_ref().is_some_and(|(_,until)|self.now>*until){self.aids.align=None;}
        let needed=self.aids.prefs.snaps.enabled&&(self.geometry.active()||self.aids.drag.is_some()
            ||matches!(self.input.extra,Some(264|268|274|288..=290|293|294|339..=343))
            ||matches!(self.selection_tool_id(),Some(271|328|329|330|331|334|338)));
        if !needed||self.editor.drawing()||self.paint.busy(){return;}
        let version=self.editor.revision();
        if self.aids.version==Some(version){return;}
        if let Some((_,ticket))=self.aids.collect.as_mut(){
            if let Some(done)=ticket.try_take(){
                let (rev,_)=self.aids.collect.take().unwrap();
                if rev==version{
                    self.aids.version=Some(version);
                    if let Ok(targets)=done{self.aids.targets=targets;}
                }
            }
            return;
        }
        let d=self.editor.doc().clone();
        let request=self.resources.queue().and_then(|q|q.submit(Priority::Background,6*MIB,move|ctx|Targets::collect(&d,ctx)));
        if let Ok(t)=request{self.aids.collect=Some((version,t));}else{self.aids.version=Some(version);}
    }
    pub(crate) fn sketch_ruler(&mut self,kind:Kind){
        if self.aids.modal(){return;}
        if self.run_command(230)&&let Some(panel)=&mut self.aids.dialog{
            panel.begin_kind(kind);
        }
    }
    pub fn guides_command(&mut self,code:u16)->bool{
        if !Self::guides_supports(code){return false;}
        if self.aids.modal()||self.guides_captured()||self.aids.busy(){return true;}
        self.sync_guides();
        let p=&mut self.aids.prefs;
        match code{
            215=>self.grid=!self.grid,216=>p.snaps.grid=!p.snaps.grid,217=>self.rulers=!self.rulers,
            218=>p.show=!p.show,219=>p.locked=!p.locked,220=>p.snaps.enabled=!p.snaps.enabled,
            221=>p.smart=!p.smart,222=>p.pixel_grid=!p.pixel_grid,
            _=>{
                self.finish_ink();
                if self.aids.pending.is_some(){self.message="参考线与尺规正在载入".into();return true;}
                if let Some(e)=&self.aids.error{self.message=e.clone();return true;}
                let mut state=self.aids.state.clone();
                let r=&mut state.rulers;
                match code{
                    223|224 if self.aids.prefs.locked=>{self.message="请先解除参考线锁定".into();return true;}
                    223=>state.guides.clear_unlocked(),
                    224=>{
                        let Some([a,b,c,d])=self.editor.doc().selection.as_ref().and_then(|v|v.bounds())else{
                            self.message="请先建立选区".into();return true;
                        };
                        if let Err(e)=state.guides.add_box(Bounds::new(Point::new(a as f64,b as f64),Point::new(c as f64,d as f64)),self.aids.prefs.guide){
                            self.message=e;return true;
                        }
                        self.aids.prefs.show=true;
                    }
                    225..=230=>{self.aids.open(code,self.editor.doc(),self.shell.options.symmetry,self.grid,self.rulers);return true;}
                    231=>r.ordinary=!r.ordinary,232=>r.special=!r.special,233=>r.grid=!r.grid,234=>r.snap=!r.snap,
                    _=>return false,
                }
                if let Err(e)=self.save_guides(state,"调整参考线与尺规"){self.message=e;}
            }
        }
        true
    }
}
