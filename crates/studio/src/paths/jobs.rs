use super::*;

pub(super) struct Stamp{key:u64,revision:u64,active:u64,edit_mask:bool,selection:Option<SelectionToken>}
impl Stamp{
    pub fn capture(d:&Desk)->Self{
        let doc=d.editor.doc();
        Self{key:d.projects.current.key,revision:d.editor.revision(),active:doc.active,edit_mask:doc.edit_mask,
            selection:doc.selection.as_ref().map(Selection::token)}
    }
    pub fn current(&self,d:&Desk)->bool{
        let doc=d.editor.doc();
        self.key==d.projects.current.key&&self.revision==d.editor.revision()&&self.active==doc.active&&
            self.edit_mask==doc.edit_mask&&!d.editor.drawing()&&!d.paint.busy()&&
            match (&self.selection,&doc.selection){(None,None)=>true,(Some(a),Some(b))=>a.matches(b),_=>false}
    }
}
#[derive(Clone)]
pub(super) struct Key{
    project:u64,active:u64,root:Option<Arc<str>>,row:Option<Arc<str>>,
}
fn same(a:&Option<Arc<str>>,b:Option<&Arc<str>>)->bool{
    match (a,b){(None,None)=>true,(Some(a),Some(b))=>Arc::ptr_eq(a,b),_=>false}
}
impl Key{
    fn capture(doc:&Document,key:u64)->Self{
        Self{project:key,active:doc.active,root:doc.metadata.get(path::ROOT).cloned(),
            row:doc.active_layer().metadata.get(path::ROW).cloned()}
    }
    pub(super) fn current(&self,d:&Desk)->bool{
        let doc=d.editor.doc();
        self.project==d.projects.current.key&&self.active==doc.active&&same(&self.root,doc.metadata.get(path::ROOT))
            &&same(&self.row,doc.active_layer().metadata.get(path::ROW))
    }
    fn bytes(&self)->usize{self.root.as_ref().map_or(0,|v|v.len())+self.row.as_ref().map_or(0,|v|v.len())}
}
pub(super) struct Index{
    pub key:Key,pub work:Option<Vector>,pub named:Book,pub shape:Option<Vector>,pub mask:Option<Mask>,
}
impl Index{
    fn load(doc:&Document,key:Key)->Result<Self,String>{
        let active=doc.active_layer();
        Ok(Self{key,work:path::work_path(doc)?,named:path::book(doc)?,
            shape:path::layer_vector(active)?,mask:path::layer_mask(active)?})
    }
    pub(super) fn find(&self,target:&Target)->Option<&Vector>{
        match target{
            Target::Work=>self.work.as_ref(),
            Target::Layer(id) if self.key.active==*id=>self.shape.as_ref(),
            Target::Mask(id) if self.key.active==*id=>self.mask.as_ref().map(|m|&m.vector),
            Target::Named(id)=>self.named.items.iter().find(|p|&p.id==id).map(|p|&p.vector),
            _=>None,
        }
    }
}
pub(super) struct Load{key:Key,ticket:Ticket<Index>}
pub(super) struct Job{
    pub label:&'static str,stamp:Stamp,ticket:Ticket<(Document,Option<Target>)>,
    pen:bool,
}
impl Desk{
    fn install_index(&mut self,index:Index){
        self.paths.rendering=Default::default();
        if let Target::Layer(id)|Target::Mask(id)=self.paths.current&&id!=self.editor.doc().active{
            self.paths.focus(Target::Layer(self.editor.doc().active));
        }
        if index.find(&self.paths.current).is_none()&&!self.paths.editing(){
            if matches!(self.input.extra,Some(285|293|294))&&index.shape.is_some(){
                self.paths.focus(Target::Layer(self.editor.doc().active));
            }else if index.work.is_some(){self.paths.focus(Target::Work);}
            else if index.shape.is_some(){self.paths.focus(Target::Layer(self.editor.doc().active));}
            else if let Some(p)=index.named.items.first(){self.paths.focus(Target::Named(p.id.clone()));}
            else if index.mask.is_some(){self.paths.focus(Target::Mask(self.editor.doc().active));}
        }
        self.paths.index=Some(index);self.paths.error=None;
    }
    pub(super) fn read_paths_if_needed(&mut self){
        let p=&self.paths;
        if !(p.visible||p.panel||self.dock_paths_selected()||p.modal()||p.editing()||self.input.extra.is_some_and(Self::paths_tool)){
            self.paths.reading=None;
            if self.low_memory(){self.paths.index=None;self.paths.rendering=Default::default();}
            return;
        }
        if p.index.as_ref().is_some_and(|v|v.key.current(self))||p.error.as_ref().is_some_and(|(key,_)|key.current(self)){return;}
        if let Some(load)=&self.paths.reading{
            if load.key.current(self){
                if let Some(result)=self.paths.reading.as_mut().and_then(|v|v.ticket.try_take()){
                    let pending=self.paths.reading.take().unwrap();
                    match result{Ok(index)=>self.install_index(index),Err(e)=>self.paths.error=Some((pending.key,e))}
                }
                return;
            }
            self.paths.reading=None;
        }
        self.paths.index=None;self.paths.rendering=Default::default();
        let doc=self.editor.doc();
        let key=Key::capture(doc,self.projects.current.key);
        if key.bytes()==0{
            self.install_index(Index{key,work:None,named:Book::default(),shape:None,mask:None});return;
        }
        let snapshot=doc.clone();
        let copy=key.clone();
        let cost=(key.bytes()*10).max(2*MIB);
        let task=self.resources.queue().and_then(|q|q.submit(Priority::Interactive,cost,move|ctx|{
            ctx.checkpoint()?;Index::load(&snapshot,copy)
        }));
        match task{
            Ok(ticket)=>self.paths.reading=Some(Load{key,ticket}),
            Err(e)=>self.paths.error=Some((key,e)),
        }
    }
    pub(super) fn path_job(&mut self,label:&'static str,
        task:impl FnOnce(&mut Document,Work<'_>)->Result<Option<Target>,String>+Send+'static){
        if self.paths.busy()||self.selections.busy()||self.paint.busy()||self.editor.drawing(){
            self.message="上一项绘画或路径操作尚未完成".into();return;
        }
        let mut doc=self.editor.doc().clone();
        let max=if self.low_memory(){64}else if self.android{224}else{640};
        let budget=(self.resources.limits.bytes()/2).min(max*MIB);
        let stamp=Stamp::capture(self);
        let request=self.resources.queue().and_then(|q|q.submit(Priority::Interactive,budget,move|ctx|{
            ctx.checkpoint()?;
            let focus=task(&mut doc,Work::new(ctx,budget))?;
            ctx.checkpoint()?;
            doc.check_tree()?;
            Ok((doc,focus))
        }));
        match request{
            Ok(ticket)=>{
                self.message.clear();self.paths.failed=None;
                self.paths.job=Some(Job{label,stamp,ticket,pen:self.paths.draft.is_some()});
            }
            Err(e)=>self.message=e,
        }
    }
    pub(super) fn poll_path_job(&mut self){
        let Some(done)=self.paths.job.as_mut().and_then(|j|j.ticket.try_take())else{return;};
        let job=self.paths.job.take().unwrap();
        let applied=done.and_then(|(next,focus)|{
            if !job.stamp.current(self){return Err("画布已变化，未应用路径运算".into());}
            let old=self.editor.doc().selection.clone();
            let selection_changed=old.as_ref().is_some_and(|v|next.selection.as_ref().is_none_or(|s|!s.same(v)));
            self.editor.edit(job.label,|doc|{*doc=next;Ok(())})?;
            if selection_changed{self.shell.last_selection=old;}
            if job.pen{self.paths.draft=None;}
            if let Some(target)=focus{self.paths.focus(target);}
            self.paths.rendering=Default::default();
            Ok(())
        });
        if let Err(e)=applied{self.paths.failed=Some(e.clone());self.message=e;}
        self.context.request_repaint();
    }
}
