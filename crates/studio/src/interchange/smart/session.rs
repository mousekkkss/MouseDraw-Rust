use super::*;
const LABEL:&str="编辑智能对象内容";
const STALE:&str="上一级工程已变化，未覆盖任何更新。请先保存内部原稿副本，再返回上一级";
const MISSING:&str="上一级标签已关闭或暂时休眠，请先恢复上一级工程";
const CAPTURE_MEMORY:&str="工作内存不足，未更新上一级工程。内部原稿和已有恢复记录已保留，请稍后重试";

struct Session{
    parent:u64,
    layer:u64,
    name:String,
    expected:u64,
    seen:u64,
    last:u64,
    idle:f64,
    applied:bool,
    blocked:bool,
    retry_at:Option<f64>,
}
#[derive(Clone,Copy,PartialEq,Eq)]
pub(super) enum Intent{Auto,Save,Return,Discard}
struct Step{
    child:u64,parent:u64,layer:u64,expected:u64,name:String,replace_last:bool,doc:Document,
}
struct Job{
    key:u64,revision:u64,intent:Intent,task:Ticket<Vec<Step>>,
}
struct Flush{
    root:u64,revision:u64,targets:Vec<(u64,u64)>,intent:Intent,child:u64,
}
struct Exit{
    child:u64,parent:u64,revision:u64,rollback:Option<u64>,
}
fn in_flight(d:&Desk)->bool{
    d.editor.drawing()||d.paint.busy()||d.input.contact.is_some()||d.edits.modal()||d.filters.busy()
        ||d.typography.busy()||d.paths.busy()||d.aids.busy()||d.retouch.busy()||d.history_tools.busy()
        ||d.scaling.busy()||d.patterns.busy()||d.gradient.busy()||d.styles.busy()||d.bucket.busy()
        ||d.measures.busy()||d.actions.busy()
}
#[derive(Default)]
pub(super) struct Sessions{
    rows:BTreeMap<u64,Session>,
    pending:Option<Job>,
    flush:Option<Flush>,
    closing:Option<Exit>,
}
fn checked(d:&mut Desk,key:u64,revision:u64)->Result<&mut mousedraw_canvas::Editor>{
    let editor=d.project_editor(key).ok_or(MISSING)?;
    if editor.drawing()||editor.revision()!=revision{return Err(STALE.into());}
    Ok(editor)
}
fn capture(editor:&mousedraw_canvas::Editor)->Result<Document>{
    #[cfg(test)]
    if super::tests::admission::directory_refused(){return Err(CAPTURE_MEMORY.into());}
    editor.try_snapshot().map(|(_,doc)|doc).ok_or_else(||CAPTURE_MEMORY.into())
}
fn rebuild(mut source:Document,mut chain:Vec<Step>,budget:usize,ctx:&Work)->Result<Vec<Step>>{
    const BUDGET:&str="多层智能对象同时保存超出内存预算，未更新父工程。请提高预算或先另存内部原稿";
    let mut retained=0usize;
    let mut last=0usize;
    let count=chain.len();
    for (index,step) in chain.iter_mut().enumerate(){
        ctx.checkpoint()?;
        // All previously built parents stay live until the transaction
        // commits. The encoder needs its own scratch above that storage.
        let room=budget.checked_sub(retained).ok_or(BUDGET)?;
        let input=smart::Source::from_document(source,&step.name,room,ctx)?;
        // replace_counted reserves its input document, i.e. the immediately
        // preceding step. Credit only that step, never the older ancestors.
        let swap=smart::replace_counted(&mut step.doc,step.layer,input,None,false,room+last,ctx)?;
        last=swap.retained;
        retained=retained.checked_add(last).filter(|&n|n<=budget).ok_or(BUDGET)?;
        // Only an intermediate parent becomes the next encoder's input.
        if index+1==count{break;}
        source=step.doc.try_history_copy().ok_or(CAPTURE_MEMORY)?;
    }
    Ok(chain)
}
impl Sessions{
    pub fn separate(&mut self,d:&mut Desk)->Result<()>{
        if self.active(){return Err("请先等待上次保存完成".into());}
        let key=d.projects.current.key;
        if !self.child(key){return Err(MISSING.into());}
        self.rows.remove(&key);
        d.detach_smart_child();
        Ok(())
    }
    pub fn child(&self,key:u64)->bool{self.rows.contains_key(&key)}
    pub fn depth(&self,mut key:u64)->usize{
        let mut count=0;
        while let Some(s)=self.rows.get(&key){key=s.parent;count+=1;}
        count
    }
    pub fn descendant(&self,key:u64)->Option<u64>{
        self.rows.keys().copied().filter(|child|{
            let mut ptr=*child;
            while let Some(row)=self.rows.get(&ptr){
                if row.parent==key{return true;}
                ptr=row.parent;
            }
            false
        }).max_by_key(|k|self.depth(*k))
    }
    pub fn tab(&self,key:u64)->bool{self.child(key)||self.rows.values().any(|s|s.parent==key)}
    pub fn active(&self)->bool{self.pending.is_some()||self.flush.is_some()||self.closing.is_some()}
    pub fn modal(&self)->bool{
        self.pending.as_ref().is_some_and(|p|p.intent!=Intent::Auto)
            ||self.flush.as_ref().is_some_and(|p|p.intent!=Intent::Auto)||self.closing.is_some()
    }
    pub fn existing(&self,key:u64,id:u64)->Option<u64>{
        self.rows.iter().find(|(_,s)|s.parent==key&&s.layer==id).map(|(k,_)|*k)
    }
    pub fn open(&mut self,d:&mut Desk,layer:u64,name:String,doc:Document)->Result<()>{
        // Opening runs in the background. The parent can acquire a draft
        // without changing revision while the embedded file is decoded.
        if let Some(message)=d.pending_canvas_draft(){return Err(message.into());}
        let mut key=d.projects.current.key;
        let mut depth=1;
        while let Some(s)=self.rows.get(&key){
            depth+=1;key=s.parent;
            if depth>smart::MAX_DEPTH{return Err("智能对象最多同时打开六层原稿".into());}
        }
        let parent=d.projects.current.key;
        let expected=d.editor.revision();
        d.open_smart_child(doc,format!("智能对象 · {name}"));
        let state=d.editor.revision();
        self.rows.insert(d.projects.current.key,Session{parent,layer,name,expected,
            seen:state,last:state,applied:false,idle:d.now,blocked:false,retry_at:None});
        Ok(())
    }
    fn close_target(&self,d:&Desk,key:u64,parent:u64)->Result<()>{
        if key!=d.projects.current.key||in_flight(d){return Err(CHANGED.into());}
        if let Some(message)=d.pending_canvas_draft(){return Err(message.into());}
        if !d.projects.tabs.iter().any(|t|t.file.key==parent&&t.resident()){return Err(MISSING.into());}
        if self.rows.values().any(|r|r.parent==key){return Err("请先关闭更深一层的智能对象原稿".into());}
        Ok(())
    }
    fn queue_exit(&mut self,d:&mut Desk,child:u64,parent:u64,rollback:Option<u64>)->Result<()>{
        self.close_target(d,child,parent)?;
        if let Some(expected)=rollback{
            let editor=checked(d,parent,expected)?;
            if editor.history().next_back()!=Some(LABEL)||editor.waiting_for(false).is_some(){
                return Err(STALE.into());
            }
        }
        let revision=d.editor.revision();
        d.smart_retire_child(revision)?;
        self.closing=Some(Exit{child,parent,revision,rollback});
        Ok(())
    }
    fn complete_exit(&mut self,d:&mut Desk,exit:&Exit)->Result<bool>{
        let Exit{child,parent,revision,rollback}=*exit;
        self.close_target(d,child,parent)?;
        if d.editor.revision()!=revision{return Err(CHANGED.into());}
        if !d.smart_retired(revision)?{return Ok(false);}
        // A request can span several scheduler ticks. Undo an applied
        // change only at the final synchronous close, after validating both
        // editors again. Never rewind the parent on an interrupted request.
        if let Some(expected)=rollback{
            let editor=checked(d,parent,expected)?;
            if editor.history().next_back()!=Some(LABEL)||editor.waiting_for(false).is_some()
                ||!editor.undo(){return Err(STALE.into());}
        }
        if !d.close_smart_child(parent){
            if rollback.is_some()&&let Some(editor)=d.project_editor(parent){editor.redo();}
            return Err(CHANGED.into());
        }
        if rollback.is_some(){
            if let Some(row)=self.rows.get_mut(&parent){row.blocked=false;row.retry_at=None;row.idle=d.now-2.;}
            else{d.save_smart_parent(parent);}
        }
        self.rows.remove(&child);
        Ok(true)
    }
    pub fn request(&mut self,d:&mut Desk,intent:Intent)->Result<()>{
        let child=d.projects.current.key;
        let Some(frame)=self.rows.get(&child)else{return Err(MISSING.into());};
        if self.closing.is_some(){return Ok(());}
        // Finish input before converting an automatic save into a return.
        // Its revision may have changed while a worker held the last dab.
        if intent!=Intent::Auto{
            if !d.selection_finish(){return Err("请先结束选区编辑".into());}
            d.finish_ink();
            if let Some(message)=d.pending_canvas_draft(){return Err(message.into());}
        }
        if in_flight(d){return Err("请先完成当前笔迹或图层操作".into());}
        if matches!(intent,Intent::Return|Intent::Discard){self.close_target(d,child,frame.parent)?;}
        if let Some(job)=&mut self.pending{
            if intent==Intent::Discard{job.task.cancel();self.pending=None;}
            else if job.key==child&&job.revision==d.editor.revision(){job.intent=intent;return Ok(());}
            else{job.task.cancel();self.pending=None;}
        }
        if let Some(wait)=&mut self.flush{
            if wait.child==child&&intent!=Intent::Discard&&wait.targets.first().is_some_and(|&(_,v)|v==d.editor.revision()){
                wait.intent=intent;return Ok(());
            }
            return Err("正在等待上次原稿保存完成，请稍后再试".into());
        }
        if intent==Intent::Discard{
            return self.queue_exit(d,child,frame.parent,frame.applied.then_some(frame.expected));
        }
        let revision=d.editor.revision();
        if revision==frame.last&&!d.editor.unsaved(){
            if intent==Intent::Return{return self.queue_exit(d,child,frame.parent,None);}
            let mut root=frame.parent;
            while let Some(s)=self.rows.get(&root){root=s.parent;}
            d.save_smart_parent(root);
            d.message="内部原稿已是最新版本".into();return Ok(());
        }
        let source=capture(&d.editor)?;
        let mut chain=Vec::new();
        chain.try_reserve_exact(self.depth(child)).map_err(|_|CAPTURE_MEMORY)?;
        let mut key=child;
        while let Some(row)=self.rows.get(&key){
            let editor=checked(d,row.parent,row.expected)?;
            let mut name=String::new();
            name.try_reserve_exact(row.name.len()).map_err(|_|CAPTURE_MEMORY)?;
            name.push_str(&row.name);
            chain.push(Step{
                child:key,parent:row.parent,layer:row.layer,name,expected:row.expected,
                replace_last:row.applied&&editor.history().next_back()==Some(LABEL)
                    &&editor.waiting_for(false).is_none(),
                doc:capture(editor)?,
            });
            key=row.parent;
            if chain.len()>smart::MAX_DEPTH as usize{return Err(STALE.into());}
        }
        let p=d.resources.queue()?;
        let cap=p.stats().memory_limit.min(if d.android{512*MIB}else{1536*MIB});
        let priority=if intent==Intent::Auto{Priority::Background}else{Priority::Interactive};
        let task=p.submit(priority,cap,move|ctx|rebuild(source,chain,cap,ctx))?;
        self.pending=Some(Job{key:child,revision,intent,task});
        d.context.request_repaint();Ok(())
    }
    fn apply(&mut self,d:&mut Desk,job:Job,steps:Vec<Step>)->Result<()>{
        checked(d,job.key,job.revision)?;
        for s in &steps{
            let e=checked(d,s.parent,s.expected)?;
            if s.replace_last&&(e.history().next_back()!=Some(LABEL)||e.waiting_for(false).is_some()){
                return Err(STALE.into());
            }
            s.doc.validate()?;
        }
        let mut state=job.revision;
        let mut targets=Vec::new();
        targets.try_reserve_exact(steps.len()).map_err(|_|CAPTURE_MEMORY)?;
        let mut root=job.key;
        for step in steps{
            targets.push((step.child,state));
            let e=checked(d,step.parent,step.expected)?;
            let rewound=step.replace_last&&e.undo();
            let current=e.doc().active;
            let mask=e.doc().edit_mask;
            let mut doc=step.doc;
            if let Some(l)=doc.layer(current){
                doc.edit_mask=mask&&l.mask.is_some();
                doc.active=current;
            }
            if let Err(error)=e.edit_document(LABEL,doc){
                if rewound{e.redo();}
                return Err(error);
            }
            let parent_revision=e.revision();
            let row=self.rows.get_mut(&step.child).ok_or(MISSING)?;
            row.last=state;row.seen=state;row.blocked=false;row.applied=true;row.retry_at=None;
            row.expected=parent_revision;
            root=step.parent;state=parent_revision;
        }
        d.save_smart_parent(root);
        self.flush=Some(Flush{root,revision:state,targets,intent:job.intent,child:job.key});
        Ok(())
    }
    // Only a transient directory reservation before publication qualifies.
    // Keep the same revision blocked after a second denial, or on any
    // conflict, write failure or explicit request.
    fn defer_capture(&mut self,d:&mut Desk,key:u64,revision:u64)->bool{
        let Some(row)=self.rows.get_mut(&key)else{return false;};
        if row.seen!=revision||row.retry_at.is_some(){return false;}
        row.retry_at=Some(d.now+5.);
        row.blocked=false;
        d.message="工作内存不足，内部原稿仍保留，将在 5 秒后重试".into();
        d.context.request_repaint_after(Duration::from_secs(5));
        true
    }
    fn poll(&mut self,d:&mut Desk)->Result<()>{
        if let Some(result)=self.pending.as_mut().and_then(|p|p.task.try_take()){
            let job=self.pending.take().ok_or(CHANGED)?;
            if job.intent==Intent::Auto&&((d.projects.current.key==job.key&&in_flight(d))
                ||d.project_editor(job.key).is_none_or(|e|e.drawing()||e.revision()!=job.revision)){
                if let Some(row)=self.rows.get_mut(&job.key){row.blocked=false;row.idle=d.now;}
                return Ok(());
            }
            let key=job.key;
            let automatic=(job.intent==Intent::Auto).then_some(job.revision);
            if let Err(e)=result.and_then(|steps|self.apply(d,job,steps)){
                if e==CAPTURE_MEMORY&&let Some(rev)=automatic&&self.defer_capture(d,key,rev){return Ok(());}
                if let Some(row)=self.rows.get_mut(&key){row.blocked=true;}
                return Err(e);
            }
        }
        if let Some(wait)=self.flush.take(){
            match d.smart_saved(wait.root,wait.revision){
                Ok(true)=>{
                    let mut current=false;
                    for (child,state) in wait.targets{
                        let clean=d.smart_cleanup(child,state);
                        if child==wait.child{current=clean;}
                    }
                    if current&&wait.intent==Intent::Return&&d.projects.current.key==wait.child{
                        let parent=self.rows.get(&wait.child).ok_or(MISSING)?.parent;
                        self.queue_exit(d,wait.child,parent,None)?;
                    }
                    if wait.intent!=Intent::Auto{d.message="已将原稿和联动副本保存到主工程".into();}
                }
                Ok(false)=>self.flush=Some(wait),
                Err(e)=>{if let Some(row)=self.rows.get_mut(&wait.child){row.blocked=true;}return Err(e);}
            }
        }
        if let Some(exit)=self.closing.take(){
            match self.complete_exit(d,&exit){
                Ok(false)=>self.closing=Some(exit),
                Ok(true)=>{},
                Err(e)=>{d.smart_resume_child(exit.child);return Err(e);}
            }
        }
        Ok(())
    }
    pub fn tick(&mut self,d:&mut Desk,enabled:bool)->Result<()>{
        self.poll(d)?;
        if self.active(){d.context.request_repaint_after(Duration::from_millis(32));return Ok(());}
        let key=d.projects.current.key;
        self.rows.retain(|&k,_|k==key||d.projects.tabs.iter().any(|t|t.file.key==k));
        if !enabled{return Ok(());}
        let Some(row)=self.rows.get_mut(&key)else{return Ok(());};
        let revision=d.editor.revision();
        if row.seen!=revision{row.idle=d.now;row.seen=revision;row.blocked=false;row.retry_at=None;}
        if row.blocked||d.gallery.open||!d.editor.unsaved()||in_flight(d){return Ok(());}
        let delay=(d.projects.delay_ms as f64*0.001).clamp(0.55,4.);
        let wait=row.retry_at.unwrap_or(row.idle+delay)-d.now;
        if wait>0.{d.context.request_repaint_after(Duration::from_secs_f64(wait.min(4.)));return Ok(());}
        row.blocked=true;
        match self.request(d,Intent::Auto){
            Err(e) if e==CAPTURE_MEMORY&&self.defer_capture(d,key,revision)=>Ok(()),
            result=>result,
        }
    }
}

#[cfg(test)]
mod budget_tests{
    use super::*;
    const CAP:usize=48*MIB;
    fn paper()->Document{
        let mut d=Document::new(19,11,Depth::Sixteen).unwrap();
        d.paper=None;
        d.active_mut().pixels.row_mut(4,6,19)[0]=[107,8102,303,52791];
        d
    }
    fn chain(ctx:&Work)->Vec<Step>{
        (0..3).map(|i|{
            let mut doc=paper();
            let input=smart::Source::from_document(paper(),"原稿",CAP,ctx).unwrap();
            let layer=smart::place(&mut doc,input,smart::Fit::Actual,false,CAP,ctx).unwrap();
            Step{child:i+1,parent:i+2,layer,expected:0,name:"原稿".into(),replace_last:false,doc}
        }).collect()
    }
    #[test]
    fn rebuilding_three_parents_accounts_for_the_older_staged_revisions(){
        let ctx=Work::standalone();
        let mut first=paper();
        let mut state=0x93fa_7bd1u32;
        let raw=(0..(384<<10)).map(|_|{
            state^=state<<13;state^=state>>17;state^=state<<5;
            state as u8
        }).collect::<Vec<_>>();
        first.assets.insert("sample.bin".into(),raw.into());
        let complete=rebuild(first.clone(),chain(&ctx),CAP,&ctx).unwrap();
        let inputs=std::iter::once(&first).chain(complete.iter().map(|s|&s.doc));
        let mut tight=0;
        for (doc,step) in inputs.clone().zip(&complete){
            let item=smart::info(&step.doc,step.layer).unwrap();
            let bytes=step.doc.assets[&item.key()].len();
            assert!(bytes>320<<10);
            tight=tight.max(mousedraw_mds::embedded_reservation(doc)+2*bytes+(64<<10));
        }
        // This is a real admission boundary, not a too-small-single-file
        // check. Each parent fits if the earlier outputs have been dropped.
        for (input,mut step) in inputs.zip(chain(&ctx)){
            let source=smart::Source::from_document(input.clone(),"原稿",tight,&ctx).unwrap();
            smart::replace(&mut step.doc,step.layer,source,None,false,tight,&ctx).unwrap();
        }
        assert!(rebuild(first.clone(),chain(&ctx),tight,&ctx).is_err());
        assert_eq!(first.active_layer().pixels.pixel(4,6),[107,8102,303,52791]);
    }
}
