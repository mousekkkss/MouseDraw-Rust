use super::*;
use egui::{Color32 as C, Stroke, pos2};
use mousedraw_canvas::Editor;
use mousedraw_workset::Priority;
const CURSOR_LIFETIME: Duration = Duration::from_millis(500);
const MAX_REPLIES: usize = 24;
const ORIGINAL: &str = "协作冲突原稿";
#[cfg(test)]
mod pressure;
#[cfg(test)]
mod conflict;

impl Desk {
    pub fn network_window(&mut self) {
        self.lan.open = true;
        if !self.lan.active() && !self.android && self.lan.local.is_empty() {
            self.lookup_routes();
        }
    }
    pub(super) fn lookup_routes(&mut self) {
        if self.lan.scan.is_some() {
            return;
        }
        match self.resources.queue().and_then(|p| {
            p.submit(Priority::Interactive, 64 << 10, |_| {
                mousedraw_wire::addresses()
            })
        }) {
            Ok(t) => self.lan.scan = Some(t),
            Err(e) => self.lan.hint = e,
        }
    }
    pub(super) fn start_lan(&mut self, host: bool) -> Result<()> {
        if self.lan.active() {
            return Err("已有进行中的共享".into());
        }
        if self.paint.busy() || self.editor.drawing() || self.input.contact.is_some() {
            return Err("当前笔迹确认后即可连接".into());
        }
        if self.low_memory() {
            return Err("当前可用内存不足，待内存压力缓解后重试".into());
        }
        let mut baseline = None;
        let start = if host {
            if self.android {
                return Err("请在电脑上开启共享".into());
            }
            let ip = self.lan.route.ok_or("请先选择本机网络地址")?;
            let (revision, doc) = self.editor.try_snapshot().ok_or("工作内存不足，暂时无法开启共享")?;
            let doc = Arc::new(doc);
            baseline = Some((revision, doc.clone()));
            Start::Host {
                address: SocketAddr::new(ip, 0),
                doc,
            }
        } else {
            let addr = self
                .lan
                .address
                .trim()
                .parse::<SocketAddr>()
                .map_err(|_| "请填写电脑地址与端口")?;
            if self.lan.key.trim().len() != 43 {
                return Err("配对码长度不符，请重新复制或扫码".into());
            }
            let invitation =
                Zeroizing::new(format!("mdraw-lan-v1|{}|{}", addr, self.lan.key.trim()));
            Start::Join(invitation, self.lan.ipv6)
        };
        let cap = (self.resources.limits.bytes() / 2).clamp(32 << 20, 512 << 20);
        let mut session = Session::start(
            start,
            self.lan.policy,
            self.resources.queue()?,
            cap,
            self.wake.clone(),
            self.data.join("Incoming"),
        )?;
        if host {
            session.key = Some(self.projects.current.key);
            session.baseline = baseline;
            self.keep_current();
        }
        self.paint.sharing = host;
        self.lan.stop_confirm = false;
        self.lan.confirm_fork = false;
        self.lan.hint = if host {
            "正在开启共享…"
        } else {
            "正在建立加密连接…"
        }
        .into();
        self.lan.key.zeroize();
        self.lan.session = Some(session);
        self.context.request_repaint();
        Ok(())
    }
    pub fn end_sharing(&mut self) {
        self.lan.personal = false;
        self.lan.closing = None;
        self.lan.files.clear_session();
        // A confirmed fork can arrive just before the user disconnects.
        // Keep it in the library as well. Never adopt an outstanding peer
        // view on teardown, even if there is no room for another tab.
        if let Some(session) = self.lan.session.take() {
            let delivery = session.inbox.try_lock().ok().and_then(|mut slot| {
                slot.collect(|| self.projects.tabs.try_reserve(1).is_ok())
            });
            if let Some(original) = delivery.and_then(|d| d.original) {
                self.open_generated_background(*original, ORIGINAL.into());
            }
        }
        self.paint.sharing = false;
        self.paint.recorded.clear();
        self.lan.address.clear();
        self.lan.invitation.zeroize();
        self.lan.key.zeroize();
        self.lan.peers.clear();
        self.lan.show_code = false;
        self.lan.code = None;
        self.lan.stop_confirm = false;
        self.lan.confirm_fork = false;
    }
    pub fn submit_lan(&mut self) {
        let Some(mut s) = self.lan.session.take() else {
            return;
        };
        self.submit_session(&mut s, Editor::try_snapshot);
        self.lan.session = Some(s);
    }
    fn submit_session(&mut self, s: &mut Session, snapshot: fn(&Editor) -> Option<(u64, Document)>) {
        s.flush();
        let Some(key) = s.key else { return; };
        let active = key == self.projects.current.key;
        if active {
            while let Some((revision, doc, replay)) = self.paint.recorded.pop_front() {
                s.queue(revision, doc, Some(replay),
                    #[cfg(feature="diagnostics")] self.paint.diagnostics.lan(self.lan.policy.mode));
            }
        }
        // The user can switch tabs while a directory reserve is refused.
        // The shared editor, even when parked in the background, remains
        // the source of truth until every committed revision is captured.
        let Some(editor) = self.project_editor(key) else {
            s.uncaptured = true;
            return;
        };
        if s.baseline
            .as_ref()
            .is_none_or(|(rev, _)| *rev != editor.revision())
        {
            let Some((revision, doc)) = snapshot(editor) else {
                if !s.uncaptured {
                    self.message = SNAPSHOT_BUSY.into();
                }
                s.uncaptured = true;
                return;
            };
            s.queue(revision, doc, None,
                #[cfg(feature="diagnostics")] self.paint.diagnostics.lan(self.lan.policy.mode));
        }
        s.uncaptured = false;
        if !active { return; }
        let touching = self.input.contact.is_some();
        if self.lan.policy.mode == Mode::Live
            && (touching || s.in_contact)
            && (!touching
                || s.last_touch
                    .is_none_or(|t| t.elapsed() >= Duration::from_millis(24)))
        {
            let at = self.input.last.filter(|_| touching).map(|p| [p.x, p.y]);
            if s.action(Cmd::Point(at)).is_ok() {
                s.last_touch = Some(Instant::now());
            }
        }
        s.in_contact = touching;
    }
    pub fn shared_history(&mut self, redo: bool) -> bool {
        if !self.lan.sharing(self.projects.current.key) {
            return false;
        }
        self.submit_lan();
        if self
            .lan
            .session
            .as_ref()
            .is_some_and(|s| s.uncaptured || s.waiting.is_some())
        {
            self.message = FULL.into();
        } else if !self.lan.command(Cmd::Step(redo)) {
            self.message = self.lan.hint.clone();
        }
        self.context.request_repaint();
        true
    }
    fn accept_visible(&mut self, s: &mut Session, snapshot: Visible,
        copy: fn(&Document) -> Option<Document>) -> Result<()>
    {
        if snapshot.epoch != s.epoch || snapshot.serial <= s.seen {
            s.retry_display = false;
            return Ok(());
        }
        // A refusal must not advance seen, retire an undo stack, or
        // exchange an editor with a stale picture. Retry the newest view.
        if let Some(key) = s.key {
            let editor = self.project_editor(key).ok_or("共享工程窗口已关闭")?;
            if s.baseline.as_ref().is_none_or(|(r, _)| *r != editor.revision()) {
                s.uncaptured = true;
            }
        }
        if s.uncaptured || s.waiting.is_some() {
            s.received = Some(snapshot);
            return Ok(());
        }
        let Some(doc) = copy(&snapshot.doc) else {
            if !s.retry_display {
                self.message = "协作工作内存不足，将稍后重试接收画面".into();
            }
            s.retry_display = true;
            s.received = Some(snapshot);
            return Ok(());
        };
        s.retry_display = false;
        let Visible { doc: baseline, serial, .. } = snapshot;
        if let Some(key) = s.key {
            let active = self.projects.current.key == key;
            let editor = self.project_editor(key).ok_or("共享工程窗口已关闭")?;
            let old = editor.adopt_remote(doc)?;
            s.baseline = Some((editor.revision(), baseline));
            if let Ok(pool) = self.resources.queue()
                && let Ok(t) = pool.submit(Priority::Background, 1, move |_| {
                    drop(old);
                    Ok(())
                })
            {
                t.detach();
            }
            if active {
                self.after_history();
            } else if let Some(tab) = self.projects.tabs.iter_mut().find(|t| t.file.key == key)
                && let Some((_, doc)) = &s.baseline
            {
                let [w, h] = doc.dimensions();
                if tab.view.size != egui::vec2(w as f32, h as f32) {
                    tab.view = crate::View::new([w, h]);
                }
            }
        } else {
            self.open_generated(doc, "协作工程".into());
            s.key = Some(self.projects.current.key);
            s.baseline = Some((self.editor.revision(), baseline));
            self.paint.sharing = true;
            self.lan.hint = "已连接。本机副本独立保存，断网后可以继续画".into();
        }
        s.seen = serial;
        self.context.request_repaint();
        Ok(())
    }
    fn receive_lan(&mut self, s: &mut Session) -> Result<()> {
        for i in 0..MAX_REPLIES {
            let item = match s.replies.try_recv() {
                Ok(item) => item,
                Err(mpsc::TryRecvError::Empty) => break,
                Err(mpsc::TryRecvError::Disconnected) => return Err(OFFLINE.into()),
            };
            match item {
                Reply::Files(event) => self.lan.files.receive(event),
                Reply::Invite(code) => {
                    self.lan.invitation = code;
                    self.lan.hint = "共享已开启，等待配对".into();
                }
                Reply::Status(state) => {
                    // A queued report from before a local click must
                    // never roll that choice back while its command is
                    // in flight. Both counters advance only on delivery.
                    if state.guest_policy != s.status.guest_policy
                        && let Some((order, policy)) = state.guest_policy
                        && order == s.policy_order.get()
                    {
                        self.lan.policy = policy;
                        self.lan.minutes = policy.seconds % 60 == 0;
                    }
                    if state.rat.review.as_ref().is_some_and(|new|s.status.rat.review.as_ref().is_none_or(|old|old.nonce!=new.nonce)){
                        self.message="设备申请 Rat 生图，请在「局域网同步」中核对用途和可能的费用".into();
                        self.lan.hint=self.message.clone();
                    }
                    if state.rat.peer!=s.status.rat.peer&&state.rat.peer.is_none()&&s.status.rat.may_have_submitted(){
                        self.message="Rat 共享已结束，请在电脑端检查原任务，可能已产生费用".into();
                        self.lan.hint=self.message.clone();
                    }
                    if state.local_conflict && !s.status.local_conflict {
                        self.message = "协作遇到冲突，已保留本机画面。请在局域网同步中处理".into();
                    }
                    if !state.online || state.connected == 0 {
                        self.lan.peers.clear();
                    }
                    s.status = state;
                }
                Reply::Point(id, point) => {
                    if let Some(at) = point {
                        if self.lan.peers.len() < 9 || self.lan.peers.contains_key(&id) {
                            self.lan.peers.insert(
                                id,
                                Cursor {
                                    at,
                                    when: Instant::now(),
                                },
                            );
                        }
                    } else {
                        self.lan.peers.remove(&id);
                    }
                }
                Reply::Hint(text) => {
                    if !self.lan.open && !text.starts_with("已连接") {
                        self.message = text.clone();
                    }
                    self.lan.hint = text;
                }
                Reply::Product(title, doc) => {
                    self.lan.hint = "辅助计算已完成，可打开独立结果".into();
                    self.message = self.lan.hint.clone();
                    self.lan.product = Some((title, doc));
                }
                Reply::Fault(e) => return Err(e),
            }
            if i + 1 == MAX_REPLIES {
                // A burst can share a single native wake. Drain the next
                // bounded batch without waiting for another network event.
                self.context.request_repaint();
            }
        }
        let delivery = {
            let Ok(mut slot) = s.inbox.try_lock() else { return Ok(()); };
            let Some(delivery) = slot.collect(|| self.projects.tabs.try_reserve(1).is_ok()) else {
                if !s.retry_display {
                    self.message = "工作内存不足，已保留本机画面，稍后重试打开冲突原稿".into();
                }
                s.retry_display = true;
                return Ok(());
            };
            delivery
        };
        if let Some(v) = delivery.latest {
            s.received = Some(v);
        }
        let active = s.key.is_none_or(|key| key == self.projects.current.key);
        let draft = self.pending_canvas_draft().is_some();
        let blocked = active
            && (draft || self.paint.busy()
                || self.input.contact.is_some()
                || self.editor.drawing()
                || self.edits.busy()
                || self.actions.busy()
                || self.filters.busy()
                || self.selections.busy()
                || self.input.ui.is_some()
                || self.projects.modal()
                || self.close
                || self.input.gesture.active()
                || self.input.pan.is_some()
                || self.input.turn.is_some());
        if let Some(original) = delivery.original {
            // Retain the local branch BEFORE the shared editor and its
            // history can be replaced. An unrelated tab, draft, active
            // input or queued tab switch must keep its focus and tools.
            let front = s.key == Some(self.projects.current.key)
                && !blocked && !self.gallery.open
                && !self.projects.awaiting_open()
                && self.projects.closing.is_none() && self.projects.picking.is_none()
                && !s.uncaptured && s.waiting.is_none()
                && s.received.as_ref().is_some_and(|v| v.epoch == s.epoch);
            if front {
                let key = self.projects.current.key;
                self.open_generated(*original, ORIGINAL.into());
                self.choose_tab(key);
            } else {
                self.open_generated_background(*original, ORIGINAL.into());
            }
            self.lan.hint = "冲突原稿已保留在独立工程".into();
            self.message = self.lan.hint.clone();
        }
        if !blocked
            && !s.uncaptured
            && s.waiting.is_none()
            && let Some(visible) = s.received.take()
        {
            self.accept_visible(s, visible, Document::try_history_copy)?;
        }
        Ok(())
    }
    pub fn tick_lan(&mut self) {
        if let Some(job) = &mut self.lan.scan
            && let Some(r) = job.try_take()
        {
            self.lan.scan = None;
            match r {
                Ok(list) => {
                    if self.lan.route.is_none_or(|p| !list.contains(&p)) {
                        self.lan.route = list.first().copied();
                    }
                    self.lan.local = list;
                }
                Err(e) => self.lan.hint = e,
            }
        }
        let Some(mut s) = self.lan.session.take() else {
            return;
        };
        self.submit_session(&mut s, Editor::try_snapshot);
        self.lan
            .peers
            .retain(|_, c| c.when.elapsed() < CURSOR_LIFETIME);
        match self.receive_lan(&mut s) {
            Ok(()) => {
                self.paint.sharing = s.key == Some(self.projects.current.key);
                self.lan.session = Some(s);
            }
            Err(why) => {
                self.lan.hint = why.clone();
                self.message = why;
                self.lan.session = Some(s);
                self.end_sharing();
            }
        }
    }
    pub fn lan_wake(&self, ctx: &egui::Context) {
        if self.lan.scan.is_some() {
            ctx.request_repaint_after(Duration::from_millis(45));
        }
        if let Some(s) = &self.lan.session {
            let ms = if s.waiting.is_some() {
                10
            } else if s.uncaptured || s.retry_display {
                250
            } else if self.wake.active() {
                if let Some(first) = self.lan.peers.values().map(|c| c.when).min() {
                    ctx.request_repaint_after(CURSOR_LIFETIME.saturating_sub(first.elapsed()));
                }
                // A single safety check for a disconnected worker. Incoming
                // cursor samples and pending edits have their own wakes.
                3000
            } else if s.status.connected == 0 {
                150
            } else if self.lan.policy.mode == Mode::Live {
                20
            } else if self.lan.open || s.status.stats.pending > 0 {
                42
            } else {
                95
            };
            ctx.request_repaint_after(Duration::from_millis(ms));
        }
    }
    pub fn render_peers(&self, painter: &egui::Painter) {
        if !self.lan.sharing(self.projects.current.key) || self.lan.policy.mode != Mode::Live {
            return;
        }
        for (&who, point) in &self.lan.peers {
            let p = self.view.screen(pos2(point.at[0], point.at[1]));
            let c = [
                C::from_rgb(235, 65, 102),
                C::from_rgb(30, 163, 209),
                C::from_rgb(74, 171, 105),
                C::from_rgb(202, 132, 34),
            ][(who % 4) as usize];
            painter.circle_stroke(p, 6., Stroke::new(3., C::from_black_alpha(135)));
            painter.circle_stroke(p, 6., Stroke::new(1.5, c));
            painter.circle_filled(p, 1.5, c);
        }
    }
}
