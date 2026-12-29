use super::*;
use mousedraw_filters as fx;
use mousedraw_workset::Context as Work;
use std::collections::VecDeque;
mod infer;
mod serialize;

use crate::paint::ActionInk;
enum Candidate{
    Command(u16),
    Exact(Step),
    Filter(fx::Job),
}
enum Captured{
    Ready(Step),
    Ink(Box<ActionInk>),
    Pending(Ticket<Step>),
}
struct Entry{revision:Option<u64>,out:Captured}
struct Undo{revision:u64,id:String}
pub(super) struct Capture{
    project:u64,revision:u64,before:Document,rows:Vec<u64>,candidate:Option<Candidate>,
    events:VecDeque<Entry>,
    recorded:Vec<Undo>,undone:Vec<(u64,Captured)>,count:usize,skipped:usize,samples:usize,
    pub(super) closing:bool,seen:f64,
}
impl Capture{
    fn new(d:&Desk)->Self{
        Self{project:d.projects.current.key,revision:d.editor.revision(),before:d.editor.doc().clone(),rows:d.selected_layers(),
            candidate:None,events:VecDeque::new(),recorded:vec![],undone:vec![],samples:0,
            count:0,skipped:0,closing:false,seen:d.now}
    }
    fn ready(&mut self,revision:Option<u64>,step:Step){
        self.events.push_back(Entry{revision,out:Captured::Ready(step)});
    }
    fn prepare(&mut self,d:&Desk,f:impl FnOnce(&Work,usize)->Result<Step>+Send+'static)->Result<()>{
        let size=budget(d).min(64*MIB);
        let task=d.resources.queue()?.submit(Priority::Background,size,move|ctx|{ctx.checkpoint()?;f(ctx,size)})?;
        self.events.push_back(Entry{revision:Some(d.editor.revision()),out:Captured::Pending(task)});
        Ok(())
    }
    fn settled(&self)->bool{self.events.is_empty()}
    fn update(&mut self,d:&Desk){
        self.before=d.editor.doc().clone();
        self.revision=d.editor.revision();
        self.rows=d.selected_layers();
    }
    fn undo(&mut self,a:&mut Actions){
        if let Some(i)=self.events.iter().rposition(|event|event.revision==Some(self.revision)){
            if let Some(entry)=self.events.remove(i){self.undone.push((self.revision,entry.out));}
        }else if self.recorded.last().is_some_and(|u|u.revision==self.revision)
            &&let Some(op)=self.recorded.pop()&&let Some(recipe)=a.book.selected_mut()
            &&let Some(i)=recipe.steps.iter().position(|s|s.id==op.id){
            self.undone.push((op.revision,Captured::Ready(recipe.steps.remove(i))));
            a.step=i.checked_sub(1);
            self.count=self.count.saturating_sub(1);
        }
    }
    fn observe(&mut self,a:&mut Actions,d:&mut Desk)->Result<()>{
        let rev=d.editor.revision();
        if let Some(queue)=&mut d.paint.action_results&&queue.last.is_some(){
            let queue=std::mem::take(queue);
            self.skipped+=queue.skipped;
            self.undone.clear();
            for (id,stroke) in queue.strokes{
                if self.samples+stroke.points.len()>act::MAX_SAMPLES*2||self.events.len()+self.count>=act::MAX_STEPS{
                    self.skipped+=1;continue;
                }
                self.samples+=stroke.points.len();
                self.events.push_back(Entry{revision:Some(id),out:Captured::Ink(stroke)});
            }
            if queue.last==Some(rev){
                self.candidate=None;self.update(d);return Ok(());
            }
        }
        let doc=d.editor.doc();
        let new_revision=rev!=self.revision;
        if !new_revision{
            if d.editor.drawing()||d.paint.busy(){return Ok(());}
            let rows=d.selected_layers();
            if doc.active!=self.before.active||doc.edit_mask!=self.before.edit_mask||rows!=self.rows{
                let code=match self.candidate.take(){Some(Candidate::Command(code))=>code,_=>0};
                if let Some(step)=infer::selection(d,code,&rows){self.ready(None,step);}
                self.update(d);
            }
            if !d.edits.modal()&&!d.filters.modal()&&!d.geometry.modal()&&!d.selections.busy()&&!d.selections.modal()&&
                !d.paths.busy()&&!d.paths.modal()&&d.now>self.seen+0.15{
                self.candidate=None;
            }
            return Ok(());
        }
        let candidate=self.candidate.take();
        if matches!(candidate,Some(Candidate::Command(26|28))){
            self.undo(a);self.update(d);return Ok(());
        }
        if matches!(candidate,Some(Candidate::Command(27))){
            if self.undone.last().is_some_and(|(r,_)|*r==rev)&&let Some((_,out))=self.undone.pop(){
                self.events.push_back(Entry{revision:Some(rev),out});
            }
            self.update(d);return Ok(());
        }
        self.undone.clear();
        let label=d.editor.history().next_back().unwrap_or("动作步骤").to_owned();
        let result=match candidate{
            Some(Candidate::Filter(job))=>self.prepare(d,move|ctx,bytes|serialize::filter(job,&label,ctx,bytes)),
            Some(Candidate::Exact(step))=>{self.ready(Some(rev),step);Ok(())}
            other=>{
                let code=if let Some(Candidate::Command(c))=other{c}else{0};
                if let Some(step)=infer::step(d,code,&self.before,&label){
                    self.ready(Some(rev),step);
                    Ok(())
                }else if let Some(mask)=&doc.selection
                    &&self.before.selection.as_ref().is_none_or(|s|!s.same(mask))&&doc.dimensions()==self.before.dimensions(){
                    let mask=mask.clone();
                    self.prepare(d,move|ctx,bytes|{
                        let area=act::store_mask(&mask,bytes,ctx)?;
                        Ok(Step::new(&label,json!({"kind":"selection","source":"alpha","mode":"replace","area":area})))
                    })
                }else{
                    if a.book.tools||!matches!(label.as_str(),"绘画"|"绘制"|"画笔"|"涂抹"|"橡皮擦"){self.skipped+=1;}
                    Ok(())
                }
            }
        };
        self.update(d);
        result
    }
    fn flush(&mut self,a:&mut Actions,d:&mut Desk){
        while let Some(entry)=self.events.front_mut(){
            if matches!(entry.out,Captured::Ink(_)){
                let Some(Entry{revision,out:Captured::Ink(stroke)})=self.events.pop_front()else{break;};
                let relative=a.relative;
                let bytes=(stroke.points.len()*1024+MIB).min(40*MIB);
                let task=d.resources.queue().and_then(|pool|pool.submit(Priority::Background,bytes,move|ctx|{
                    serialize::stroke(*stroke,relative,ctx)
                }));
                match task{
                    Ok(ticket)=>{self.events.push_front(Entry{revision,out:Captured::Pending(ticket)});break;}
                    Err(e)=>{self.skipped+=1;a.fail(d,e);continue;}
                }
            }
            if let Captured::Pending(ticket)=&mut entry.out{
                let Some(result)=ticket.try_take()else{break;};
                match result{
                    Ok(step)=>entry.out=Captured::Ready(step),
                    Err(e)=>{self.skipped+=1;a.fail(d,e);self.events.pop_front();continue;}
                }
            }
            let Some(Entry{revision,out:Captured::Ready(step)})=self.events.pop_front()else{break;};
            let id=step.id.clone();
            let pos=a.step.map(|i|i+1);
            if let Err(e)=a.insert(d,step,pos){
                a.fail(d,e);self.closing=true;self.events.clear();break;
            }
            if let Some(revision)=revision{self.recorded.push(Undo{revision,id});}
            self.count+=1;
        }
    }
}
impl Actions{
    pub(super) fn start_capture(&mut self,d:&mut Desk)->Result<()>{
        if self.busy()||self.recording()||d.gallery.open||d.editor.drawing()||d.paint.busy(){return Err("请先完成正在进行的编辑".into());}
        if !d.selection_finish(){return Err(d.message.clone());}
        let selected=self.book.selected().ok_or("请先选择动作")?;
        if selected.steps.len()>=act::MAX_STEPS{return Err("当前动作已包含 300 步".into());}
        d.paint.action_results=self.book.tools.then(Default::default);
        self.recording=Some(Capture::new(d));
        self.open=true;
        self.collapsed=false;
        self.status(d,"录制已开始，完成编辑后按停止");
        Ok(())
    }
    pub(super) fn end_capture(&mut self,d:&mut Desk){
        if let Some(capture)=&mut self.recording{
            capture.closing=true;
        }
        self.poll_capture(d);
    }
    pub(super) fn poll_capture(&mut self,d:&mut Desk){
        let Some(mut c)=self.recording.take()else{return;};
        if c.project!=d.projects.current.key||d.gallery.open{
            c.closing=true;d.paint.action_results=None;
        }else if let Err(error)=c.observe(self,d){
            c.skipped+=1;self.fail(d,error);
        }
        c.flush(self,d);
        if c.closing&&!d.paint.busy()&&!d.editor.drawing()&&!d.edits.busy()&&!d.filters.busy()&&!d.selections.busy()&&c.settled(){
            d.paint.action_results=None;
            if self.error.is_empty(){
                let suffix=if c.skipped==0{String::new()}else{format!("，另有 {} 项未支持",c.skipped)};
                self.status(d,format!("录制结束，新增 {} 步{suffix}",c.count));
            }
            self.dirty(d);
        }else{
            if c.closing{d.context.request_repaint_after(Duration::from_millis(80));}
            self.recording=Some(c);
        }
    }
}

impl Desk{
    pub(crate) fn action_invoked(&mut self,code:u16){
        if !self.actions.recording()||Self::actions_supports(code){return;}
        self.with_actions(|a,d|{
            a.poll_capture(d);
            if let Some(c)=&mut a.recording&&!c.closing{
                c.candidate=Some(Candidate::Command(code));c.seen=d.now;
            }
        });
    }
    pub(crate) fn action_parameter(&mut self,label:&str,op:Value){
        if let Some(c)=&mut self.actions.recording&&!c.closing{
            c.candidate=Some(Candidate::Exact(Step::new(label,op)));c.seen=self.now;
        }
    }
    pub(crate) fn action_filter(&mut self,job:&fx::Job){
        if let Some(c)=&mut self.actions.recording&&c.project==self.projects.current.key{
            c.candidate=Some(Candidate::Filter(job.clone()));c.seen=self.now;
        }
    }
    pub(crate) fn action_clipboard(&mut self){
        if let Some(c)=&mut self.actions.recording&&let Some(Candidate::Command(code @ (30|31)))=c.candidate{
            c.ready(None,Step::command(self.shortcuts.title(code),if code==30{"copy"}else{"copyAll"}));
            c.candidate=None;
        }
    }
}
