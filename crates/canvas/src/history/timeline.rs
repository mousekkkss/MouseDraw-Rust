//! Labels and invalidation describe transitions. Documents, including the
//! identifiers of parked documents, must stay with the revision they contain.
use super::*;
const STALE:&str="该历史状态已被替换或移除";
const IN_PROGRESS:&str="请先完成当前笔迹";

#[derive(Debug,Clone,Copy)]
pub struct HistoryPoint<'a>{
    pub revision:u64,
    pub label:&'a str,
    pub parked:bool,
}
pub enum HistoryValue{
    Live(Document),
    Cold(HistoryId),
}
impl Editor{
    pub fn set_nonlinear_history(&mut self,enabled:bool){self.nonlinear=enabled;}
    pub fn history_len(&self)->usize{1+self.undo.len()+self.redo.len()}
    pub fn history_cursor(&self)->usize{self.undo.len()}
    fn point_entry(&self,index:usize)->Option<&Entry>{
        if index<self.undo.len(){self.undo.get(index)}
        else if index>self.undo.len(){self.redo.get(self.history_len().checked_sub(index+1)?)}
        else{None}
    }
    /// Indexed access avoids allocating a string per row to show a few
    /// visible lines in a long virtualized list.
    pub fn history_point(&self,index:usize)->Option<HistoryPoint<'_>>{
        if index>=self.history_len(){return None;}
        let label:&str=if index==0{self.first_label.as_ref()}
            else if index<=self.undo.len(){&self.undo[index-1].label}
            else{&self.redo[self.history_len()-index-1].label};
        let entry=self.point_entry(index);
        Some(HistoryPoint{revision:entry.map_or(self.state,|e|e.state),label,
            parked:entry.is_some_and(|e|e.doc.is_none())})
    }
    pub fn history_index(&self,revision:u64)->Option<usize>{
        if self.state==revision{return Some(self.undo.len());}
        self.undo.iter().position(|e|e.state==revision).or_else(||
            self.redo.iter().position(|e|e.state==revision).map(|i|self.history_len()-i-1))
    }
    pub fn history_value(&self,revision:u64)->Option<HistoryValue>{
        if self.state==revision{return Some(HistoryValue::Live(self.snapshot().1));}
        let node=self.point_entry(self.history_index(revision)?)?;
        Some(match &node.doc{
            Some(doc)=>HistoryValue::Live(doc.document()),
            None=>HistoryValue::Cold(node.key)
        })
    }
    fn recompute_cost(&mut self){
        self.used=self.undo.iter().chain(&self.redo).filter(|e|e.doc.is_some())
            .fold(0usize,|sum,entry|sum.saturating_add(entry.cost));
    }
    /// Switch directly. Only the destination needs to be thawed. All crossed
    /// parked entries keep their exact identifiers for the existing spool.
    pub fn jump_history(&mut self,revision:u64,loaded:Option<(HistoryId,Document)>)->Result<(),String>{
        if self.drawing(){return Err(IN_PROGRESS.into());}
        if revision==self.state{return Ok(());}
        let index=self.history_index(revision).ok_or(STALE)?;
        let (from,to)=if index<self.undo.len(){(&mut self.undo,&mut self.redo)}else{(&mut self.redo,&mut self.undo)};
        let dest=from.iter_mut().find(|e|e.state==revision).ok_or(STALE)?;
        let restoring = dest.doc.is_none();
        let replacement=if let Some(doc)=dest.doc.take(){doc.into_document()}else{
            let (key,doc)=loaded.ok_or("该状态需要先从本机暂存区读取")?;
            if dest.key!=key{return Err(STALE.into());}
            doc.validate()?;
            doc
        };
        self.plane_base=Default::default();
        let old=Resident::full(std::mem::replace(&mut self.doc,replacement));
        let mut carry=Entry{key:HistoryId::fresh(),doc:Some(old),state:self.state,
            change:Change::All,cost:0,label:"".into()};
        while let Some(mut entry)=from.pop_back(){
            carry.label=std::mem::take(&mut entry.label);
            carry.change=std::mem::take(&mut entry.change);
            carry.cost=entry.cost;
            to.push_back(carry);
            if entry.state==revision{break;}
            carry=entry;
        }
        self.state=revision;
        self.change=Change::All;
        self.recompute_cost();
        if restoring { self.account_restored_entry(); }
        self.trim();
        Ok(())
    }
    /// Called on the state immediately preceding the one being deleted.
    /// Nonlinear history bridges the deleted transition to its successor.
    pub fn remove_next_history(&mut self,revision:u64)->Result<(),String>{
        if self.drawing(){return Err(IN_PROGRESS.into());}
        if self.redo.back().is_none_or(|e|e.state!=revision){return Err(STALE.into());}
        let discarded=self.redo.pop_back().ok_or(STALE)?;
        if self.nonlinear{
            if let Some(step)=self.redo.back_mut(){
                step.change=Change::All;
                step.cost=step.cost.saturating_add(discarded.cost);
            }
        }else{self.redo.clear();}
        self.recompute_cost();
        self.trim();
        Ok(())
    }
    pub fn clear_history(&mut self)->Result<(),String>{
        if self.drawing(){return Err(IN_PROGRESS.into());}
        self.undo.clear();self.redo.clear();self.used=0;
        self.first_label="清除记录时的状态".into();
        Ok(())
    }
    /// With nonlinear history enabled, append new work after the old future
    /// instead of erasing it. The previous branch tip can be a cold entry.
    pub(super) fn branch_commit(&mut self,doc:Resident,cost:usize,label:std::borrow::Cow<'static,str>){
        let mut carry=Entry{key:HistoryId::fresh(),doc:Some(doc),state:self.state,
            change:Change::All,cost:0,label:"".into()};
        let mut boundary=cost;
        while let Some(mut future)=self.redo.pop_back(){
            boundary=boundary.saturating_add(future.cost);
            carry.label=std::mem::take(&mut future.label);
            carry.change=std::mem::take(&mut future.change);
            carry.cost=future.cost;
            self.undo.push_back(carry);
            carry=future;
        }
        carry.label=label;carry.change=Change::All;
        carry.cost=boundary.min(self.budget);
        self.undo.push_back(carry);
        self.recompute_cost();
        self.trim();
        self.sequence+=1;self.state=self.sequence;
    }
}

#[cfg(test)]
mod tests{
    use super::*;
    fn states()->Editor{
        let mut e=Editor::new(Document::new(3,3,Depth::Sixteen).unwrap());
        for i in 1u16..=5{
            e.edit(&i.to_string(),|d|{
                d.active_mut().pixels.row_mut(1,1,3)[0]=[i,2,3,65535];Ok(())
            }).unwrap();
        }
        e
    }
    fn at(e:&Editor)->u16{e.doc().current_plane().pixel(1,1)[0]}
    #[test]
    fn local_plane_commit_preserves_unlisted_pages_mask_defaults_and_archived_borders(){
        let mut d=Document::new(260,5,Depth::Sixteen).unwrap();
        d.active_mut().pixels.row_mut(1,1,260)[0]=[2;4];
        d.active_mut().metadata.insert("mousedraw.crop.pixels".into(),"1".into());
        let mut e=Editor::new(d);
        e.take_change();
        let mut pixels=Tiles::default();
        pixels.row_mut(128,1,260)[0]=[52;4];
        let changed=BTreeSet::from([[1,0]]);
        assert!(e.edit_plane("越界",pixels.clone(),BTreeSet::from([[3,0]])).is_err());
        assert!(!e.can_undo());
        e.edit_plane("修复",pixels.clone(),changed.clone()).unwrap();
        assert!(matches!(e.take_change(),Change::Tiles(keys) if keys==changed));
        assert_eq!(e.doc().current_plane().pixel(1,1),[2;4]);
        assert_eq!(e.doc().current_plane().pixel(128,1),[52;4]);
        assert!(e.doc().active_layer().metadata.contains_key("mousedraw.crop.pixels"));
        assert_eq!(e.history_bytes(),tiles::BYTES);
        assert!(e.undo());
        assert_eq!(e.doc().current_plane().pixel(128,1),[0;4]);
        e.doc.active_mut().lock_pixels=true;
        assert!(e.edit_plane("像素",pixels.clone(),changed.clone()).is_err());
        e.doc.active_mut().mask=Some(Tiles::default());e.doc.edit_mask=true;
        e.doc.active_mut().mask_default=65535;
        e.edit_plane("蒙版",pixels,changed).unwrap();
        assert_eq!(e.doc().current_plane().pixel(128,1)[3],52);
        assert_eq!(e.doc().active_layer().mask_default,65535);
        assert_eq!(e.doc().active_layer().pixels.pixel(128,1),[0;4]);
        assert!(e.undo());
        assert!(e.doc().edit_mask && e.doc().active_layer().lock_pixels);
        assert_eq!(e.doc().active_layer().mask_default,65535);
        assert!(e.doc().current_plane().is_empty());
        assert!(e.redo());
        assert_eq!(e.doc().current_plane().pixel(128,1)[3],52);
    }
    #[test]
    fn jump_crosses_cold_entries_and_preserves_their_durable_identity(){
        let mut e=states();
        let a=e.undo[1].key;
        let b=e.undo[3].key;
        let stored=e.undo[1].doc.as_ref().unwrap().document();
        assert!(e.park(a)&&e.park(b));
        assert!(e.jump_history(1,None).is_err());
        assert!(e.jump_history(1,Some((b,stored.clone()))).is_err());
        assert_eq!(at(&e),5);
        assert_eq!(e.history_cursor(),5);
        e.jump_history(1,Some((a,stored))).unwrap();
        assert_eq!(at(&e),1);
        assert_eq!(e.history_cursor(),1);
        assert_eq!(e.history_len(),6);
        assert!(matches!(e.history_value(3),Some(HistoryValue::Cold(key)) if key==b));
        for i in 1..=5{
            let p=e.history_point(i).unwrap();
            assert_eq!(p.revision,i as u64);
            assert_eq!(p.label,i.to_string());
            assert_eq!(p.parked,i==3);
        }
        e.jump_history(5,None).unwrap();
        assert_eq!(at(&e),5);
        assert!(e.undo());
        assert_eq!(at(&e),4);
        assert_eq!(e.waiting_for(false),Some(b));
        e.jump_history(0,None).unwrap();
        assert_eq!(at(&e),0);
        assert!(e.redo());assert_eq!(at(&e),1);
    }
    #[test]
    fn nonlinear_appends_after_future_and_deleting_one_state_keeps_the_next(){
        let mut e=states();
        e.set_nonlinear_history(true);
        e.jump_history(2,None).unwrap();
        e.edit("分支",|d|{d.active_mut().pixels.row_mut(1,1,3)[0]=[19;4];Ok(())}).unwrap();
        assert_eq!(e.history_len(),7);
        assert!(e.undo());assert_eq!(at(&e),5);
        e.jump_history(2,None).unwrap();
        e.remove_next_history(3).unwrap();
        assert!(e.history_value(3).is_none());
        assert_eq!(e.history_len(),6);
        assert!(e.redo());assert_eq!(at(&e),4);
        assert_eq!(e.history_point(3).unwrap().label,"4");
        e.jump_history(6,None).unwrap();assert_eq!(at(&e),19);
        e.clear_history().unwrap();
        assert_eq!(e.history_bytes(),0);assert_eq!(e.history_len(),1);
        assert_eq!(at(&e),19);assert!(e.unsaved());
    }
    #[test]
    fn linear_deletion_never_keeps_future_or_changes_the_saved_identity(){
        let mut e=states();
        e.saved_revision(2);
        e.jump_history(2,None).unwrap();
        e.remove_next_history(3).unwrap();
        assert!(!e.can_redo()&&!e.unsaved());
        assert_eq!(e.history_len(),3);
        e.set_history_limit(usize::MAX,1);
        assert_eq!(e.history_point(0).unwrap().label,"1");
        assert!(e.undo());assert!(e.unsaved());
    }
}
