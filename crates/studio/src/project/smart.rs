//! An embedded object uses the normal recovery journal and undo bank.
//! Its authoritative save target is the containing document, not a new
//! gallery project. The editor becomes clean only after the outer commit.
use super::*;

impl Desk{
    pub(crate) fn detach_smart_child(&mut self){
        self.projects.current.io.retire_child=None;
        self.projects.current.io.embedded=false;
        self.editor.mark_dirty();
        self.save_smart_parent(self.projects.current.key);
        self.message="已将内部原稿保留为独立工程".into();
    }
    pub(crate) fn open_smart_child(&mut self,doc:Document,title:String){
        self.keep_current();
        let mut file=Project::blank(&self.projects.root,&self.projects.store);
        file.title=safe_name(&title);
        file.io.embedded=true;
        self.activate_editor(file,Editor::new(doc),Default::default(),None);
        self.message="正在编辑智能对象 · 应用时更新上一级及联动副本".into();
    }
    pub(crate) fn close_smart_child(&mut self,parent:u64)->bool{
        if !self.projects.current.io.embedded||self.projects.current.io.busy()
            ||!self.projects.tabs.iter().any(|t|t.file.key==parent&&t.resident()){return false;}
        self.remove_active();
        self.choose_tab(parent);
        self.context.request_repaint();
        true
    }
    pub(crate) fn save_smart_parent(&mut self,key:u64){
        if !self.data.is_absolute(){return;}
        if let Some(file)=std::iter::once(&mut self.projects.current)
            .chain(self.projects.tabs.iter_mut().map(|t|&mut t.file)).find(|f|f.key==key){
            file.io.request(Destination::Library);
            self.context.request_repaint();
        }
    }
    pub(crate) fn smart_saved(&mut self,key:u64,revision:u64)->Result<bool,String>{
        let file=std::iter::once(&self.projects.current).chain(self.projects.tabs.iter().map(|t|&t.file))
            .find(|f|f.key==key).ok_or("原工程标签已关闭，内部草稿仍在当前窗口")?;
        if let Some(e)=&file.io.failed{return Err(e.clone());}
        if !self.data.is_absolute(){return Ok(true);}
        if file.io.writing(){return Ok(false);}
        let committed=file.base.as_ref().is_some_and(|v|v.revision==revision);
        let editor=self.project_editor(key).ok_or("主工程暂时不可用，原稿恢复记录仍保留")?;
        if committed&&(editor.revision()!=revision||!editor.committed_unsaved()){return Ok(true);}
        Err("等待保存时主工程已经变化，原稿恢复记录仍保留".into())
    }
    pub(crate) fn smart_cleanup(&mut self,key:u64,state:u64)->bool{
        let Some(editor)=self.project_editor(key)else{return false;};
        if editor.revision()!=state||editor.drawing(){return false;}
        editor.saved_revision(state);
        true
    }
    pub(crate) fn smart_retire_child(&mut self,revision:u64)->Result<(),String>{
        let file=&mut self.projects.current;
        if !file.io.embedded||file.io.discard.is_some()||self.projects.activate.is_some(){
            return Err("正在切换或关闭工程，未放弃内部原稿".into());
        }
        file.io.retire_child=Some(revision);
        self.context.request_repaint();
        Ok(())
    }
    pub(crate) fn smart_retired(&self,revision:u64)->Result<bool,String>{
        let io=&self.projects.current.io;
        if !io.embedded||io.discard.is_some()||io.retire_child!=Some(revision)||self.projects.activate.is_some(){
            return Err("内部原稿已变化或正在切换标签，请重新确认关闭".into());
        }
        if let Some(error)=io.child_retirement_error(){return Err(error.to_owned());}
        Ok(!io.busy())
    }
    pub(crate) fn smart_resume_child(&mut self,key:u64){
        if let Some(file)=std::iter::once(&mut self.projects.current)
            .chain(self.projects.tabs.iter_mut().map(|t|&mut t.file)).find(|f|f.key==key){
            file.io.retire_child=None;
        }
        // Even if retirement completed concurrently, the dirty child will
        // be checkpointed again by its normal active or inactive tab tick.
        self.context.request_repaint();
    }
}
