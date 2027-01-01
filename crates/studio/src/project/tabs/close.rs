//! Multi-close sequences the existing single-project close transaction.
//! Never treat "close all projects" as a request to exit MouseDraw.
use super::*;
use mousedraw_mds::Stamp;
use mousedraw_workset::{Priority, Ticket};
use std::path::PathBuf;

struct Verification {
    key: u64,
    path: PathBuf,
    stamp: Stamp,
    task: Ticket<()>,
}

#[derive(Default, PartialEq, Eq)]
enum Step {
    #[default]
    Ready,
    Activating,
    Prompted,
}
pub(super) struct Batch {
    keys: VecDeque<u64>,
    step: Step,
    keep: Option<u64>,
    exit_after: bool,
    verifying: Option<Verification>,
}
impl Desk {
    pub(in crate::project) fn stop_close_batch(&mut self) {
        self.projects.tabs_ui.close = None;
    }

    // Suspended editors are only created from committed, clean documents.
    // Check both that invariant and the saved file before dropping a spool.
    fn parked_commit(&self, id: u64) -> Option<(PathBuf, Stamp)> {
        let p = &self.projects;
        if self.lan.sharing(id) || self.interchange.smart_tab(id)
            || p.activate.is_some()
            || p.tabs_ui.visible_key() == Some(id)
            || p.picking.is_some()
            || p.current.key == id
        {
            return None;
        }
        let tab = p.tabs.iter().find(|tab| tab.file.key == id)?;
        if !matches!(&tab.body, Body::OnDisk(..))
            || tab.busy()
            || tab.dirty()
            || tab.file.io.busy()
            || tab.file.io.warning().is_some()
            || !tab.file.warning.is_empty()
        {
            return None;
        }
        Some((tab.file.path.clone()?, tab.file.base.clone()?))
    }
    pub(in crate::project) fn close_embedded_first(&mut self)->bool{
        let keys:Vec<_>=self.projects.tabs.iter().map(|t|t.file.key)
            .chain([self.projects.current.key]).filter(|&k|self.interchange.smart_child(k)).collect();
        if keys.is_empty(){return false;}
        if self.projects.tabs_ui.close.is_none(){
            self.close_projects(keys);
            if let Some(batch)=self.projects.tabs_ui.close.as_mut(){batch.exit_after=true;batch.keep=None;}
        }
        true
    }
    pub(super) fn close_projects(&mut self, mut keys: Vec<u64>) {
        if self.tab_interaction_locked() {
            return;
        }
        let p = &self.projects;
        let active = p.current.key;
        let allowed: BTreeSet<_> = p.tabs.iter().map(|t| t.file.key).chain([active]).collect();
        let mut seen = BTreeSet::new();
        keys.retain(|id| allowed.contains(id) && seen.insert(*id));
        if keys.is_empty() {
            self.message = "没有其他打开的工程".into();
            return;
        }
        // Ask the collaboration participant first, before any other project
        // is removed. Never infer permission from the absence of local edits.
        let shared = self.lan.key();
        keys.sort_by_key(|k| (std::cmp::Reverse(self.interchange.smart_depth(*k)),Some(*k) != shared,*k == active));
        let keep = (!keys.contains(&active)).then_some(active);
        self.projects.tabs_ui.close = Some(Batch {
            keys: keys.into(),
            step: Step::Ready,
            exit_after:false,
            keep,
            verifying: None,
        });
        self.context.request_repaint();
    }

    pub(super) fn tick_tab_closures(&mut self) {
        let Some(mut batch) = self.projects.tabs_ui.close.take() else {
            return;
        };
        if self.guard_refused_stroke() {
            return;
        }
        let p = &self.projects;
        // An explicit application exit or a newly opened file supersedes the
        // queue. A newer project can never be included in this operation.
        if p.closing == Some(Closing::All)
            || p.leaving == Some(Closing::All)
            || self.requests.iter().any(|r| matches!(r, Request::Exit))
            || p.opening.is_some()
            || p.ready.is_some()
            || p.new_dialog.is_some()
        {
            return;
        }
        let current = p.current.key;
        let present = |key: u64| key == current || p.tabs.iter().any(|tab| tab.file.key == key);
        while batch.keys.front().is_some_and(|key| !present(*key)) {
            batch.keys.pop_front();
            batch.step = Step::Ready;
        }
        let Some(&id) = batch.keys.front() else {
            if batch.exit_after{self.prompt_close(true);return;}
            if let Some(keep) = batch.keep.filter(|&k| k != current && present(k)) {
                self.choose_tab(keep);
            }
            return;
        };
        if self.close || self.lan.open || p.closing.is_some() || p.leaving.is_some()
            ||self.interchange.modal()||self.interchange.busy(){
            self.projects.tabs_ui.close = Some(batch);
            return;
        }
        if batch.step == Step::Prompted {
            // The original key still exists and neither confirmation is
            // pending. The user cancelled, or a save could not complete.
            return;
        }
        if self.input.contact.is_some() || self.editor.drawing() || self.paint.busy() {
            self.projects.tabs_ui.close = Some(batch);
            return;
        }
        if let Some(mut check) = batch.verifying.take() {
            let Some(result) = check.task.try_take() else {
                batch.verifying = Some(check);
                self.projects.tabs_ui.close = Some(batch);
                return;
            };
            if result.is_err()
                || check.key != id
                || self.parked_commit(id) != Some((check.path, check.stamp))
            {
                self.message = "休眠工程或已保存的文件已变化，已停止关闭并保留缓存".into();
                return;
            }
            let Some(index) = self.projects.tabs.iter().position(|t| t.file.key == id) else {
                return;
            };
            let tab = self.projects.tabs.remove(index);
            if let Ok(pool) = self.resources.queue()
                && let Ok(ticket) = pool.submit(Priority::Background, 1, move |_| {
                    drop(tab);
                    Ok(())
                })
            {
                ticket.detach();
            }
            batch.keys.pop_front();
            self.projects.tabs_ui.close = Some(batch);
            self.context.request_repaint();
            return;
        }
        if batch.step == Step::Ready
            && let Some((path, stamp)) = self.parked_commit(id)
        {
            let source = path.clone();
            let expected = stamp.clone();
            let reservation=self.resources.limits.bytes().min(expected.directory_reservation());
            let result = self.resources.queue().and_then(|pool| {
                pool.submit(Priority::Background, reservation, move |work| {
                    work.checkpoint()?;
                    if mousedraw_mds::stamp_with_limit(&source,reservation)? != expected {
                        return Err("工程文件已变化".into());
                    }
                    Ok(())
                })
            });
            match result {
                Ok(task) => {
                    batch.verifying = Some(Verification {
                        key: id,
                        path,
                        stamp,
                        task,
                    });
                    self.projects.tabs_ui.close = Some(batch);
                }
                Err(e) => self.message = e,
            }
            return;
        }
        if let Some(request) = p.activate {
            if request != id && !p.blank {
                return;
            }
            if request != id {
                self.choose_tab(id);
            }
            batch.step = Step::Activating;
        } else if current != id {
            if batch.step == Step::Activating {
                // Hydration failed or the activation was interrupted. Keep
                // the archived document and leave the error visible.
                return;
            }
            self.choose_tab(id);
            batch.step = Step::Activating;
        } else {
            batch.step = Step::Prompted;
            // The interactive close path checks LAN acknowledgements,
            // delegates save/discard/cancel, waits for the MDS writer and
            // removes only the project that is current at confirmation.
            self.prompt_close(false);
            self.context.request_repaint();
        }
        self.projects.tabs_ui.close = Some(batch);
    }
}
