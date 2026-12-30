//! The tablet selection toolbar operates on an A16 draft. Sampling, mask
//! arithmetic and morphology share the same cancellable worker as desktop.
//! Only the check mark (or a command needing pixels) commits the mask.
use super::*;
mod bar;
mod contour;
#[cfg(test)]
mod examples;

#[derive(Default,Clone,Copy,Debug,PartialEq,Eq)]
enum Popup{#[default]None,Tools,Options,Clipboard,Combine}

type Mask=Option<Selection>;
pub(super) struct Session{
    pub(super) options:Options,
    previous:Previous,
    key:u64,
    size:[u32;2],
    before:Option<SelectionToken>,
    hidden:bool,
    tool:u8,
    popup:Popup,
    pub(super) current:Mask,
    past:VecDeque<Mask>,
    future:Vec<Mask>,
    pending_accept:bool,
    sketch:contour::Sketch,
}
fn bytes(m:&Mask)->usize{m.as_ref().map_or(0,Selection::bytes)}
fn same(a:&Mask,b:&Mask)->bool{
    matches!((a,b),(None,None))||a.as_ref().zip(b.as_ref()).is_some_and(|(a,b)|a.same(b))
}
impl Session{
    pub(super) fn captured(&self)->bool{self.sketch.captured()}
    pub(super) fn interrupt(&mut self){self.sketch.cancel();}
    pub(super) fn drawing(&self)->bool{self.sketch.drawing()}
    pub(super) fn drop_path(&mut self){self.sketch=contour::Sketch::default();}
    pub(super) fn store(&mut self,next:Mask,budget:usize){
        self.sketch.stored();
        if same(&self.current,&next){return;}
        self.future.clear();
        self.past.push_back(std::mem::replace(&mut self.current,next));
        let mut total=self.past.iter().fold(0usize,|v,s|v.saturating_add(bytes(s)));
        while self.past.len()>1&&(self.past.len()>32||total>budget){
            total=total.saturating_sub(bytes(&self.past.pop_front().unwrap()));
        }
    }
    pub(super) fn step(&mut self,redo:bool){
        self.pending_accept=false;
        if self.sketch.step(redo){return;}
        if redo{
            if let Some(v)=self.future.pop(){
                self.past.push_back(std::mem::replace(&mut self.current,v));
            }
        }else if let Some(v)=self.past.pop_back(){
            self.future.push(std::mem::replace(&mut self.current,v));
        }
    }
    fn restore(self,d:&mut Desk){
        d.selections.options=self.options;
        d.selections.hidden=self.hidden;
        d.selections.overlay.invalidate();
        self.previous.restore_tools(d);
        d.context.request_repaint();
    }
}

impl Desk{
    pub(crate) fn creative_selecting(&self)->bool{self.selections.creative.is_some()}
    pub(super) fn creative_drawing(&self)->bool{
        self.selections.creative.as_deref().is_some_and(Session::drawing)
    }
    pub(crate) fn creative_selection_brush(&self)->bool{
        self.selections.creative.as_ref().is_some_and(|s|s.tool==3)
    }
    pub(crate) fn creative_selection_pen(&self)->Option<(f32,f32,bool)>{
        let o=&self.selections.options;
        self.creative_selection_brush().then_some((o.diameter,o.opacity,o.mode==Mode::Subtract))
    }
    pub(crate) fn creative_selection_set_pen(&mut self,size:f32,opacity:f32,subtract:bool){
        if !self.creative_selection_brush()||!size.is_finite()||!opacity.is_finite(){return;}
        let o=&mut self.selections.options;
        o.diameter=size.clamp(1.,1200.);
        o.opacity=opacity.clamp(0.,1.);
        o.mode=if subtract{Mode::Subtract}else{Mode::Add};
        self.context.request_repaint();
    }
    pub(crate) fn creative_selection(&mut self){
        if self.creative_selecting(){self.creative_selection_close(true);}
        else{self.creative_selection_tool(0);}
    }
    /// Menu slots: lasso, rectangle, wand, brush, polygon, curve, ellipse,
    /// global colour. The lower toolbar can group the same tools differently.
    pub(crate) fn creative_selection_tool(&mut self,tool:u8){
        if tool>7||!self.creative_active()||self.input.contact.is_some()||self.selection_captured(){return;}
        self.check_selection_project();
        if !self.creative_selecting(){
            self.finish_ink();
            if !self.selection_finish(){return;}
            self.end_channel_edit();
            if self.drafting.shape().is_some(){self.drafting_select(None);}
            let doc=self.editor.doc();
            self.selections.creative=Some(Box::new(Session{
                key:self.projects.current.key,size:doc.dimensions(),
                before:doc.selection.as_ref().map(Selection::token),
                current:doc.selection.clone(),past:VecDeque::new(),future:Vec::new(),
                options:self.selections.options.clone(),previous:Previous::capture(self),
                hidden:self.selections.hidden,tool,popup:Popup::None,pending_accept:false,sketch:Default::default(),
            }));
            self.selections.hidden=false;
            self.selections.options.mode=Mode::Add;
            self.selections.overlay.invalidate();
            self.input.clear_tools();
        }
        if self.selections.busy(){self.message="正在处理选区…".into();return;}
        if self.selections.path.is_some()||self.creative_drawing(){
            self.message="请先闭合路径，或按 Esc 放弃当前路径".into();return;
        }
        let s=self.selections.creative.as_mut().unwrap();
        if s.tool!=tool{s.drop_path();}
        s.tool=tool;
        s.popup=Popup::None;
        self.selections.options.contiguous=tool!=7;
        self.selections.tool=Some([272,271,273,335,331,331,328,273][tool as usize]);
        self.shell.chooser=false;
        self.message.clear();
        self.context.request_repaint();
    }
    pub(crate) fn creative_selection_close(&mut self,apply:bool)->bool{
        let Some(s)=self.selections.creative.as_ref()else{return true;};
        if apply{
            if self.selections.busy()||self.selection_captured()||self.selections.path.is_some()||s.drawing(){
                self.message="请先完成当前选区".into();return false;
            }
            let doc=self.editor.doc();
            if s.key!=self.projects.current.key||s.size!=doc.dimensions()||
                !matches_selection(&s.before,doc.selection.as_ref()){
                self.message="原选区已变化，未覆盖画布，草稿仍保留".into();
                return false;
            }
            if let Err(e)=self.commit_mask("选区",s.current.clone()){
                self.message=e;return false;
            }
        }else{
            self.selection_interrupt();
            self.selections.path=None;
            self.selections.job=None;
            self.selections.pending.clear();
        }
        self.selections.creative.take().unwrap().restore(self);
        true
    }
    pub(super) fn cancel_creative_popup(&mut self)->bool{
        let Some(s)=self.selections.creative.as_mut()else{return false;};
        if s.popup==Popup::None{return false;}
        s.pending_accept=false;
        s.popup=Popup::None;
        self.context.request_repaint();
        true
    }
    pub(super) fn creative_accept(&mut self){
        if self.creative_drawing()&&!self.selections.busy(){
            self.close_creative_path();
            if !self.selections.busy(){return;}
        }
        if self.selections.path.is_some(){self.close_selection_path();}
        if self.selections.path.is_some(){return;}
        if self.selections.busy(){
            if let Some(s)=self.selections.creative.as_mut(){s.pending_accept=true;}
        }else{self.creative_selection_close(true);}
    }
    pub(super) fn creative_polled(&mut self,success:bool){
        if let Some(s)=self.selections.creative.as_mut(){s.sketch.complete(success);}
        if !success{
            if let Some(s)=self.selections.creative.as_mut(){s.pending_accept=false;}
        }else if self.selections.creative.as_ref().is_some_and(|s|s.pending_accept)&&!self.selections.busy(){
            self.creative_selection_close(true);
        }
    }
    pub(super) fn creative_operation(&mut self,code:u16){
        if !self.creative_selecting()||self.selection_captured(){return;}
        if self.selections.busy()||self.selections.path.is_some()||self.creative_drawing(){
            self.message="请先完成当前选区".into();return;
        }
        if self.current_mask().is_none()&&!matches!(code,176|32|33|259){
            self.message="请先建立选区".into();return;
        }
        let session=self.selections.creative.as_mut().unwrap();
        session.popup=Popup::None;
        match code{
            176|177=>{
                let m=(code==176).then(||Selection::new(session.size,65535));
                session.store(m,self.resources.limits.bytes()/6);
                self.selections.overlay.invalidate();
            }
            179=>self.select_job("反向",|d,_,w|{
                let m=d.selection.as_ref().ok_or("请先建立选区")?;
                Ok(Answer::Selection(Some(mask::remap(m,|v|!v,w)?)))
            }),
            198..=200|203=>self.open_selection_dialog(code),
            29..=36|45|113|114|259=>{
                if !self.creative_selection_close(true){return;}
                if code==36{self.input.clear_tools();}
                self.run_command(code);
            }
            _=>{}
        }
        self.context.request_repaint();
    }
}
