//! Optional library exchange is a separate grant from project collaboration.
//! Only the native directory picker can supply a PC root, and only the local
//! recipient selects a destination. A network frame can never name a local path.
use super::{
    packet::{FILES, Link, Note, PROTOCOL},
    *,
};
use ex::{
    Action, Entry, Request, Response, Share,
    client::{Client, Progress},
};
use mousedraw_exchange as ex;
use mousedraw_workset::{Context, Priority};
use std::path::PathBuf;
mod view;

#[derive(Default)]
pub(super) struct Library {
    pub enabled: bool,
    pub picking: bool,
    pub importing: bool,
    local: Option<PathBuf>,
    pub upload: Option<PathBuf>,
    waiting: bool,
    folder: String,
    next: Option<String>,
    listing: bool,
    bins: bool,
    edit: Option<Entry>,
    items: Vec<Entry>,
    trash: Vec<ex::TrashItem>,
    selected: std::collections::BTreeSet<String>,
    name: String,
    progress: Progress,
    downloads: Vec<PathBuf>,
    remove: bool,
    msg: String,
}
pub(super) enum User {
    Authorize(PathBuf),
    Revoke,
    Query(Action),
    Download(Vec<Entry>),
    Upload(Vec<PathBuf>, String),
    Cancel,
}
pub(super) enum Update {
    Grant(bool),
    Answer(Box<ex::Reply>),
    Transfer(Progress, Vec<PathBuf>),
    Error(String),
    Offline,
}
enum Work {
    Local(User),
    From(Peer, u64, Vec<u8>),
    Resume,
    Lost(u64),
    Restart,
}
#[derive(Default)]
struct Return {
    answered: bool,
    peer: Option<Peer>,
    message: Option<Vec<u8>>,
    updates: Vec<Update>,
    grant: Option<bool>,
}
struct Disk {
    service: Share,
    client: Client,
    serial: u64,
    pending: Option<Request>,
}
impl Disk {
    fn id(&mut self) -> u64 {
        self.serial = self.serial.wrapping_add(1).max(1);
        self.serial
    }
    fn request(&mut self, action: Action, out: &mut Return) -> Result<()> {
        if self.client.busy() || self.pending.is_some() {
            return Err("等待当前目录操作".into());
        }
        let q = Request {
            id: self.id(),
            action,
        };
        out.message = Some(q.encode()?);
        self.pending = Some(q);
        Ok(())
    }
    fn next(&mut self, out: &mut Return, ctx: &Context) -> Result<()> {
        let id = self.id();
        let message = self
            .client
            .next(id, ctx)
            .and_then(|q| q.map(|r| r.encode()).transpose());
        let uploaded = self.client.take_uploaded();
        let progress = self.client.progress();
        let paths = self.client.take_completed();
        out.updates.push(Update::Transfer(progress, paths));
        if let Some(last) = uploaded.last() {
            out.updates
                .push(Update::Answer(Box::new(ex::Reply::Entry(last.clone()))));
        }
        match message {
            Ok(data) => out.message = data,
            Err(e) => {
                self.client.cancel();
                out.updates.push(Update::Error(e));
            }
        }
        Ok(())
    }
    fn incoming(&mut self, bytes: Vec<u8>, out: &mut Return, ctx: &Context) -> Result<()> {
        let resp = Response::decode(&bytes)?;
        if self.pending.as_ref().is_some_and(|p| p.id == resp.id) {
            self.pending = None;
            out.answered = true;
            out.updates.push(match resp.result {
                Ok(data) => Update::Answer(Box::new(data)),
                Err(e) => Update::Error(e),
            });
        } else if self.client.waiting() == Some(resp.id) {
            out.answered = true;
            match self.client.accept(resp, ctx) {
                Ok(()) => self.next(out, ctx)?,
                Err(e) => out.updates.push(Update::Error(e)),
            }
        }
        Ok(())
    }
    fn process(&mut self, job: Work, host: bool, ctx: &Context) -> Result<Return> {
        ctx.checkpoint()?;
        let mut out = Return::default();
        match job {
            Work::Local(User::Authorize(root)) if host => {
                if !self.service.enabled() {
                    self.service = Share::authorize(&root)?;
                }
                out.grant = Some(true);
            }
            Work::Local(User::Revoke) if host => {
                self.service.revoke();
                out.grant = Some(false);
            }
            Work::Local(User::Download(entries)) if !host => {
                self.client.start_download(entries)?;
                self.next(&mut out, ctx)?;
            }
            Work::Local(User::Upload(paths, folder)) if !host => {
                self.client.start_upload(paths, folder)?;
                self.next(&mut out, ctx)?;
            }
            Work::Local(User::Query(action)) if !host => self.request(action, &mut out)?,
            Work::Local(User::Cancel) if !host => {
                self.pending = None;
                self.client.cancel();
                out.updates.push(Update::Transfer(
                    self.client.progress(),
                    self.client.take_completed(),
                ));
            }
            Work::From(peer, id, data) if host => {
                out.peer = Some(peer);
                out.message = Some(self.service.handle(id, &data, ctx)?);
            }
            Work::From(_, _, data) => self.incoming(data, &mut out, ctx)?,
            Work::Lost(id) => {
                if host {
                    self.service.disconnect(id);
                } else {
                    self.client.reconnect();
                    self.pending = None;
                }
            }
            Work::Restart if !host => {
                self.client.reconnect();
                if self.client.busy() {
                    self.next(&mut out, ctx)?;
                }
            }
            Work::Resume if !host => {
                if let Some(p) = &self.pending {
                    out.message = Some(p.encode()?);
                } else if self.client.busy() {
                    self.next(&mut out, ctx)?;
                }
            }
            _ => return Err(PROTOCOL.into()),
        }
        Ok(out)
    }
}

pub(super) struct Hub {
    host: bool,
    pub enabled: bool,
    disk: Arc<Mutex<Disk>>,
    tasks: VecDeque<Work>,
    active: Option<Ticket<Return>>,
    reply: Option<(Peer, Vec<u8>)>,
    timeout: Option<Instant>,
    retries: u8,
    updated: Option<Instant>,
}
impl Hub {
    pub fn polling(&self) -> bool {
        self.active.is_some() || !self.tasks.is_empty() || self.reply.is_some()
    }
    pub fn deadline(&self) -> Option<Instant> {
        self.timeout
    }
    pub fn new(host: bool, downloads: PathBuf) -> Self {
        let disk = Disk {
            service: Share::default(),
            client: Client::new(downloads),
            serial: 0,
            pending: None,
        };
        Self {
            host,
            enabled: false,
            disk: Arc::new(Mutex::new(disk)),
            tasks: VecDeque::new(),
            active: None,
            reply: None,
            timeout: None,
            retries: 0,
            updated: None,
        }
    }
    pub fn command(&mut self, cmd: User, links: &mut BTreeMap<Peer, Link>) -> Result<()> {
        if matches!(cmd, User::Revoke) && self.host {
            self.enabled = false;
            self.tasks.clear();
            self.reply = None;
            self.active = None;
            for l in links.values_mut().filter(|l| l.device.is_some()) {
                let _ = l.signal(Note::Folder(false));
            }
        } else if matches!(cmd, User::Cancel) && !self.host {
            self.timeout = None;
            self.reply = None;
            self.tasks.clear();
            self.active = None;
        } else if self.tasks.len() >= 12 {
            return Err(FULL.into());
        }
        self.tasks.push_back(Work::Local(cmd));
        Ok(())
    }
    pub fn from_peer(&mut self, peer: Peer, device: u64, bytes: &[u8]) -> Result<()> {
        if bytes.len() > ex::MAX_FRAME || self.tasks.len() >= 16 {
            return Err(PROTOCOL.into());
        }
        if self.enabled {
            self.tasks
                .push_back(Work::From(peer, device, bytes.to_vec()));
        }
        Ok(())
    }
    pub fn disconnected(&mut self, peer: Peer, device: u64) {
        if self.reply.as_ref().is_some_and(|p| p.0 == peer) {
            self.reply = None;
        }
        self.tasks
            .retain(|j| !matches!(j,Work::From(p,_,_) if *p==peer));
        self.tasks.push_back(Work::Lost(device));
        if !self.host {
            self.enabled = false;
            self.timeout = None;
            self.retries = 0;
        }
    }
    pub fn shared(&mut self, enabled: bool) {
        if self.host {
            return;
        }
        self.enabled = enabled;
        if enabled {
            self.tasks.push_back(Work::Restart);
        } else {
            self.timeout = None;
            self.tasks.clear();
            self.reply = None;
            self.tasks.push_back(Work::Local(User::Cancel));
        }
    }
    pub fn poll(
        &mut self,
        links: &mut BTreeMap<Peer, Link>,
        pool: &Scheduler,
        budget: usize,
    ) -> Result<Vec<Update>> {
        let mut updates = vec![];
        if let Some((peer, bytes)) = self.reply.take()
            && let Some(l) = links.get_mut(&peer)
        {
            if l.bytes > 64 << 10 {
                self.reply = Some((peer, bytes));
                return Ok(updates);
            }
            l.enqueue(FILES, bytes)?;
            if !self.host {
                self.timeout = Some(Instant::now() + Duration::from_secs(25));
            }
        }
        if let Some(job) = &mut self.active
            && let Some(res) = job.try_take()
        {
            self.active = None;
            let out = res?;
            if out.answered {
                self.timeout = None;
                self.retries = 0;
            }
            if let Some(allow) = out.grant {
                self.enabled = allow;
                for link in links.values_mut().filter(|l| l.device.is_some()) {
                    link.signal(Note::Folder(allow))?;
                }
                updates.push(Update::Grant(allow));
            }
            if self.enabled
                && let Some(message) = out.message
                && let Some(peer) = out.peer.or_else(|| links.keys().next().copied())
            {
                self.reply = Some((peer, message));
            }
            for event in out.updates {
                if let Update::Transfer(ref p, ref paths) = event {
                    if p.busy
                        && paths.is_empty()
                        && self
                            .updated
                            .is_some_and(|t| t.elapsed() < Duration::from_millis(120))
                    {
                        continue;
                    }
                    self.updated = Some(Instant::now());
                }
                updates.push(event);
            }
        }
        if !self.host && self.active.is_none() && self.timeout.is_some_and(|t| Instant::now() >= t)
        {
            self.timeout = None;
            self.retries += 1;
            if self.retries > 3 {
                self.tasks.push_back(Work::Local(User::Cancel));
                self.retries = 0;
                return Err("目录操作已超时，请先刷新确认结果".into());
            }
            self.tasks.push_back(Work::Resume);
        }
        if self.active.is_none()
            && self.reply.is_none()
            && let Some(job) = self.tasks.pop_front()
        {
            let disk = self.disk.clone();
            let host = self.host;
            let memory = budget.min(384 << 20);
            // Reserve one disk job at a time. Ink and save never acquire this
            // lock, and a network handler never reads or validates a file.
            let retained = Arc::new(Mutex::new(Some(job)));
            let to_run = retained.clone();
            match pool.submit(Priority::Background, memory, move |ctx| {
                let job = to_run
                    .lock()
                    .map_err(|_| PROTOCOL)?
                    .take()
                    .ok_or(PROTOCOL)?;
                let mut disk = disk.lock().map_err(|_| PROTOCOL)?;
                ctx.checkpoint()?;
                disk.service.set_budget(memory);
                disk.client.set_budget(memory);
                disk.process(job, host, ctx)
            }) {
                Ok(task) => self.active = Some(task),
                Err(e) => {
                    if let Some(job) = retained.lock().unwrap_or_else(|p| p.into_inner()).take() {
                        self.tasks.push_front(job);
                    }
                    if pool.stats().memory_limit < memory {
                        self.tasks.clear();
                        return Err(e);
                    }
                }
            }
        }
        Ok(updates)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::lan::tests::{connected_at, poll};
    use mousedraw_canvas::{Depth, Document};
    use std::fs;

    #[test]
    fn an_old_receipt_does_not_stop_a_new_retry_timer() {
        let mut disk = Disk {
            service: Share::default(),
            client: Client::new(PathBuf::new()),
            serial: 1,
            pending: None,
        };
        let ctx = Context::standalone();
        let mut out = Return::default();
        disk.request(Action::TrashList { after: None }, &mut out)
            .unwrap();
        for id in [1, 2] {
            let mut answer = Return::default();
            disk.incoming(
                Response {
                    id,
                    result: Err("denied".into()),
                }
                .encode()
                .unwrap(),
                &mut answer,
                &ctx,
            )
            .unwrap();
            assert_eq!(answer.answered, id == 2);
            assert_eq!(disk.pending.is_none(), id == 2);
        }
    }

    #[test]
    fn file_access_is_separate_from_collaboration_and_roundtrips_only_authorized_projects() {
        let desktop = tempfile::tempdir().unwrap();
        let tablet = tempfile::tempdir().unwrap();
        let mut drawing = Document::new(35, 17, Depth::Sixteen).unwrap();
        drawing.active_mut().pixels.row_mut(0, 0, 35)[0] = [115, 182, 52, 1234];
        let data = mousedraw_mds::encode(&drawing, 31, &Context::standalone()).unwrap();
        fs::write(desktop.path().join("authorized.mds"), &data).unwrap();
        fs::write(desktop.path().join("blocked.prbr"), [0u8; 24]).unwrap();
        fs::write(desktop.path().join("settings.json"), b"{}").unwrap();
        let mut d = connected_at(1, Default::default(), Some(tablet.path()));
        assert!(!d[0].lan.files.enabled && !d[1].lan.files.enabled);
        assert!(
            d[0].lan
                .command(Cmd::Files(User::Authorize(desktop.path().into())))
        );
        poll(&mut d, |desks| {
            desks[0].lan.files.enabled && desks[1].lan.files.enabled
        });
        assert!(d[1].lan.command(Cmd::Files(User::Query(Action::List {
            folder: String::new(),
            after: None
        }))));
        poll(&mut d, |desks| desks[1].lan.files.listing);
        assert_eq!(d[1].lan.files.items.len(), 1);
        let entries = d[1].lan.files.items.clone();
        assert_eq!(entries[0].name, "authorized.mds");
        assert!(d[1].lan.command(Cmd::Files(User::Download(entries))));
        poll(&mut d, |desks| !desks[1].lan.files.downloads.is_empty());
        let path = &d[1].lan.files.downloads[0];
        assert!(path.starts_with(tablet.path()));
        assert_eq!(fs::read(path).unwrap(), data);
        let upload = tablet.path().join("return.mds");
        fs::write(&upload, &data).unwrap();
        assert!(
            d[1].lan
                .command(Cmd::Files(User::Upload(vec![upload], String::new())))
        );
        poll(&mut d, |ds| {
            ds[1].lan.files.progress.upload && ds[1].lan.files.progress.completed == 1
        });
        assert_eq!(fs::read(desktop.path().join("return.mds")).unwrap(), data);
        assert!(d[0].lan.command(Cmd::Files(User::Revoke)));
        poll(&mut d, |desks| !desks[1].lan.files.enabled);
        assert!(d[1].lan.files.items.is_empty());
        assert!(d[1].lan.active());
        assert_eq!(d[1].editor.doc().dimensions(), [96, 72]);
        assert_eq!(
            fs::read(desktop.path().join("blocked.prbr")).unwrap(),
            [0; 24]
        );
    }
}
