use super::*;
impl Worker {
    pub(super) fn publish(&mut self) {
        self.publish_with(None);
    }
    fn publish_with(&mut self, original: Option<Box<Document>>) {
        if self.fork {
            return;
        }
        let Some(doc) = self.state.shared_doc() else {
            return;
        };
        self.version += 1;
        let next = Visible {
            doc,
            epoch: self.epoch,
            serial: self.version,
        };
        // Only the newest fully verified view is useful. Don't hold the
        // exchange lock while releasing potentially large stale snapshots.
        let previous = self.io.inbox.lock().unwrap_or_else(|e| e.into_inner())
            .publish(next, original);
        drop(previous);
        self.io.wake.notify();
        self.report = true;
    }
    pub(super) fn edit(&mut self, op: Local) -> Result<()> {
        self.epoch = op.epoch;
        let previous = self.state.shared_doc().ok_or(OFFLINE)?;
        let before = self.state.stats().generation;
        #[cfg(feature="diagnostics")]
        let prior=self.state.issued();
        let result = self.state.mark(&op.before, op.doc, op.stroke);
        #[cfg(feature="diagnostics")]
        if let Some(ticket)=op.diagnostic{
            self.observations.edited(ticket,prior,&self.state,result.is_ok(),self.links.values().filter_map(|l|l.device));
        }
        if result.is_err() && self.state.host() {
            self.fork = true;
            return result;
        }
        if result.is_ok()
            && self.state.stats().generation != before
            && let Some(next) = self.state.doc()
            && let Err(e) = self.history.record(&previous, next, self.budget)
        {
            self.hint(e);
        }
        // A remote edit could have landed after the UI snapshot was taken.
        // Send the resulting rebased view with the new local epoch. Avoid an
        // expensive editor exchange for ordinary acknowledged local ink.
        if self.version != op.observed {
            self.publish();
        }
        result
    }
    pub(super) fn step(&mut self, redo: bool) -> Result<()> {
        if self.fork || matches!(&self.state, State::Guest(r) if r.has_local_conflict()) {
            return Err("请先处理协作冲突".into());
        }
        let before = self.state.shared_doc().ok_or(OFFLINE)?;
        let (after, other) = self.history.target(&before, redo, self.budget)?;
        // A failed proposal here must never become a deferred edit when
        // the queue drains. Only move the history cursor after acceptance.
        match &mut self.state {
            State::Host(h) => h.try_history_step(&before, after),
            State::Guest(r) => r.try_history_step(&before, after),
        }.map_err(|why| format!("{why}。本次未{}", if redo { "重做" } else { "撤销" }))?;
        self.history.applied(redo, other);
        self.publish();
        Ok(())
    }
    pub(super) fn resolve(&mut self) -> Result<()> {
        // The actor is the sole publisher. Refuse a second resolution
        // before consuming its branch if the UI still owes the first tab.
        if self.io.inbox.lock().unwrap_or_else(|e| e.into_inner()).original.is_some() {
            return Err(FULL.into());
        }
        let old = match &mut self.state {
            State::Host(h) => h
                .try_take_conflict()?
                .ok_or("请在发生冲突的设备上保留该设备原稿")?,
            State::Guest(r) if r.has_local_conflict() => {
                let old=r.accept_authority()?;
                #[cfg(feature="diagnostics")]
                self.observations.retire();
                old
            }
            _ => return Err("当前没有需处理的本机冲突".into()),
        };
        self.fork = false;
        self.history = Default::default();
        self.publish_with(Some(Box::new(old)));
        self.sync()
    }
}
