//! Multi-close only sequences the existing single-project close transaction.
//! Never treat "close all projects" as a request to exit MouseDraw.
use super::*;

#[derive(Default,PartialEq,Eq)]
enum Step {
    #[default]
    Ready,
    Activating,
    Prompted,
}
pub(super) struct Batch {
    keys:VecDeque<u64>,
    step:Step,
    keep:Option<u64>,
}
impl Desk {
    pub(super) fn close_projects(&mut self,mut keys:Vec<u64>){
        if self.tab_interaction_locked(){return;}
        let p=&self.projects;
        let active=p.current.key;
        let allowed:BTreeSet<_>=p.tabs.iter().map(|t|t.file.key).chain([active]).collect();
        let mut seen=BTreeSet::new();
        keys.retain(|id|allowed.contains(id) && seen.insert(*id));
        if keys.is_empty(){
            self.message="没有其他打开的工程".into();
            return;
        }
        // Ask the collaboration participant first, before any other project
        // is removed. Never infer permission from the absence of local edits.
        let shared=self.lan.key();
        keys.sort_by_key(|k|(Some(*k)!=shared,*k==active));
        let keep=(!keys.contains(&active)).then_some(active);
        self.projects.tabs_ui.close=Some(Batch{keys:keys.into(),step:Step::Ready,keep});
        self.context.request_repaint();
    }

    pub(super) fn tick_tab_closures(&mut self){
        let Some(mut batch)=self.projects.tabs_ui.close.take() else{return;};
        let p=&self.projects;
        // An explicit application exit or a newly opened file supersedes the
        // queue. A newer project can never be included in this operation.
        if p.closing==Some(Closing::All) || p.leaving==Some(Closing::All)
            || self.requests.iter().any(|r|matches!(r,Request::Exit))
            || p.opening.is_some() || p.ready.is_some() || p.new_dialog.is_some() {
            return;
        }
        let current=p.current.key;
        let present=|key:u64|key==current || p.tabs.iter().any(|tab|tab.file.key==key);
        while batch.keys.front().is_some_and(|key|!present(*key)){
            batch.keys.pop_front();
            batch.step=Step::Ready;
        }
        let Some(&id)=batch.keys.front() else{
            if let Some(keep)=batch.keep.filter(|&k|k!=current && present(k)) { self.choose_tab(keep); }
            return;
        };
        if self.close || self.lan.open || p.closing.is_some() || p.leaving.is_some() {
            self.projects.tabs_ui.close=Some(batch);
            return;
        }
        if batch.step==Step::Prompted {
            // The original key still exists and neither confirmation is
            // pending. The user cancelled, or a save could not complete.
            return;
        }
        if self.input.contact.is_some() || self.editor.drawing() || self.paint.busy() {
            self.projects.tabs_ui.close=Some(batch);
            return;
        }
        if let Some(request)=p.activate {
            if request!=id && !p.blank {return;}
            if request!=id {self.choose_tab(id);}
            batch.step=Step::Activating;
        }else if current!=id {
            if batch.step==Step::Activating {
                // Hydration failed or the activation was interrupted. Keep
                // the archived document and leave the error visible.
                return;
            }
            self.choose_tab(id);
            batch.step=Step::Activating;
        }else{
            batch.step=Step::Prompted;
            // This is the sole close path. It checks LAN acknowledgements,
            // delegates save/discard/cancel, waits for the MDS writer and
            // removes only the project that is current at confirmation.
            self.prompt_close(false);
            self.context.request_repaint();
        }
        self.projects.tabs_ui.close=Some(batch);
    }
}
