use super::*;

struct Entry{model:Liquify,bytes:usize}
#[derive(Default)]
pub(super) struct History{
    past:VecDeque<Entry>,future:Vec<Entry>,bytes:usize,
}
impl History{
    pub(super) fn push(&mut self,base:Liquify,next:&Liquify,mobile:bool){
        let cost=match (base.grid(),next.grid()){
            (Some(a),Some(b))=>a.changed_bytes(b),
            _=>0,
        };
        if cost==0&&base.quality==next.quality&&base.edge==next.edge{return}
        self.future.clear();
        let bytes=cost+size_of::<Entry>();
        self.bytes=self.bytes.saturating_add(bytes);
        self.past.push_back(Entry{model:base,bytes});
        let limit=if mobile{24<<20}else{70<<20};
        while self.past.len()>1&&(self.bytes>limit||self.past.len()>100){
            if let Some(item)=self.past.pop_front(){self.bytes=self.bytes.saturating_sub(item.bytes)}
        }
    }
    pub(super) fn step(&mut self,model:&mut Liquify,redo:bool)->bool{
        if redo{
            let Some(mut item)=self.future.pop()else{return false};
            std::mem::swap(&mut item.model,model);
            self.bytes+=item.bytes;self.past.push_back(item);
        }else{
            let Some(mut item)=self.past.pop_back()else{return false};
            std::mem::swap(&mut item.model,model);
            self.bytes=self.bytes.saturating_sub(item.bytes);self.future.push(item);
        }
        true
    }
    pub(super) fn can(&self,redo:bool)->bool{if redo{!self.future.is_empty()}else{!self.past.is_empty()}}
}
struct Batch{begin:bool,end:bool,op:Option<Operation>}
struct Ready{model:Liquify,finish:bool,loading:bool}
#[derive(Default)]
pub(super) struct Pipeline{
    commands:VecDeque<Batch>,failed:bool,job:Option<Ticket<Ready>>,original:Option<Liquify>,
}
impl Pipeline{
    pub(super) fn commands_len(&self)->usize{self.commands.len()}
    pub(super) fn busy(&self)->bool{self.job.is_some()||!self.commands.is_empty()}
    pub(super) fn execute(&mut self,op:Operation){
        self.commands.push_back(Batch{begin:true,end:true,op:Some(op)});
    }
    pub(super) fn motion(&mut self,tool:Tool,brush:Brush,scope:Option<Mask>,sample:Motion,begin:bool,end:bool)->Result<(),String>{
        if !begin&&let Some(tail)=self.commands.back_mut()&&!tail.end
            &&let Some(Operation::Brush(t,b,events,_))=&mut tail.op&&*t==tool&&*b==brush&&events.len()<32{
            events.push(sample);tail.end=end;return Ok(())
        }
        if self.commands.len()>=512{return Err("液化输入已达到上限，本次笔迹已取消".into())}
        self.commands.push_back(Batch{begin,end,op:Some(Operation::Brush(tool,brush,vec![sample],scope))});Ok(())
    }
    pub(super) fn abort(&mut self,model:&mut Liquify)->bool{
        self.commands.clear();
        if let Some(t)=self.job.take(){t.cancel()}
        if let Some(m)=self.original.take(){*model=m;return true}
        false
    }
    /// Another, already released stroke may still own the active worker. If
    /// the new stroke has not reached it, discard only that queued tail.
    pub(super) fn abort_stroke(&mut self,model:&mut Liquify)->bool{
        if let Some(i)=self.commands.iter().rposition(|b|b.begin){
            self.commands.truncate(i);
            return false
        }
        self.abort(model)
    }
}
impl Panel{
    pub(super) fn poll(&mut self,d:&mut Desk,model:&mut Liquify)->Result<(),String>{
        self.poll_file(d,model)?;
        let Some(reply)=self.queue.job.as_mut().and_then(Ticket::try_take)else{return Ok(())};
        self.queue.job=None;
        match reply{
            Ok(v)=>{
                if v.loading{self.dirty|=self.guide.grid||self.guide.backdrop||self.guide.freeze&&v.model.grid().is_some_and(Grid::protected);}
                else if v.model.grid().zip(model.grid()).is_none_or(|(a,b)|!a.same(b)){self.dirty=true;}
                model.set_grid(v.model.resolve()?);
                if v.finish&&let Some(original)=self.queue.original.take(){self.history.push(original,model,d.android);}
                d.context.request_repaint();Ok(())
            }
            Err(e)=>{
                self.queue.failed=model.grid().is_none();
                self.dirty|=self.queue.abort(model);
                self.capture=None;
                Err(e)
            }
        }
    }
    pub(super) fn submit(&mut self,d:&Desk,model:&mut Liquify)->Result<(),String>{
        if self.queue.job.is_some()||self.transfer.busy(){return Ok(())}
        let loading=model.grid().is_none();if self.queue.failed&&loading{return Ok(())}
        let batch=if loading{Batch{begin:false,end:false,op:None}}
            else if let Some(b)=self.queue.commands.pop_front(){b}
            else{return Ok(())};
        if batch.begin{self.queue.original=Some(model.clone())}
        let size=d.editor.doc().dimensions();
        let input=model.clone();
        let budget=model.grid().map_or(54<<20,|g|g.bytes().saturating_mul(2)+(4<<20));
        let result=d.resources.queue().and_then(|pool|pool.submit(Priority::Interactive,budget,move|ctx|{
            let mut grid=input.resolve()?;
            if let Some(change)=batch.op{grid.apply(size,change,ctx)?;}
            let mut next=input;next.set_grid(grid);
            Ok(Ready{model:next,finish:batch.end,loading})
        }));
        match result{
            Ok(t)=>{self.queue.job=Some(t);Ok(())}
            Err(e)=>{self.capture=None;self.queue.failed=loading;self.dirty|=self.queue.abort(model);Err(e)}
        }
    }
    pub(super) fn undo(&mut self,model:&mut Liquify,redo:bool){
        if self.busy()||self.capture.is_some(){return}
        if self.history.step(model,redo){self.dirty=true}
    }
}
