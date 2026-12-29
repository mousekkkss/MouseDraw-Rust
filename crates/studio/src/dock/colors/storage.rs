//! Private color preferences and an optional local mixing surface. Never
//! serialize a pen, preset, live document or undo stack into either file.
use super::*;
use crate::{brushes::atomic_write, wake::Wake};
use mousedraw_canvas::{EDGE, PIXELS, Tile, Tiles};
use std::{
    io::Read,
    path::Path,
    sync::{
        Arc,
        mpsc::{self, Receiver, SyncSender, TrySendError},
    },
    thread::JoinHandle,
    time::Duration,
};

const PREFS: &str = "color-controls.json";
const LIBRARY: &str = "color-books.json";
const PAINT: &str = "color-mixing.bin";
const COLUMNS: u32 = mixer::W / EDGE;
const PAGES: u32 = COLUMNS * (mixer::H / EDGE);
const BYTES: usize = PIXELS * 8;
fn bounded(path: &Path, limit: usize) -> Result<Option<Vec<u8>>, String> {
    let f = match std::fs::File::open(path) {
        Ok(f) => f,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(e.to_string()),
    };
    let mut data = Vec::new();
    f.take(limit as u64 + 1)
        .read_to_end(&mut data)
        .map_err(|e| e.to_string())?;
    if data.len() > limit {
        return Err("颜色数据超过大小限制".into());
    }
    Ok(Some(data))
}
fn settings(dir: &Path) -> Result<Settings, String> {
    let Some(data) = bounded(&dir.join(PREFS), 64 << 10)? else {
        return Ok(Settings::default());
    };
    serde_json::from_slice::<Settings>(&data)
        .map(Settings::validate)
        .map_err(|e| e.to_string())
}
fn board(dir: &Path) -> Result<Tiles, String> {
    let Some(data) = bounded(&dir.join(PAINT), 8 + PAGES as usize * BYTES)? else {
        return Ok(Tiles::default());
    };
    decode(&data)
}
fn encode(pixels: &Tiles) -> Vec<u8> {
    let mut data = Vec::with_capacity(8 + pixels.len() * BYTES);
    data.extend_from_slice(b"MCB1");
    data.extend_from_slice(&[0; 4]);
    let mut occupied = 0u32;
    for i in 0..PAGES {
        let Some(tile) = pixels.tile([i % COLUMNS, i / COLUMNS]) else {
            continue;
        };
        if tile.is_empty() {
            continue;
        }
        occupied |= 1 << i;
        for pixel in tile.pixels() {
            for n in pixel {
                data.extend_from_slice(&n.to_le_bytes());
            }
        }
    }
    data[4..8].copy_from_slice(&occupied.to_le_bytes());
    data
}
fn decode(data: &[u8]) -> Result<Tiles, String> {
    if data.len() < 8 || &data[..4] != b"MCB1" {
        return Err("无法识别混色盘版本".into());
    }
    let mask = u32::from_le_bytes(data[4..8].try_into().unwrap());
    if mask >> PAGES != 0 || data.len() != 8 + mask.count_ones() as usize * BYTES {
        return Err("混色盘大小不正确".into());
    }
    let mut tiles = Tiles::default();
    let mut offset = 8;
    for i in 0..PAGES {
        if mask & (1 << i) == 0 {
            continue;
        }
        let words = data[offset..offset + BYTES]
            .chunks_exact(8)
            .map(|bytes| {
                std::array::from_fn(|j| u16::from_le_bytes([bytes[2 * j], bytes[2 * j + 1]]))
            })
            .collect();
        tiles.set(
            [i % COLUMNS, i / COLUMNS],
            Some(Arc::new(Tile::from_pixels(words).unwrap())),
        );
        offset += BYTES;
    }
    Ok(tiles)
}

enum Job {
    LoadBoard,
    Library(Arc<library::Catalog>),
    Write(Option<Settings>, Option<Tiles>),
}
enum ResultEvent {
    Read(Result<Settings, String>),
    Library(Result<library::Catalog, String>),
    LibraryError(String),
    Paint(Result<Tiles, String>),
    Failed(String, bool),
}
fn write(dir: &Path, options: Option<Settings>, paint: Option<Tiles>) -> Result<(), String> {
    std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    if let Some(settings) = options {
        let bytes = serde_json::to_vec(&settings).map_err(|e| e.to_string())?;
        atomic_write(&dir.join(PREFS), &bytes)?;
    }
    if let Some(pixels) = paint {
        atomic_write(&dir.join(PAINT), &encode(&pixels))?;
    }
    Ok(())
}

struct Worker {
    tx: SyncSender<Job>,
    rx: Receiver<ResultEvent>,
    thread: JoinHandle<()>,
}
impl Worker {
    fn spawn(dir: &Path, wake: Wake) -> Result<Self, String> {
        let dir = dir.to_path_buf();
        let (tx, jobs) = mpsc::sync_channel(1);
        let (reply, rx) = mpsc::channel();
        let thread = std::thread::Builder::new()
            .name("color-storage".into())
            .spawn(move || {
                let send = |event| {
                    let _ = reply.send(event);
                    wake.notify();
                };
                send(ResultEvent::Read(settings(&dir)));
                send(ResultEvent::Library(
                    bounded(&dir.join(LIBRARY), library::BOOK_BYTES)
                        .and_then(|bytes| {
                            bytes.as_deref().map(library::Catalog::decode).transpose()
                        })
                        .map(Option::unwrap_or_default),
                ));
                for job in jobs {
                    match job {
                        Job::LoadBoard => send(ResultEvent::Paint(board(&dir))),
                        Job::Library(books) => {
                            let result = std::fs::create_dir_all(&dir)
                                .map_err(|e| e.to_string())
                                .and_then(|_| {
                                    let data =
                                        serde_json::to_vec(&*books).map_err(|e| e.to_string())?;
                                    library::check(
                                        data.len() <= library::BOOK_BYTES,
                                        "本机色板库文件过大",
                                    )?;
                                    atomic_write(&dir.join(LIBRARY), &data)
                                });
                            if let Err(e) = result {
                                send(ResultEvent::LibraryError(e));
                            }
                        }
                        Job::Write(s, p) => {
                            let paint = p.is_some();
                            if let Err(e) = write(&dir, s, p) {
                                send(ResultEvent::Failed(e, paint));
                            }
                        }
                    }
                }
            })
            .map_err(|e| e.to_string())?;
        Ok(Self { tx, rx, thread })
    }
}

#[derive(Default)]
pub(super) struct Storage {
    started: bool,
    ready: bool,
    requested: bool,
    loaded: bool,
    worker: Option<Worker>,
    submitted: Settings,
    due: Option<f64>,
    retry: bool,
    failed_paint: bool,
    retry_books: bool,
}

fn apply_read(s: &mut Storage, live: &mut Settings, page: Option<Page>, mut saved: Settings) {
    s.submitted = saved.clone();
    // A command or a color drag can arrive before disk I/O finishes.
    if let Some(page) = page {
        saved.page = page;
    }
    for &entry in live.history.iter().rev() {
        saved.remember(entry);
    }
    let defaults = Settings::default();
    if live.model != defaults.model {
        saved.model = live.model;
    }
    if live.grid != defaults.grid {
        saved.grid = live.grid.clone();
    }
    if live.mix != defaults.mix {
        saved.mix = live.mix.clone();
    }
    *live = saved;
}
impl Colors {
    pub(super) fn flush_library(&mut self, desk: &Desk) {
        if !self.library.dirty || self.library.loading || self.library.read_error.is_some() {
            return;
        }
        let Some(worker) = &self.storage.worker else {
            return;
        };
        let due = *self.library.due.get_or_insert(desk.now + 0.55);
        if desk.now < due {
            desk.context
                .request_repaint_after(Duration::from_secs_f64(due - desk.now));
            return;
        }
        match worker.tx.try_send(Job::Library(self.library.data.clone())) {
            Ok(()) => {
                self.library.dirty = false;
                self.library.due = None;
                self.storage.retry_books = false;
            }
            Err(TrySendError::Full(_)) => desk
                .context
                .request_repaint_after(Duration::from_millis(120)),
            Err(TrySendError::Disconnected(_)) => {
                self.transfer.status = "色板存储线程不可用".into()
            }
        }
    }
    pub(super) fn poll_storage(&mut self, desk: &mut Desk) {
        if !self.storage.started {
            self.storage.started = true;
            if desk.data.is_absolute() {
                match Worker::spawn(&desk.data, desk.wake.clone()) {
                    Ok(worker) => {
                        self.storage.worker = Some(worker);
                        self.library.loading = true;
                    }
                    Err(e) => desk.message = format!("无法启动颜色存储 · {e}"),
                }
            }
            if self.storage.worker.is_none() {
                self.storage.ready = true;
                self.storage.loaded = true;
            }
        }
        while let Some(reply) = self
            .storage
            .worker
            .as_ref()
            .and_then(|w| w.rx.try_recv().ok())
        {
            self.storage_event(desk, reply);
        }
    }
    fn storage_event(&mut self, desk: &mut Desk, reply: ResultEvent) {
        match reply {
            ResultEvent::Library(data) => {
                self.library.loading = false;
                match data {
                    Ok(books) => self.library.data = Arc::new(books),
                    Err(e) => {
                        let message = format!(
                            "本机色板读取失败，原文件已保留。新色板仅本次可用，请手动导出。{e}"
                        );
                        self.library.read_error = Some(message.clone());
                        desk.message = message;
                    }
                }
            }
            ResultEvent::LibraryError(e) => {
                self.storage.retry_books = true;
                self.transfer.status = format!("本机色板保存失败 · {e}");
                desk.message = self.transfer.status.clone();
            }
            ResultEvent::Read(data) => {
                self.storage.ready = true;
                match data {
                    Ok(saved) => {
                        apply_read(
                            &mut self.storage,
                            &mut self.settings,
                            self.panel.requested.take(),
                            saved,
                        );
                        self.last = [None; 2];
                    }
                    Err(e) => desk.message = format!("无法读取本机调色偏好 · {e}"),
                }
            }
            ResultEvent::Paint(data) => {
                self.storage.loaded = true;
                match data {
                    Ok(pixels) => self.mix.load(pixels),
                    Err(e) => desk.message = format!("无法读取本机混色盘 · {e}"),
                }
            }
            ResultEvent::Failed(e, paint) => {
                self.storage.retry = true;
                self.storage.failed_paint |= paint;
                desk.message = format!("本机调色保存失败 · {e}");
            }
        }
    }
    pub(super) fn board_available(&mut self) -> bool {
        if !self.storage.loaded
            && !self.storage.requested
            && let Some(w) = &self.storage.worker
        {
            match w.tx.try_send(Job::LoadBoard) {
                Ok(()) => self.storage.requested = true,
                Err(TrySendError::Disconnected(_)) => self.storage.loaded = true,
                Err(TrySendError::Full(_)) => {}
            }
        }
        self.storage.loaded
    }
    pub(super) fn save_when_idle(&mut self, ctx: &Context, desk: &Desk, down: bool) {
        let s = &mut self.storage;
        let Some(worker) = &s.worker else {
            return;
        };
        if s.ready {
            self.panel.requested = None;
        }
        if !s.ready || self.library.loading || s.requested && !s.loaded {
            if !desk.wake.active() {
                ctx.request_repaint_after(Duration::from_millis(90));
            }
            return;
        }
        if self.settings == s.submitted && !self.mix.changed {
            s.due = None;
            return;
        }
        if down {
            s.due = None;
            return;
        }
        let next = *s.due.get_or_insert(desk.now + 0.95);
        if next > desk.now {
            ctx.request_repaint_after(Duration::from_secs_f64(next - desk.now));
            return;
        }
        let prefs = (self.settings != s.submitted || s.retry).then(|| self.settings.clone());
        let image = (self.mix.changed || s.failed_paint).then(|| self.mix.snapshot());
        match worker.tx.try_send(Job::Write(prefs, image)) {
            Ok(()) => {
                s.submitted = self.settings.clone();
                self.mix.changed = false;
                s.retry = false;
                s.failed_paint = false;
                s.due = None;
            }
            Err(TrySendError::Full(_)) => ctx.request_repaint_after(Duration::from_millis(120)),
            Err(TrySendError::Disconnected(_)) => s.retry = true,
        }
    }
}
impl Drop for Colors {
    fn drop(&mut self) {
        // The desk temporarily moves out its dock on each frame. Its empty
        // placeholder has no storage worker and skips all shutdown work.
        let Some(worker) = self.storage.worker.take() else {
            return;
        };
        self.mix.end();
        self.recent.flush(&mut self.settings);
        // Shutdown can follow the first frame immediately. Read is always the
        // worker's first reply, sent before it waits for any job. Merge only
        // this session's edits so a fast close never discards prior history.
        if !self.storage.ready
            && let Ok(ResultEvent::Read(Ok(saved))) = worker.rx.recv()
        {
            apply_read(
                &mut self.storage,
                &mut self.settings,
                self.panel.requested.take(),
                saved,
            );
            self.storage.ready = true;
        }
        if self.storage.ready {
            let opts = (self.settings != self.storage.submitted || self.storage.retry)
                .then(|| self.settings.clone());
            let paint =
                (self.mix.changed || self.storage.failed_paint).then(|| self.mix.snapshot());
            if opts.is_some() || paint.is_some() {
                let _ = worker.tx.send(Job::Write(opts, paint));
            }
        }
        if (self.library.dirty || self.storage.retry_books)
            && !self.library.loading
            && self.library.read_error.is_none()
        {
            let _ = worker.tx.send(Job::Library(self.library.data.clone()));
        }
        drop(worker.tx);
        let _ = worker.thread.join();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn unreadable_local_library_is_not_replaced_by_later_imports() {
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join(LIBRARY);
        let old = b"{incomplete";
        std::fs::write(&path, old).unwrap();
        let mut desk = Desk::new(Default::default(), false, None);
        desk.data = folder.path().to_path_buf();
        {
            let mut colors = Colors::default();
            colors.poll_storage(&mut desk);
            // Wait for the two startup reads via the actual worker channel,
            // independent of scheduler speed or test-machine timing.
            while colors.library.loading {
                let reply = colors
                    .storage
                    .worker
                    .as_ref()
                    .unwrap()
                    .rx
                    .recv_timeout(Duration::from_secs(5))
                    .unwrap();
                colors.storage_event(&mut desk, reply);
            }
            assert!(colors.library.read_error.is_some());
            colors
                .library
                .append(library::Book::plain("暂存", &[[22, 35, 77]]))
                .unwrap();
            colors.flush_library(&desk);
        }
        assert_eq!(std::fs::read(path).unwrap(), old);
    }
    #[test]
    fn immediate_close_preserves_previous_history_and_flushes_the_last_drag() {
        let dir = tempfile::tempdir().unwrap();
        let mut initial = Settings::default();
        initial.remember([17, 84, 16]);
        initial.grid.side = 20;
        write(dir.path(), Some(initial), None).unwrap();
        {
            let mut colors = Colors::default();
            colors.storage.worker = Some(Worker::spawn(dir.path(), Wake::default()).unwrap());
            colors.page(376);
            colors.recent.track(
                &mut colors.settings,
                [[18, 71, 82], [255; 3]],
                1.,
                false,
                false,
            );
            colors.recent.track(
                &mut colors.settings,
                [[7, 61, 23], [255; 3]],
                1.1,
                true,
                false,
            );
        }
        let loaded = settings(dir.path()).unwrap();
        assert_eq!(loaded.history, [[7, 61, 23], [17, 84, 16]]);
        assert_eq!(loaded.grid.side, 20);
        assert_eq!(loaded.page, Page::Between);
        assert!(!dir.path().join(PAINT).exists());
    }
    #[test]
    fn sparse_board_file_preserves_low_bits_and_checks_the_exact_envelope() {
        let mut board = Tiles::default();
        board.row_mut(1, 7, mixer::W)[0] = [1, 2, 3, 5];
        board.row_mut(762, 500, mixer::W)[0] = [32192, 42297, 18, 65534];
        let data = encode(&board);
        assert_eq!(data.len(), 8 + 2 * BYTES);
        let read = decode(&data).unwrap();
        for (x, y) in [(1, 7), (762, 500), (100, 100)] {
            assert_eq!(read.pixel(x, y), board.pixel(x, y));
        }
        assert!(decode(&data[..data.len() - 1]).is_err());
        let mut extra = data.clone();
        extra.push(0);
        assert!(decode(&extra).is_err());
        assert!(decode(b"MCB1\0\0\0\x80").is_err());
    }
}
