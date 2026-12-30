use super::*;

type Task=Box<dyn FnOnce(&Document,Option<&Selection>,Work<'_>)->Result<Answer,String>+Send>;
pub(super) struct Request{
    pub(super) title:&'static str,
    action:Option<crate::actions::ActionParam>,
    task:Task,
}
pub(super) struct Job{
    pub(super) title:&'static str,
    action:Option<crate::actions::ActionParam>,
    stamp:Stamp,
    ticket:Ticket<Answer>,
}
pub(super) enum Answer{
    Selection(Option<Selection>),
    Quick(Selection),
    Document(Box<Document>,Option<Channel>),
    Open(Box<Document>,String),
    NoChange,
}
pub(super) struct Stamp{
    project:u64,revision:u64,layer:u64,mask:bool,
    selection:Option<SelectionToken>,quick:Option<SelectionToken>,
}
impl Stamp{
    pub(super) fn capture(d:&Desk)->Self{
        let doc=d.editor.doc();
        Self{project:d.projects.current.key,revision:d.editor.revision(),layer:doc.active,mask:doc.edit_mask,
            selection:doc.selection.as_ref().map(Selection::token),
            quick:d.selections.quick.as_ref().map(|q|q.mask.token())}
    }
    pub(super) fn current(&self,d:&Desk)->bool{
        self.project==d.projects.current.key && self.revision==d.editor.revision() &&
        self.layer==d.editor.doc().active && self.mask==d.editor.doc().edit_mask &&
        !d.editor.drawing() && !d.paint.busy() &&
        matches_selection(&self.selection,d.editor.doc().selection.as_ref()) &&
        matches_selection(&self.quick,d.selections.quick.as_ref().map(|q|&q.mask))
    }
}

impl Desk{
    pub(super) fn select_job(&mut self,title:&'static str,
        f:impl FnOnce(&Document,Option<&Selection>,Work<'_>)->Result<Answer,String>+Send+'static){
        self.select_recorded(title,None,f);
    }
    pub(super) fn select_recorded(&mut self,title:&'static str,action:Option<crate::actions::ActionParam>,
        f:impl FnOnce(&Document,Option<&Selection>,Work<'_>)->Result<Answer,String>+Send+'static){
        if self.selections.pending.len()>=16{
            self.message="当前选区操作较多，请稍候再试".into();return;
        }
        let req=Request{title,action,task:Box::new(f)};
        if self.selections.job.is_some(){self.selections.pending.push_back(req);}
        else if let Err(e)=self.start_selection_job(req){self.message=e;}
    }
    fn start_selection_job(&mut self,request:Request)->Result<(),String>{
        if self.editor.drawing()||self.paint.busy(){return Err("请先结束笔画".into());}
        let mut doc=self.editor.doc().clone();
        if let Some(s)=&self.selections.creative{doc.selection=s.current.clone();}
        let quick=self.selections.quick.as_ref().map(|q|q.mask.clone());
        let ceiling=if self.low_memory(){64}else if self.android{224}else{640};
        let budget=(self.resources.limits.bytes()/2).min(ceiling*MIB);
        let stamp=Stamp::capture(self);
        let ticket=self.resources.queue()?.submit(Priority::Interactive,budget,move|ctx|{
            (request.task)(&doc,quick.as_ref(),Work::new(ctx,budget))
        })?;
        self.message.clear();
        self.selections.job=Some(Job{title:request.title,ticket,stamp,action:request.action});
        Ok(())
    }
    pub(super) fn poll_selection_jobs(&mut self){
        let Some(job)=self.selections.job.as_mut() else{return;};
        let Some(result)=job.ticket.try_take() else{return;};
        let completed=self.selections.job.take().unwrap();
        let result=result.and_then(|value|{
            if !completed.stamp.current(self){return Err("画布已变化，本次选区计算已取消".into());}
            self.apply_selection_answer(completed.title,value)?;
            if self.editor.revision()!=completed.stamp.revision{self.action_committed(completed.action);}
            Ok(())
        }).and_then(|()|{
            if let Some(req)=self.selections.pending.pop_front(){self.start_selection_job(req)?;}
            Ok(())
        });
        self.creative_polled(result.is_ok());
        if let Err(e)=result{
            self.message=e;self.selections.pending.clear();
        }
        self.context.request_repaint();
    }
    fn apply_selection_answer(&mut self,title:&str,value:Answer)->Result<(),String>{
        match value{
            Answer::Selection(next)=>{
                if let Some(s)=self.selections.creative.as_mut(){
                    s.store(next,self.resources.limits.bytes()/6);
                }else{self.commit_mask(title,next)?;}
            }
            Answer::Quick(next)=>{
                let quick=self.selections.quick.as_mut().ok_or("快速蒙版已关闭")?;
                quick.update(next,self.resources.limits.bytes()/6);
            }
            Answer::Document(next,focus)=>{
                let old=self.editor.doc().selection.clone();
                let changed=old.as_ref().is_some_and(|a|next.selection.as_ref().is_none_or(|b|!a.same(b)));
                self.editor.edit(title,|d|{*d=*next;Ok(())})?;
                if changed{self.shell.last_selection=old;}
                if let Some(c)=focus{self.edit_channel(&c);}
            }
            Answer::Open(doc,title)=>{
                self.open_generated(*doc,title);
                self.editor.mark_dirty();
            }
            Answer::NoChange=>return Ok(()),
        }
        self.selections.overlay.invalidate();
        Ok(())
    }
    pub(super) fn commit_mask(&mut self,title:&str,next:Option<Selection>)->Result<(),String>{
        let old=self.editor.doc().selection.clone();
        if matches!((&old,&next),(None,None))||old.as_ref().zip(next.as_ref()).is_some_and(|(a,b)|a.same(b)){return Ok(());}
        self.editor.edit(title,|d|{d.selection=next;Ok(())})?;
        if old.is_some(){self.shell.last_selection=old;}
        self.selections.overlay.invalidate();
        Ok(())
    }
    /// Read the layer under a modified thumbnail or label click. Activating
    /// the source first would redirect the next brush stroke to that layer.
    pub(crate) fn load_layer_alpha(&mut self,id:u64,mask:bool,modifiers:egui::Modifiers){
        if self.selection_captured() || self.creative_selecting(){return;}
        self.finish_ink();
        self.check_selection_project();
        if !self.selection_finish(){return;}
        if !mask && self.editor.doc().layer(id).is_some_and(|l|l.group){
            self.message="请点按组内的像素图层或组蒙版".into();
            return;
        }
        let how=match (modifiers.shift,modifiers.alt){
            (true,true)=>Mode::Intersect,(true,false)=>Mode::Add,
            (false,true)=>Mode::Subtract,(false,false)=>Mode::Replace,
        };
        if modifiers.alt && self.editor.doc().selection.is_none(){return;}
        let source=if mask{Source::Mask(id)}else{Source::Layer(id)};
        self.selections.hidden=false;
        self.load_source(Input::new(source,Component::Alpha),how);
    }
    pub(super) fn load_source(&mut self,input:Input,mode:Mode){
        self.end_channel_edit();
        let action=self.action_source(input,mode);
        self.select_recorded("载入选区",action,move|d,_,w|{
            let loaded=mask::extract(d,input,true,w)?;
            let out=mask::combine(d.selection.as_ref(),&loaded,mode,w.reserve(loaded.bytes())?)?;
            Ok(Answer::Selection(Some(out)))
        });
    }
}
