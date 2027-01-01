//! The independent refinement board lives in a separate section of the MDS
//! project. Only edits to a board or to drawing boxes make this draft dirty.
use super::*;
use mousedraw_refine::{Anchor,Patch};

pub(super) struct Book{
    pub key:u64,
    pub project:Project,
    pub params:Params,
    pub board_params:Params,
    pub selected:[usize;2],
    pub serial:u64,
    pub saved:u64,
    pub due:f64,
    pub view:Option<View>,
    pub warning:String,
    pub failure:String,
    pub source_epoch:u64,
    pub moving:bool,
    anchor:Anchor,
    saving:Option<(u64,Ticket<Patch>)>,
    past:VecDeque<Checkpoint>,
    future:Vec<Checkpoint>,
    group:Option<(u64,f64)>,
    last_revision:u64,
}
struct Checkpoint{
    board:Option<Board>,boxes:Vec<Frame>,params:Params,selected:[usize;2],
}
pub(super) fn read(d:&Desk)->Result<Ticket<Book>>{
    let key=d.projects.current.key;
    let (revision,doc)=d.editor.snapshot();
    let max=work_limit(d);
    d.resources.queue()?.submit(Priority::Interactive,max,move|ctx|{
        let project=Project::read_with_limit(&doc,max,ctx)?;
        Ok(Book::new(key,revision,&doc,project))
    })
}
impl Book{
    pub fn new(key:u64,revision:u64,doc:&Document,project:Project)->Self{
        let mut params=Params::default();
        params.set_fit(doc.dimensions());
        let board=project.board.as_ref();
        let mut board_params=board.and_then(|b|Params::from_value(&b.settings).ok()).unwrap_or_else(||params.clone());
        board_params.mode=Mode::Refine;
        let view=board.map(|b|View::new(b.size));
        let warning=project.warnings.join(" · ");
        Self{key,project,params,board_params,view,warning,anchor:Anchor::capture(doc),
            selected:[0;2],serial:0,saved:0,due:0.,last_revision:revision,source_epoch:1,group:None,
            failure:String::new(),saving:None,past:VecDeque::new(),future:vec![],moving:false}
    }
    pub fn front(&self,d:&Desk)->bool{self.key==d.projects.current.key}
    pub fn clean(&self)->bool{self.saved==self.serial&&self.saving.is_none()}
    pub fn saving(&self)->bool{self.saving.is_some()}
    pub fn matches(&self,d:&Desk)->bool{self.front(d)&&self.anchor.matches(d.editor.doc())}
    pub fn local(&self,full:bool)->&Params{if full{&self.board_params}else{&self.params}}
    pub fn mutable(&mut self,full:bool)->&mut Params{if full{&mut self.board_params}else{&mut self.params}}
    pub fn frames(&self,full:bool)->&[Frame]{
        if full{self.project.board.as_ref().map_or(&[],|b|b.boxes.as_slice())}else{&self.project.boxes}
    }
    pub fn frame_list(&mut self,full:bool)->Option<&mut Vec<Frame>>{
        if full{self.project.board.as_mut().map(|b|&mut b.boxes)}else{Some(&mut self.project.boxes)}
    }
    pub fn frame(&self,full:bool)->Option<&Frame>{self.frames(full).get(self.selected[full as usize])}
    pub fn frame_mut(&mut self,full:bool)->Option<&mut Frame>{
        let i=self.selected[full as usize];
        self.frame_list(full)?.get_mut(i)
    }
    pub fn size(&self,d:&Desk,full:bool)->[u32;2]{
        if full&&let Some(b)=&self.project.board{return b.size;}
        d.editor.doc().dimensions()
    }
    pub fn board(&self)->Result<&Board>{self.project.board.as_ref().ok_or_else(||"请先选择底图".into())}
    pub fn board_mut(&mut self)->Result<&mut Board>{self.project.board.as_mut().ok_or_else(||"请先选择底图".into())}
    pub fn select(&mut self,full:bool,at:usize){
        self.selected[full as usize]=at.min(self.frames(full).len().saturating_sub(1));
        self.group=None;
    }
    pub fn add(&mut self,full:bool,items:Vec<Frame>,now:f64)->Result<()>{
        let at=self.frames(full).len();
        if items.is_empty()||at.saturating_add(items.len())>mousedraw_refine::MAX_BOXES{return Err("精修框总数不能超过 128".into());}
        self.remember();
        self.frame_list(full).ok_or("请先选择底图")?.extend(items);
        self.select(full,at);self.touch(now);Ok(())
    }
    pub fn set_board(&mut self,b:Board,now:f64){
        self.remember();
        self.view=Some(View::new(b.size));
        self.board_params=Params::from_value(&b.settings).unwrap_or_else(|_|self.params.clone());
        self.board_params.mode=Mode::Refine;
        self.selected[1]=0;
        self.project.board=Some(b);
        self.touch(now);self.invalidate();
    }
    pub fn touch(&mut self,now:f64){
        self.serial=self.serial.wrapping_add(1);self.due=now+0.36;
        self.failure.clear();
    }
    pub fn invalidate(&mut self){self.source_epoch=self.source_epoch.wrapping_add(1);}
    fn checkpoint(&self)->Checkpoint{
        Checkpoint{board:self.project.board.clone(),boxes:self.project.boxes.clone(),
            params:self.board_params.clone(),selected:self.selected}
    }
    pub fn remember(&mut self){
        self.group=None;
        self.future.clear();
        if self.past.len()>=32{self.past.pop_front();}
        self.past.push_back(self.checkpoint());
        self.trim();
    }
    pub fn remember_batch(&mut self,key:u64,now:f64){
        if !self.group.is_some_and(|(k,t)|k==key&&now-t<0.6){self.remember();}
        self.group=Some((key,now));
    }
    pub fn trim(&mut self){
        // Count retained byte arrays once. UI changes share candidate data.
        let mut seen=std::collections::BTreeSet::new();
        let mut bytes=0usize;
        for (i,v) in self.past.iter().rev().enumerate(){
            if let Some(board)=&v.board{
                let mut add=|b:&Bytes|{
                    if seen.insert(b.as_ptr()as usize){bytes=bytes.saturating_add(b.len());}
                };
                if let Some(src)=&board.source{add(src);}
                if let Some(m)=&board.matte{add(m);}
                for f in &board.boxes{
                    for c in &f.candidates{add(&c.data);}
                    for m in [&f.mask,&f.display_mask,&f.lock_area,&f.lock_image].into_iter().flatten(){add(&m.data);}
                    if let Some(link)=&f.link{add(&link.data);}
                }
            }
            if bytes>256*MIB{
                self.past.drain(..self.past.len().saturating_sub(i.max(1)));
                break;
            }
        }
    }
    // Saving the current board does not persist the local undo or redo
    // stacks. A pressure event can only discard a fully reloadable book.
    pub fn can_release(&self)->bool{
        self.clean() && !self.moving && self.past.is_empty() && self.future.is_empty()
    }
    pub fn can_step(&self,redo:bool)->bool{if redo{!self.future.is_empty()}else{!self.past.is_empty()}}
    pub fn step(&mut self,redo:bool,now:f64){
        if self.moving{return;}
        let Some(v)=(if redo{self.future.pop()}else{self.past.pop_back()})else{return;};
        let prev=self.checkpoint();
        if redo{self.past.push_back(prev);}else{self.future.push(prev);}
        if self.project.board.as_ref().map(|b|b.size)!=v.board.as_ref().map(|b|b.size){
            self.view=v.board.as_ref().map(|b|View::new(b.size));
        }
        self.project.board=v.board;self.project.boxes=v.boxes;
        self.board_params=v.params;self.selected=v.selected;
        self.group=None;self.touch(now);self.invalidate();
    }
    pub fn merge_settings(&mut self)->Result<()>{
        if let Some(b)=&mut self.project.board{
            let values=self.board_params.value()?;
            let settings=b.settings.as_object_mut().ok_or("工程内设置信息损坏")?;
            settings.extend(values.as_object().unwrap().clone());
            if self.board_params.rat.is_none(){settings.remove("rat");}
        }
        Ok(())
    }
    pub fn save(&mut self,d:&Desk)->Result<()>{
        if self.clean()||self.moving||self.saving.is_some(){return Ok(());}
        if !self.matches(d){return Err(CHANGED.into());}
        if d.editor.drawing()||d.paint.busy(){return Ok(());}
        self.merge_settings()?;
        let before=self.anchor.clone();
        let project=self.project.clone();
        let doc=d.editor.doc().clone();
        let budget=work_limit(d);
        let task=d.resources.queue()?.submit(Priority::Background,budget,move|ctx|
            Patch::prepare(before,project,doc,budget,ctx))?;
        self.saving=Some((self.serial,task));
        Ok(())
    }
    /// Return false if this clean session needs to be reloaded after a
    /// project undo. Never apply a stale whole-document snapshot.
    pub fn tick(&mut self,d:&mut Desk,force:bool)->Result<bool>{
        if !self.front(d){return Ok(true);}
        if d.editor.drawing()||d.paint.busy()||d.input.contact.is_some(){return Ok(true);}
        if self.last_revision!=d.editor.revision(){
            if !self.anchor.matches(d.editor.doc()){
                if self.clean(){return Ok(false);}
                self.saving=None;return Err(CHANGED.into());
            }
            self.last_revision=d.editor.revision();
        }
        if let Some((_,task))=&mut self.saving&&let Some(r)=task.try_take(){
            let (serial,_)=self.saving.take().unwrap();
            let patch=r?;
            d.editor.edit("精修工作台",|doc|patch.install(doc))?;
            self.anchor=patch.finish(&mut self.project);
            self.last_revision=d.editor.revision();
            self.saved=serial;
        }
        if !self.clean()&&self.failure.is_empty()&&self.saving.is_none()&&!self.moving{
            if force||d.now>=self.due{self.save(d)?;}
            else{d.context.request_repaint_after(Duration::from_secs_f64((self.due-d.now).min(1.)));}
        }
        Ok(true)
    }
}
