use super::*;
use std::collections::VecDeque;

struct Frame{
    state:State,prefs:Preferences,symmetry:Symmetry,selected:usize,node:usize,
    grid:bool,scales:bool,layout:Layout,area:bool,cam:Camera,invalid:Option<String>,
}
impl Frame{
    fn capture(d:&Dialog)->Self{
        Self{state:d.state.clone(),prefs:d.prefs.clone(),symmetry:d.symmetry,selected:d.selected,node:d.node,grid:d.grid,
            scales:d.scales,layout:d.layout.clone(),area:d.selected_area,cam:d.cam.clone(),invalid:d.invalid.clone()}
    }
    fn changed(&self,d:&Dialog)->bool{
        self.prefs!=d.prefs||self.symmetry!=d.symmetry||self.grid!=d.grid||self.scales!=d.scales||
            self.layout!=d.layout||self.area!=d.selected_area||self.state!=d.state
    }
    fn restore(&self,d:&mut Dialog){
        d.state.clone_from(&self.state);d.prefs.clone_from(&self.prefs);d.symmetry=self.symmetry;
        if let Symmetry::Radial(n)=d.symmetry{d.arms=n;}
        d.selected=self.selected;d.node=self.node;d.grid=self.grid;d.scales=self.scales;
        d.base.unit=d.state.guides.unit;d.layout.clone_from(&self.layout);d.selected_area=self.area;
        d.cam.clone_from(&self.cam);d.invalid.clone_from(&self.invalid);d.error=None;
        d.handle=None;d.fixed_view=None;
    }
}
#[derive(Default)]
pub(super) struct Changes{
    past:VecDeque<Frame>,future:Vec<Frame>,current:Option<Frame>,limit:usize,
}
impl Dialog{
    pub(super) fn begin_history(&mut self){
        if self.history.current.is_some()||self.history.limit==0{return;}
        self.history.current=Some(Frame::capture(self));
    }
    pub(super) fn finish_change(&mut self){
        let Some(f)=self.history.current.as_ref()else{return;};
        if !f.changed(self){return;}
        let next=Frame::capture(self);
        let old=self.history.current.replace(next).unwrap();
        self.history.future.clear();
        if self.history.limit==0{return;}
        self.history.past.push_back(old);
        while self.history.past.len()>self.history.limit{self.history.past.pop_front();}
    }
    pub(super) fn local_history(&mut self,redo:bool)->bool{
        let next=if redo{self.history.future.pop()}else{self.history.past.pop_back()};
        let Some(frame)=next else{return false;};
        frame.restore(self);
        if let Some(old)=self.history.current.replace(frame){
            if redo{self.history.past.push_back(old);}else{self.history.future.push(old);}
        }
        true
    }
    pub(super) fn history_controls(&mut self,ui:&mut Ui,width:f32){
        if self.history.limit==0||width<258.{return;}
        let has_redo=!self.history.future.is_empty();
        let has_undo=!self.history.past.is_empty();
        ui.add_enabled_ui(has_redo,|ui|{
            if ui.button("重做").clicked(){self.local_history(true);}
        });
        ui.add_enabled_ui(has_undo,|ui|{
            if ui.button("撤销").clicked(){self.local_history(false);}
        });
    }
}
impl Changes{
    pub(super) fn limit_for(data_size:usize)->Self{
        let limit=((8*MIB)/data_size.max(1)).min(24);
        Self{limit,..Default::default()}
    }
}
