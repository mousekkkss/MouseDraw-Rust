use std::{
    env, fs,
    path::{Path, PathBuf},
    process::Command,
    sync::Arc,
    time::{Duration, Instant},
};

use mousedraw_studio::{App, Event, Phase, Pointer, Request, Source, WindowOp};
use raw_window_handle::{HasDisplayHandle, HasWindowHandle, RawWindowHandle};
use rfd::FileDialog;
use winit::{
    application::ApplicationHandler,
    dpi::{LogicalSize, PhysicalPosition, PhysicalSize},
    event::{MouseButton, MouseScrollDelta, TouchPhase, WindowEvent},
    event_loop::{ActiveEventLoop, ControlFlow, DeviceEvents, EventLoop, EventLoopProxy},
    monitor::MonitorHandle,
    window::{CursorIcon, Fullscreen, Window, WindowId},
};

use crate::{
    cadence::{Action, Paint, Redraw},
    keys, metrics, native, wake::Wake,
};

#[derive(Clone, Copy)]
enum WorkReady {
    Output,
    Contact,
    Rate(u64, Option<u32>),
}

fn frame_status(w: &Window) -> Event {
    Event::WindowState {
        custom: !w.is_decorated(),
        maximized: w.is_maximized(),
        fullscreen: w.fullscreen().is_some(),
    }
}
fn cursor(w: &Window, icon: egui::CursorIcon) {
    use egui::CursorIcon as E;
    w.set_cursor_visible(icon != E::None);
    let native = match icon {
        E::None => return,
        E::Text => CursorIcon::Text,
        E::VerticalText => CursorIcon::VerticalText,
        E::PointingHand => CursorIcon::Pointer,
        E::Crosshair => CursorIcon::Crosshair,
        E::ResizeHorizontal | E::ResizeEast | E::ResizeWest | E::ResizeColumn => {
            CursorIcon::EwResize
        }
        E::ResizeVertical | E::ResizeNorth | E::ResizeSouth | E::ResizeRow => CursorIcon::NsResize,
        E::ResizeNeSw | E::ResizeNorthEast | E::ResizeSouthWest => CursorIcon::NeswResize,
        E::ResizeNwSe | E::ResizeNorthWest | E::ResizeSouthEast => CursorIcon::NwseResize,
        E::Grab => CursorIcon::Grab,
        E::Grabbing => CursorIcon::Grabbing,
        E::Move => CursorIcon::Move,
        E::ZoomIn => CursorIcon::ZoomIn,
        E::ZoomOut => CursorIcon::ZoomOut,
        E::Wait => CursorIcon::Wait,
        E::Progress => CursorIcon::Progress,
        E::NotAllowed => CursorIcon::NotAllowed,
        _ => CursorIcon::Default,
    };
    w.set_cursor(native);
}

fn system_font() -> Option<Vec<u8>> {
    let fonts = PathBuf::from(env::var_os("SystemRoot")?).join("Fonts");
    [
        "msyh.ttc",
        "msyh.ttf",
        "Deng.ttf",
        "simsun.ttc",
        "msjh.ttc",
        "meiryo.ttc",
    ]
    .into_iter()
    .find_map(|file| fs::read(fonts.join(file)).ok())
}

fn data_dir() -> Result<PathBuf, String> {
    let root = env::var_os("LOCALAPPDATA")
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
        .ok_or("无法找到当前用户的本地应用数据目录")?;
    let path = root.join("MouseDraw-Rust");
    fs::create_dir_all(&path).map_err(|e| format!("无法创建工作目录，{e}"))?;
    Ok(path)
}

fn attach(app: &mut App, window: &Window) -> Result<(), String> {
    let display = window.display_handle().map_err(|e| e.to_string())?;
    let handle = window.window_handle().map_err(|e| e.to_string())?;
    let size = window.inner_size();
    // SAFETY: Desk owns the window on the rendering thread, and detaches the
    // surface in exiting/Drop before allowing Window to be destroyed.
    unsafe {
        app.attach(
            display.as_raw(),
            handle.as_raw(),
            size.width,
            size.height,
            window.scale_factor() as f32,
        )
    }
}

// Only the hosted debug window probe records these static checkpoints.
// Do not log file names, documents, native input or user-visible messages.
#[cfg(debug_assertions)]
fn checkpoint(stage: &str) {
    use std::io::Write;
    if env::var("GITHUB_ACTIONS").as_deref() != Ok("true")
        || env::var("RUNNER_ENVIRONMENT").as_deref() != Ok("github-hosted")
        || env::var("PREVIEW_BUILD").as_deref() != Ok("workspace")
    {
        return;
    }
    if let Some(root) = env::var_os("LOCALAPPDATA")
        && let Ok(mut log) = fs::OpenOptions::new().create(true).append(true)
            .open(PathBuf::from(root).join("shutdown.txt"))
    {
        let _ = writeln!(log, "{stage}");
    }
}

#[cfg(not(debug_assertions))]
fn checkpoint(_: &'static str) {}

pub fn run() -> Result<(), String> {
    #[cfg(debug_assertions)]
    if env::var("GITHUB_ACTIONS").as_deref() == Ok("true")
        && env::var("RUNNER_ENVIRONMENT").as_deref() == Ok("github-hosted")
        && env::var("PREVIEW_BUILD").as_deref() == Ok("workspace")
    {
        let default = std::panic::take_hook();
        std::panic::set_hook(Box::new(move |info| {
            // Keep only a Rust source basename and line. Never log payloads.
            if let Some(at) = info.location() {
                let file = at.file().rsplit(['/', '\\']).next().unwrap_or("?");
                checkpoint(&format!("panic {file} at {}:{}", at.line(), at.column()));
            }
            default(info);
        }));
    }
    let event_loop = EventLoop::<WorkReady>::with_user_event()
        .build()
        .map_err(|e| e.to_string())?;
    let proxy = event_loop.create_proxy();
    let display = event_loop.create_proxy();
    let rate_probe = metrics::RateProbe::new(move |id, rate| {
        display.send_event(WorkReady::Rate(id, rate)).is_ok()
    });
    let wake = Arc::new(Wake::default());
    let producer = Arc::clone(&wake);
    let root = data_dir()?;
    let private = root.with_file_name("MouseDraw-Rust-Device");
    let mut app = App::new(root, false, system_font());
    app.set_vault(mousedraw_vault::Vault::windows(private));
    app.set_waker(Arc::new(move || {
        if producer.notify() {
            // The event loop may already have exited during shutdown.
            let _ = proxy.send_event(WorkReady::Output);
        }
    }));
    let mut desk = Desk {
        app,
        editors:Default::default(),
        wake,
        contact: event_loop.create_proxy(),
        rate_probe,
        window: None,
        closing: None,
        attached: false,
        error: None,
        native_input: false,
        mouse: Pointer {
            id: native::MOUSE_ID,
            source: Source::Mouse,
            phase: Phase::Hover,
            x: 0.0,
            y: 0.0,
            pressure: 0.0,
            time_us: 0,
            buttons: 0,
            tilt_x: 0.0,
            tilt_y: 0.0,
            azimuth: 0.0,
        },
        samples: Vec::with_capacity(64),
        modifiers: egui::Modifiers::default(),
        ime_session: 0,
        monitor: None,
        refresh_mhz: None,
        memory: metrics::MemoryProbe::new(),
        visible: true,
        focused: true,
        redraw: Redraw::default(),
        next_frame: None,
        paused_writes: None,
        next_rate_check: Instant::now(),
        next_memory_check: Instant::now(),
        restore_attempts: 0,
    };
    checkpoint("run");
    event_loop.run_app(&mut desk).map_err(|e| e.to_string())?;
    checkpoint("loop-ended");
    let result = desk.error.take().map_or(Ok(()), Err);
    drop(desk);
    checkpoint("desk-dropped");
    result
}

struct Desk {
    app: App,
    editors:[Option<Companion>;2],
    wake: Arc<Wake>,
    contact: EventLoopProxy<WorkReady>,
    rate_probe: metrics::RateProbe,
    window: Option<Window>,
    closing: Option<(WindowId, Instant)>,
    attached: bool,
    error: Option<String>,
    native_input: bool,
    mouse: Pointer,
    samples: Vec<native::Record>,
    modifiers: egui::Modifiers,
    ime_session: u32,
    monitor: Option<MonitorHandle>,
    refresh_mhz: Option<u32>,
    memory: metrics::MemoryProbe,
    visible: bool,
    focused: bool,
    redraw: Redraw,
    next_frame: Option<Instant>,
    paused_writes: Option<(Instant, Instant)>,
    next_rate_check: Instant,
    next_memory_check: Instant,
    restore_attempts: u32,
}

/// The process stores an explicit choice for this session only. A project
/// never supplies an executable, command line or shell script.
struct Companion{
    path:PathBuf,
    len:u64,
    modified:std::time::SystemTime,
}
impl Companion{
    fn load(path:PathBuf)->Option<Self>{
        if !path.is_absolute()||!path.extension()?.to_str()?.eq_ignore_ascii_case("exe"){return None;}
        let m=fs::symlink_metadata(&path).ok()?;
        if !m.is_file(){return None;}
        Some(Self{path,len:m.len(),modified:m.modified().ok()?})
    }
    fn unchanged(&self)->bool{
        Self::load(self.path.clone()).is_some_and(|f|f.len==self.len&&f.modified==self.modified)
    }
}
fn open_companion(window:&Window,editors:&mut [Option<Companion>;2],path:&Path,editor:u8,choose:bool)->Result<(),String>{
    let title=match editor{0=>"Photoshop",1=>"CLIP STUDIO PAINT",_=>return Err("请选择图像编辑器".into())};
    if !path.is_absolute()||!path.is_file()||
        !path.extension().and_then(|e|e.to_str()).is_some_and(|e|e.eq_ignore_ascii_case("psd")||e.eq_ignore_ascii_case("psb")){
        return Err("未找到当前工程的分层交换文件".into());
    }
    let slot=&mut editors[editor as usize];
    if choose||slot.as_ref().is_none_or(|f|!f.unchanged()){
        let Some(app)=FileDialog::new().set_parent(window).set_title(format!("选择 {title} 应用程序"))
            .add_filter("Windows 应用程序",&["exe"]).pick_file() else{return Ok(());};
        *slot=Some(Companion::load(app).ok_or("请选择有效的应用程序")?);
    }
    let app=slot.as_ref().ok_or("未选择应用程序")?;
    let parent=app.path.parent().ok_or("应用程序目录无效")?;
    Command::new(&app.path).current_dir(parent).arg(path).spawn().map(drop)
        .map_err(|e|format!("无法在 {title} 中打开分层副本，{e}"))
}

impl Desk {
    fn start(&mut self, event_loop: &ActiveEventLoop) -> Result<(), String> {
        // The absolute high-frequency mouse history is captured at WM_MOUSEMOVE.
        // Do not also splice unaccelerated device deltas into document coordinates.
        event_loop.listen_device_events(DeviceEvents::Never);
        let attrs = Window::default_attributes()
            .with_title(concat!("MouseDraw  ", env!("CARGO_PKG_VERSION")))
            .with_visible(false)
            .with_decorations(false)
            .with_maximized(true)
            .with_inner_size(LogicalSize::new(1280, 820))
            .with_min_inner_size(LogicalSize::new(480, 320));
        let window = event_loop.create_window(attrs).map_err(|e| e.to_string())?;
        if let RawWindowHandle::Win32(handle) =
            window.window_handle().map_err(|e| e.to_string())?.as_raw()
        {
            let contact = self.contact.clone();
            self.app.set_image_clipboard(std::sync::Arc::new(
                crate::clipboard::Images::new(handle.hwnd.get())
            ));
            self.native_input = native::install(handle.hwnd.get() as *mut _, move || {
                let _ = contact.send_event(WorkReady::Contact);
            });
        }
        if !self.native_input {
            window.set_decorations(true);
            self.app.event(Event::Status(
                "Windows Ink 初始化失败，正在使用标准输入".into(),
            ));
        }
        self.app.event(frame_status(&window));
        self.window = Some(window);
        self.connect()?;
        self.refresh(true);
        self.app.event(Event::Resume);
        self.memory_check(Instant::now());
        for path in env::args_os()
            .skip(1)
            .map(PathBuf::from)
            .filter(|p| p.is_file())
        {
            self.app.event(Event::Open(path));
        }
        if let Some(window) = &self.window {
            window.set_visible(true);
        }
        self.request_frame();
        Ok(())
    }

    fn connect(&mut self) -> Result<(), String> {
        let window = self.window.as_ref().ok_or("缺少绘画窗口")?;
        let result = attach(&mut self.app, window);
        self.attached = result.is_ok();
        self.update_contact();
        result
    }

    fn disconnect(&mut self) {
        // A true loss of focus or window lifetime also ends a contact
        // retained during a previous surface reconstruction.
        self.app.detach();
        self.attached = false;
        self.update_contact();
    }

    fn update_contact(&self) {
        if self.native_input {
            native::enable_contact(self.attached && self.visible && self.focused && !self.app.window_limited());
        }
    }

    fn request_frame(&mut self) {
        if self.visible && self.restore_attempts == 0 && !self.app.window_limited() {
            self.queue_redraw();
        }
    }

    fn queue_redraw(&mut self) {
        if !matches!(self.redraw, Redraw::Pending(_))
            && let Some(window) = &self.window
            && self.redraw.request(Instant::now())
        {
            window.request_redraw();
        }
    }

    fn damaged(&self) -> bool {
        let Some(handle) = self.window.as_ref().and_then(|w| w.window_handle().ok()) else {
            return true;
        };
        let RawWindowHandle::Win32(handle) = handle.as_raw() else { return true; };
        native::damaged(handle.hwnd.get() as *mut _)
    }

    fn refresh(&mut self, force: bool) {
        if !self.visible || !self.focused {
            self.monitor = None;
            self.rate_probe.invalidate();
            return;
        }
        let now = Instant::now();
        let retry = now + Duration::from_millis(3500);
        let Some(monitor) = self.window.as_ref().and_then(Window::current_monitor) else {
            self.monitor = None;
            self.next_rate_check = retry;
            self.rate_probe.invalidate();
            return;
        };
        if !force && self.monitor.as_ref() == Some(&monitor) {
            if now < self.next_rate_check {
                return;
            }
            if self.rate_probe.busy() {
                self.next_rate_check = retry;
                return;
            }
        }
        self.next_rate_check = retry;
        self.rate_probe.request(monitor.clone());
        self.monitor = Some(monitor);
    }

    fn memory_check(&mut self, now: Instant) {
        if now >= self.next_memory_check {
            self.next_memory_check = now + Duration::from_secs(2);
            if let Some(event) = self.memory.poll() {
                self.app.event(event);
            }
            if let Some(event) = metrics::power_saver() {
                self.app.event(event);
            }
        }
    }

    fn drain(&mut self, painting: bool) -> bool {
        if !self.native_input {
            return false;
        }
        if painting {
            // Reset before handing the current batch to the app. Contact
            // received during this frame belongs to the following frame.
            native::begin_frame();
        }
        let changed = native::drain(&mut self.samples);
        if changed {
            self.refresh(true);
        }
        if changed || !self.samples.is_empty() {
            let received=Instant::now();
            let (qpc,tick)=native::receipt();
            let count = self.samples.len();
            #[cfg(debug_assertions)]
            if count > 4 { checkpoint("batch"); }
            let terminal = (13..=48).contains(&count)
                && self.samples.split_last().is_some_and(|(end, rest)| {
                    let native::Record::Pointer(up,_) = end else { return false; };
                    up.phase == Phase::Up && matches!(up.source, Source::Pen | Source::Eraser)
                        && rest.iter().all(|r|matches!(r, native::Record::Pointer(p,_)
                            if p.id==up.id && p.source==up.source && p.phase==Phase::Move))
                });
            let history = if terminal { self.app.begin_lift_batch(count) }
                else { self.app.begin_pointer_batch(count) };
            for record in self.samples.drain(..) {
                match record {
                    native::Record::Pointer(p,stamp) => {
                        #[cfg(debug_assertions)]
                        match p.phase {
                            Phase::Down => checkpoint("down"),
                            Phase::Up => checkpoint("up"),
                            _ => (),
                        }
                        if p.source==Source::Mouse {self.mouse=p;}
                        if matches!(p.phase,Phase::Down|Phase::Move|Phase::Up)
                            && let Some((age,coarse))=stamp.age(qpc,tick)
                            && let Some(at)=received.checked_sub(age)
                        {
                            self.app.input_delivery(age,coarse);
                            self.app.pointer_at(p,at);
                        }else{
                            self.app.event(Event::Pointer(p));
                        }
                    }
                    native::Record::Interrupted => {
                        self.mouse.buttons = 0;
                        self.mouse.pressure = 0.0;
                        self.app.event(Event::Interrupted);
                    }
                }
            }
            if history || !painting { self.app.end_pointer_batch(); }
            #[cfg(debug_assertions)]
            if count > 4 { checkpoint("batched"); }
            // WM_PAINT already has the complete input batch. Requesting a
            // second paint here would schedule a duplicate, often idle frame.
            if !painting {
                self.request_frame();
            }
            return true;
        }
        false
    }

    fn begin_write_checks(&mut self) {
        let now = Instant::now();
        self.paused_writes.get_or_insert((now, now));
    }

    fn poll_paused_writes(&mut self) {
        if let Some((start, due)) = self.paused_writes && Instant::now() >= due {
            self.paused_writes = self.app.service_paused_writes(start.elapsed())
                .map(|wait| (start, Instant::now() + wait));
        }
    }

    fn visibility(&mut self, visible: bool) {
        if self.visible != visible {
            self.visible = visible;
            self.redraw = Redraw::Idle;
            // A DPI-only move while occluded has no guaranteed second
            // resize event on restoration. Re-read both units together.
            if visible && self.attached && let Some(window)=self.window.as_ref() {
                let size=window.inner_size();
                if size.width!=0 && size.height!=0 {
                    self.app.resize(size.width,size.height,window.scale_factor() as f32);
                }
            }
            self.update_contact();
            self.refresh(true);
            self.app
                .event(if visible { Event::Resume } else { Event::Pause });
            if !visible {
                self.begin_write_checks();
            }
            if visible {
                self.next_memory_check = Instant::now();
                if self.restore_attempts != 0 && self.next_frame.is_none() {
                    // A retry already handed to the OS may have disappeared
                    // when the window was hidden. Preserve any future delay.
                    self.next_frame = Some(Instant::now());
                }
                self.request_frame();
            }
        }
    }

    fn draw(&mut self) {
        if !self.visible
            || (self.restore_attempts > 0 && self.next_frame.is_some_and(|t| t > Instant::now()))
        {
            return;
        }
        let now = Instant::now();
        self.memory_check(now);
        if self.focused && now >= self.next_rate_check {
            self.refresh(false);
        }
        let result = if self.attached {
            Ok(())
        } else {
            self.connect()
        }
        .and_then(|()| {
            self.wake.begin_frame();
            let before = self.app.frame_submissions();
            self.app.frame().map(|delay| (before, delay))
        });
        match result {
            Ok((before, delay)) => {
                if self.paused_writes.is_some() && before != self.app.frame_submissions() {
                    self.paused_writes = None;
                }
                self.restore_attempts = crate::cadence::remaining_attempts(
                    self.restore_attempts, before, self.app.frame_submissions(), delay,
                );
                self.next_frame = delay.and_then(|d| Instant::now().checked_add(d));
            }
            Err(error) => {
                // Keep the CPU stroke and queued samples when the same
                // window can recover with the same coordinate system.
                self.app.suspend_graphics();
                self.attached = false;
                self.update_contact();
                self.restore_attempts = self.restore_attempts.saturating_add(1);
                self.app
                    .event(Event::Status(format!("正在恢复绘画窗口，{error}")));
                if self.restore_attempts == 3 {
                    native::alert(&format!(
                        "暂时无法恢复绘画窗口。工程仍保留在内存中，程序将继续尝试恢复。\n{error}"
                    ));
                }
                self.next_frame = Some(
                    Instant::now()
                        + match self.restore_attempts {
                            1 => Duration::ZERO,
                            2 => Duration::from_millis(250),
                            _ => Duration::from_secs(2),
                        },
                );
            }
        }
    }

    fn requests(&mut self) {
        let Some(window) = self.window.as_ref() else {
            return;
        };
        let mut changed = false;
        for request in self.app.take_requests() {
            match request {
                Request::WindowLimit(limit) => {
                    if !self.app.window_limited(){continue;}
                    self.next_frame=None;
                    self.restore_attempts=0;
                    let size=window.inner_size();
                    if let Some([w,h])=crate::cadence::bounded_size([size.width,size.height],limit) {
                        native::allow_resize(true);
                        if window.fullscreen().is_some(){window.set_fullscreen(None);}
                        if window.is_maximized(){window.set_maximized(false);}
                        window.set_max_inner_size(Some(PhysicalSize::new(limit,limit)));
                        let _=window.request_inner_size(PhysicalSize::new(w,h));
                    }
                    // Some backends report success synchronously while
                    // others defer Resized. Never loop on the rejected size.
                    let actual=window.inner_size();
                    if actual.width!=0 && actual.height!=0 {
                        if actual.width.max(actual.height)<=limit {
                            self.app.resize(actual.width,actual.height,window.scale_factor() as f32);
                            self.app.event(Event::Status(format!("已将窗口缩至图形设备上限 {limit} 像素以内，画纸尺寸不变")));
                        }else{
                            native::alert(&format!("窗口超过图形设备上限。请将窗口宽高缩小到 {limit} 像素以内，原工程仍在内存中。"));
                        }
                    }
                    self.app.event(frame_status(window));
                    self.update_contact();
                }
                Request::Window(op) => {
                    match op {
                        WindowOp::Cursor(icon) => {
                            cursor(window, icon);
                            continue;
                        }
                        WindowOp::StartDrag => {
                            let _ = window.drag_window();
                        }
                        WindowOp::Minimize => window.set_minimized(true),
                        WindowOp::ToggleMaximize => window.set_maximized(!window.is_maximized()),
                        WindowOp::ToggleFullscreen => {
                            let next = window
                                .fullscreen()
                                .is_none()
                                .then(|| Fullscreen::Borderless(window.current_monitor()));
                            native::allow_resize(next.is_none());
                            window.set_fullscreen(next);
                        }
                    }
                    self.app.event(frame_status(window));
                }
                Request::PickDirectory { title } => {
                    let path = FileDialog::new()
                        .set_parent(window)
                        .set_title(title)
                        .pick_folder();
                    self.app
                        .event(path.map_or(Event::OpenCancelled, Event::Open));
                }
                Request::OpenBatch => {
                    let paths=FileDialog::new().set_parent(window).set_title("选择要导入或处理的文件")
                        .add_filter("绘画工程、图像与图层样式",&["mds","mdraw","png","jpg","jpeg","webp","psd","psb","clip","ora","raw","dng","cr2","cr3","nef","arw","raf","rw2","orf","pef","tiff","tif","gif","bmp","svg","mdstyle","json","asl"])
                        .add_filter("图层样式",&["mdstyle","json","asl"])
                        .add_filter("相机原稿",mousedraw_studio::CAMERA_EXTENSIONS)
                        .add_filter("所有文件",&["*"]).pick_files().unwrap_or_default();
                    if paths.len() > 500 {
                        self.app.event(Event::BatchFiles(Vec::new()));
                        self.app.event(Event::Status("请每次选择不超过 500 个文件".into()));
                    } else {
                        self.app.event(Event::BatchFiles(paths.into_iter().filter(|path|path.is_file()).collect()));
                    }
                }
                Request::Open => {
                    let path = FileDialog::new()
                        .set_parent(window)
                        .set_title("打开工程或导入")
                        .add_filter(
                            "工程、图像、素材、笔刷和色板",
                            &[
                                "mds",
                                "mdraw",
                                "png",
                                "jpg",
                                "jpeg",
                                "webp",
                                "prbr",
                                "przp",
                                "abr",
                                "mdbrush",
                                "json","atn","mdactions","grd","pat","mdstyle","asl",
                                "zip",
                                "sut",
                                "sutg",
                                "tool",
                                "layer",
                                "psd",
                                "psb",
                                "clip",
                                "raw","dng","cr2","cr3","crw","nef","nrw","arw","sr2","srf","arq",
                                "raf","rw2","rwl","orf","ori","pef","srw","mrw","iiq","mos",
                                "3fr","fff","kdc","dcr","dcs","erf","mef","x3f","ari",
                                "cube",
                                "icc","icm",
                                "ttf","otf","ttc","otc","woff","woff2","mdtype","csh","mdshape",
                                "mdmaterial",
                                "mdmaterials",
                                "mdcollection",
                                "mdassets",
                                "mdmesh",
                                "gif",
                                "bmp",
                                "tif",
                                "tiff",
                                "ora",
                                "svg",
                                "ase",
                                "aco",
                                "act",
                                "gpl",
                                "pal",
                                "hex",
                                "txt",
                            ],
                        )
                        .add_filter(
                            "分层图像",
                            &["psd", "psb", "clip", "ora"],
                        )
                        .add_filter("相机原稿",mousedraw_studio::CAMERA_EXTENSIONS)
                        .add_filter("动作",&["mdactions","atn","json"])
                        .add_filter("图层样式",&["mdstyle","asl","json"])
                        .add_filter("液化网格",&["mdmesh","json"])
                        .add_filter("渐变和图案",&["grd","pat","json"])
                        .add_filter("颜色查找表", &["cube"])
                        .add_filter("ICC 颜色配置文件", &["icc","icm"])
                        .add_filter("字体", &["ttf","otf","ttc","otc","woff","woff2"])
                        .add_filter("文字样式", &["mdtype","json"])
                        .add_filter("形状", &["csh","svg","mdshape","json"])
                        .add_filter(
                            "色板",
                            &["ase", "aco", "act", "gpl", "pal", "json", "hex", "txt"],
                        )
                        .add_filter("所有文件", &["*"])
                        .pick_file();
                    if let Some(path) = path {
                        self.app.event(Event::Open(path));
                    } else {
                        self.app.event(Event::OpenCancelled);
                    }
                }
                Request::SaveAs { name } => {
                    let ext = Path::new(&name)
                        .extension()
                        .and_then(|s| s.to_str())
                        .unwrap_or("mds");
                    let mut dest = FileDialog::new()
                        .set_parent(window)
                        .set_title("另存为")
                        .set_file_name(&name)
                        .add_filter(ext.to_uppercase(), &[ext])
                        .save_file();
                    if let Some(path) = &mut dest
                        && path.extension().is_none()
                    {
                        path.set_extension(ext);
                    }
                    self.app.event(Event::SavePath(dest));
                }
                Request::EditPsd{path,editor,choose}=>{
                    if let Err(e)=open_companion(window,&mut self.editors,&path,editor,choose){
                        self.app.event(Event::Status(e));
                    }
                }
                Request::Share(path) => {
                    let opened = env::var_os("SystemRoot")
                        .map(|root| PathBuf::from(root).join("explorer.exe"))
                        .zip(path.parent())
                        .filter(|(_, dir)| dir.is_absolute())
                        .is_some_and(|(exe, dir)| Command::new(exe).arg(dir).spawn().is_ok());
                    if !opened {
                        self.app
                            .event(Event::Status("无法打开已导出文件的目录".into()));
                    }
                }
                Request::Copy(text) => keys::copy(&mut self.app, text),
                Request::Paste => keys::paste(&mut self.app),
                Request::ScanPairing => self.app.event(Event::Pairing(None)),
                Request::RestoreAndroid => self.app.event(Event::Status(
                    "请在原安卓设备导出旧工程副本，再打开导出的 MDS".into(),
                )),
                Request::ReleaseAndroidCopy(_) => {}
                Request::TouchPolicy { profile, palm } => native::touch_policy(profile,palm),
                Request::Keyboard { session, caret, sensitive } => {
                    // Password fields accept direct characters and paste
                    // without sending the session through a candidate UI.
                    let session = if sensitive {0} else {session};
                    if self.ime_session != session {
                        if self.ime_session != 0 {
                            window.set_ime_allowed(false);
                        }
                        if session != 0 {
                            window.set_ime_allowed(true);
                        }
                        self.ime_session = session;
                    }
                    if session != 0 {
                        let [x,y,w,h] = caret;
                        window.set_ime_cursor_area(PhysicalPosition::new(x,y),
                            PhysicalSize::new(w.max(1) as u32,h.max(1) as u32));
                    }
                    continue;
                }
                Request::Exit => {
                    // The project coordinator has already resolved any dirty
                    // tabs and outstanding saves. Release the surface first.
                    // Dropping a winit window posts its destruction message to
                    // this thread. Keep the event loop alive to dispatch it.
                    checkpoint("exit");
                    self.closing = Some((window.id(), Instant::now() + Duration::from_secs(3)));
                    self.disconnect();
                    self.visible = false;
                    self.window.take();
                    checkpoint("destroy-posted");
                    return;
                }
            }
            changed = true;
        }
        if changed {
            self.request_frame();
        }
    }

    fn basic_mouse(&mut self, phase: Phase) {
        self.mouse.phase = phase;
        self.mouse.time_us = native::now_us();
        self.mouse.pressure = if self.mouse.buttons & 1 != 0 {
            1.0
        } else {
            0.0
        };
        self.app.event(Event::Pointer(self.mouse));
        self.app.end_pointer_batch();
    }

    fn basic_button(&mut self, button: MouseButton, pressed: bool) {
        let mask = match button {
            MouseButton::Left => 1,
            MouseButton::Right => 2,
            MouseButton::Middle => 4,
            _ => return,
        };
        let previous = self.mouse.buttons;
        if pressed {
            self.mouse.buttons |= mask;
        } else {
            self.mouse.buttons &= !mask;
        }
        if self.mouse.buttons == previous {
            return;
        }
        self.basic_mouse(if self.mouse.buttons == 0 {
            Phase::Up
        } else if previous == 0 {
            Phase::Down
        } else {
            Phase::Move
        });
    }
}

impl Drop for Desk {
    fn drop(&mut self) {
        checkpoint("drop");
        self.disconnect();
        checkpoint("detached");
    }
}

impl ApplicationHandler<WorkReady> for Desk {
    fn user_event(&mut self, _: &ActiveEventLoop, event: WorkReady) {
        if self.closing.is_some() { return; }
        match event {
            WorkReady::Output => {
                if self.wake.dispatched() {
                    if self.visible && self.attached && self.restore_attempts == 0 {
                        self.app.worker_ready(|| self.wake.begin_frame());
                    }
                    self.request_frame();
                }
            }
            WorkReady::Contact => {
                let now = Instant::now();
                let action = native::contact_ready(now);
                if action == Action::Stale || !self.visible || !self.focused
                    || !self.attached || self.restore_attempts > 0
                {
                    return;
                }
                // Only catch up from a serialized winit callback, never
                // directly in a WM_POINTER/WM_MOUSEMOVE handler.
                if action == Action::Draw {
                    self.drain(true);
                    if let Some(wait) = self.redraw.cover(now) {
                        self.app.frame_wake(wait);
                    }
                    self.draw();
                } else {
                    self.drain(false);
                    self.request_frame();
                }
            }
            WorkReady::Rate(id, rate) => {
                if self.rate_probe.complete(id)
                    && self.visible && self.focused
                    && let Some(rate) = rate
                    && self.refresh_mhz != Some(rate)
                {
                    self.refresh_mhz = Some(rate);
                    if self.native_input {
                        native::refresh_rate(rate);
                    }
                    self.app.event(Event::RefreshHz(rate as f32 / 1000.0));
                    self.request_frame();
                }
            }
        }
    }

    fn resumed(&mut self, event_loop: &ActiveEventLoop) {
        if self.closing.is_some() { return; }
        if self.window.is_some() {
            self.visibility(true);
        } else if let Err(error) = self.start(event_loop) {
            self.error = Some(error);
            event_loop.exit();
        }
    }

    fn suspended(&mut self, _: &ActiveEventLoop) {
        self.drain(true);
        self.visibility(false);
        self.disconnect();
    }

    fn window_event(&mut self, event_loop: &ActiveEventLoop, id: WindowId, event: WindowEvent) {
        if let Some((owner, _)) = self.closing {
            if id == owner && matches!(event, WindowEvent::Destroyed) {
                checkpoint("destroyed");
                event_loop.exit();
            }
            return;
        }
        if !self.window.as_ref().is_some_and(|window| id == window.id()) {
            return;
        }
        if matches!(event, WindowEvent::RedrawRequested) {
            let now = Instant::now();
            let fresh = self.drain(true);
            let required = fresh || self.next_frame.is_some_and(|t| t <= now)
                || self.restore_attempts != 0
                || (matches!(self.redraw, Redraw::Covered) && self.damaged());
            if let Paint::Render(wait) = self.redraw.arrive(now, required) {
                if let Some(wait) = wait {
                    self.app.frame_wake(wait);
                }
                self.draw();
            }
            return;
        }
        self.drain(false);
        match event {
            WindowEvent::CloseRequested => {
                checkpoint("close");
                self.app.event(Event::Close);
                checkpoint("close-handled");
            }
            WindowEvent::Destroyed => {
                self.disconnect();
                event_loop.exit();
                return;
            }
            WindowEvent::Focused(focus) => {
                self.focused = focus;
                self.update_contact();
                self.refresh(true);
                if !focus {
                    self.modifiers = egui::Modifiers::default();
                    self.app.event(Event::Modifiers(self.modifiers));
                    self.mouse.buttons = 0;
                    self.mouse.pressure = 0.0;
                } else {
                    self.next_memory_check = Instant::now();
                }
                self.app.event(Event::Focus(focus));
                if !focus {
                    self.begin_write_checks();
                }
            }
            WindowEvent::Occluded(value) => self.visibility(!value),
            WindowEvent::Moved(_) => self.refresh(false),
            WindowEvent::Resized(size) => {
                if let Some(window) = &self.window {
                    self.app.event(frame_status(window));
                }
                self.visibility(size.width != 0 && size.height != 0);
                if self.visible
                    && self.attached
                    && let Some(window) = &self.window
                {
                    self.app
                        .resize(size.width, size.height, window.scale_factor() as f32);
                    self.update_contact();
                    self.refresh(false);
                }
            }
            WindowEvent::ScaleFactorChanged { scale_factor, .. } => {
                if self.visible
                    && self.attached
                    && let Some(window) = &self.window
                {
                    let size = window.inner_size();
                    self.app
                        .resize(size.width, size.height, scale_factor as f32);
                    self.update_contact();
                }
                self.refresh(false);
            }
            WindowEvent::CursorMoved {
                position: PhysicalPosition { x, y },
                ..
            } if !self.native_input => {
                self.mouse.x = x as f32;
                self.mouse.y = y as f32;
                self.basic_mouse(if self.mouse.buttons != 0 {
                    Phase::Move
                } else {
                    Phase::Hover
                });
            }
            WindowEvent::MouseInput { button, state, .. } if !self.native_input => {
                self.basic_button(button, state.is_pressed());
            }
            WindowEvent::CursorLeft { .. } if self.mouse.buttons == 0 => {
                self.basic_mouse(Phase::Leave)
            }
            WindowEvent::MouseWheel { delta, .. } => {
                let (dx, dy) = match delta {
                    MouseScrollDelta::LineDelta(dx, dy) => (dx * 36.0, dy * 36.0),
                    MouseScrollDelta::PixelDelta(p) => {
                        let dpi = self.window.as_ref().map_or(1.0, Window::scale_factor);
                        ((p.x / dpi) as f32, (p.y / dpi) as f32)
                    }
                };
                self.app.event(Event::Scroll {
                    x: self.mouse.x,
                    y: self.mouse.y,
                    dx,
                    dy,
                });
            }
            WindowEvent::Touch(touch) => {
                let phase = match touch.phase {
                    TouchPhase::Started => Phase::Down,
                    TouchPhase::Moved => Phase::Move,
                    TouchPhase::Ended => Phase::Up,
                    TouchPhase::Cancelled => Phase::Cancel,
                };
                let contact = matches!(phase, Phase::Down | Phase::Move);
                self.app.event(Event::Pointer(Pointer {
                    id: touch.id | (1 << 63),
                    phase,
                    source: Source::Finger,
                    x: touch.location.x as f32,
                    y: touch.location.y as f32,
                    pressure: if contact {
                        touch.force.map_or(1.0, |force| force.normalized() as f32)
                    } else {
                        0.0
                    },
                    tilt_x: 0.0,
                    tilt_y: 0.0,
                    azimuth: 0.0,
                    time_us: native::now_us(),
                    buttons: u32::from(contact),
                }));
                self.app.end_pointer_batch();
            }
            WindowEvent::ModifiersChanged(m) => {
                self.modifiers = keys::modifiers(m.state());
                self.app.event(Event::Modifiers(self.modifiers));
            }
            WindowEvent::KeyboardInput {
                event,
                is_synthetic,
                ..
            } => {
                if !is_synthetic || !event.state.is_pressed() {
                    keys::keyboard(&mut self.app, event, self.modifiers);
                }
            }
            WindowEvent::Ime(event) => self.app.event(Event::Ui(keys::ime(event))),
            WindowEvent::DroppedFile(path) => self.app.event(Event::Open(path)),
            _ => return,
        }
        self.request_frame();
    }

    fn about_to_wait(&mut self, event_loop: &ActiveEventLoop) {
        if self.closing.is_none() {
            self.drain(false);
            self.poll_paused_writes();
            self.requests();
        }
        if let Some((_, deadline)) = self.closing {
            if Instant::now() >= deadline {
                checkpoint("missing-destroy");
                event_loop.exit();
            } else {
                event_loop.set_control_flow(ControlFlow::WaitUntil(deadline));
            }
            return;
        }
        let control = match self.next_frame.filter(|_| self.visible) {
            Some(when) if when <= Instant::now() => {
                self.next_frame = None;
                self.queue_redraw();
                ControlFlow::Wait
            }
            Some(when) => ControlFlow::WaitUntil(when),
            None => ControlFlow::Wait,
        };
        // A minimized window does not receive paint callbacks. Check the
        // pending document workers without posting WM_PAINT or busy-waiting.
        let control = match (control, self.paused_writes) {
            (ControlFlow::Wait, Some((_, due))) => ControlFlow::WaitUntil(due),
            (ControlFlow::WaitUntil(frame), Some((_, due))) => ControlFlow::WaitUntil(due.min(frame)),
            (other, _) => other,
        };
        event_loop.set_control_flow(control);
    }

    fn exiting(&mut self, _: &ActiveEventLoop) {
        checkpoint("exiting");
        self.disconnect();
        checkpoint("exiting-complete");
    }
}
