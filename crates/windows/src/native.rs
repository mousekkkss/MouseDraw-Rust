//! Win32 messages must be decoded before the next message is retrieved.
//! The subclass owns no references to the application or its GPU surface.
//! It only appends CPU samples on the window thread. The event loop drains
//! them after dispatch, outside the re-entrant Win32 call stack.

use std::{cell::RefCell, collections::HashMap, mem, ptr, rc::Rc, sync::OnceLock, time::Instant};

use mousedraw_studio::{Phase, Pointer, Source};
use windows_sys::Win32::{
    Foundation::{HWND, LPARAM, LRESULT, POINT, RECT, WPARAM},
    Graphics::Gdi::{ClientToScreen, GetUpdateRect},
    System::{
        Performance::{QueryPerformanceCounter, QueryPerformanceFrequency},
        SystemInformation::GetTickCount64,
    },
    UI::{
        HiDpi::GetDpiForWindow,
        Input::{
            GetCurrentInputMessageSource, IMDT_PEN, IMDT_TOUCH, INPUT_MESSAGE_SOURCE,
            KeyboardAndMouse::{GMMP_USE_DISPLAY_POINTS, GetMouseMovePointsEx, MOUSEMOVEPOINT},
            Pointer::*,
            Touch::UnregisterTouchWindow,
        },
        Shell::{DefSubclassProc, RemoveWindowSubclass, SetWindowSubclass},
        WindowsAndMessaging::*,
    },
};

use crate::{
    cadence::{Action, Pulse},
    samples::{Stamp, TickAnchor, azimuth, contact_us, message_us, precise_axis, signed_axis, ticks_to_us},
};

mod digitizer;
use digitizer::{Axes, Batch, PenState};

pub const MOUSE_ID: u64 = 0;
pub(crate) enum Record {
    Pointer(Pointer,Stamp),
    Interrupted,
}

/// One QPC/tick pair for all points removed from the same native batch.
pub(crate) fn receipt()->(u64,u32) {
    // SAFETY: reading this process-independent uptime has no preconditions.
    (now_us(),unsafe { GetTickCount64() } as u32)
}
const SUBCLASS_ID: usize = 0x4d44;
const PALM_GUARD_US: u64 = 140_000;

pub fn alert(message: &str) {
    let wide = |s: &str| s.encode_utf16().chain([0]).collect::<Vec<_>>();
    let body = wide(message);
    let title = wide("MouseDraw");
    // SAFETY: both buffers are terminated and live through the modal call.
    unsafe {
        MessageBoxW(
            ptr::null_mut(),
            body.as_ptr(),
            title.as_ptr(),
            MB_OK | MB_ICONERROR,
        );
    }
}

fn frequency() -> u64 {
    static FREQUENCY: OnceLock<u64> = OnceLock::new();
    *FREQUENCY.get_or_init(|| {
        let mut hz = 0;
        // SAFETY: writable local output, QPC is available on supported Windows.
        unsafe { QueryPerformanceFrequency(&mut hz) };
        hz.max(1) as u64
    })
}

pub fn now_us() -> u64 {
    let mut ticks = 0;
    // SAFETY: writable local output.
    unsafe { QueryPerformanceCounter(&mut ticks) };
    ticks_to_us(ticks as u64, frequency())
}

#[derive(Clone, Copy)]
struct Clock {
    now_us: u64,
    now_ms: u32,
}

impl Clock {
    fn capture(anchor: &mut TickAnchor) -> Self {
        let now = now_us();
        // SAFETY: GetTickCount64 has no preconditions.
        let now_ms = unsafe { GetTickCount64() } as u32;
        Self {
            now_us: anchor.align(now, now_ms),
            now_ms,
        }
    }

    fn sample(self, info: &POINTER_INFO) -> u64 {
        if info.PerformanceCount != 0 {
            ticks_to_us(info.PerformanceCount, frequency())
        } else {
            message_us(self.now_us, self.now_ms, info.dwTime)
        }
    }
}

#[derive(Clone, Copy)]
struct Mapping {
    origin: POINT,
    x: Option<(i32, f64)>,
    y: Option<(i32, f64)>,
}

impl Mapping {
    fn new(hwnd: HWND, info: &POINTER_INFO) -> Self {
        let origin = client_origin(hwnd);
        // SAFETY: RECT is a plain coordinate record. The device is supplied
        // by the current pointer packet and may disappear between messages.
        unsafe {
            let mut device: RECT = mem::zeroed();
            let mut monitor: RECT = mem::zeroed();
            if GetPointerDeviceRects(info.sourceDevice, &mut device, &mut monitor) != 0 {
                let dx = f64::from(device.right) - f64::from(device.left);
                let dy = f64::from(device.bottom) - f64::from(device.top);
                if dx > 0.0 && dy > 0.0 {
                    let sx = (f64::from(monitor.right) - f64::from(monitor.left)) / dx;
                    let sy = (f64::from(monitor.bottom) - f64::from(monitor.top)) / dy;
                    return Self {
                        origin,
                        x: Some((monitor.left, sx)),
                        y: Some((monitor.top, sy)),
                    };
                }
            }
        }
        Self {
            origin,
            x: None,
            y: None,
        }
    }

    fn point(self, info: &POINTER_INFO) -> (f32, f32) {
        // Raw coordinates exclude Windows prediction. The prediction path in
        // the painting engine is strictly a display overlay.
        let raw = info.ptPixelLocationRaw;
        let metric = info.ptHimetricLocationRaw;
        (
            (precise_axis(raw.x, metric.x, self.x) - f64::from(self.origin.x)) as f32,
            (precise_axis(raw.y, metric.y, self.y) - f64::from(self.origin.y)) as f32,
        )
    }
}

fn client_origin(hwnd: HWND) -> POINT {
    let mut origin = POINT { x: 0, y: 0 };
    // SAFETY: invoked during dispatch on the owning thread with a live HWND.
    unsafe { ClientToScreen(hwnd, &mut origin) };
    origin
}

#[derive(Default)]
struct Input {
    notify: Option<Rc<dyn Fn()>>,
    pulse: Pulse,
    pending: Vec<Record>,
    contacts: HashMap<u64, Pointer>,
    pens: Vec<POINTER_PEN_INFO>,
    fingers: Vec<POINTER_TOUCH_INFO>,
    mouse: Option<MouseAnchor>,
    mouse_owner: u32,
    pen: PenState,
    anchor: TickAnchor,
    display_changed: bool,
}

thread_local! {
    static INPUT: RefCell<Input> = RefCell::new(Input::default());
    static RESIZABLE: std::cell::Cell<bool> = const {std::cell::Cell::new(true)};
}

pub fn allow_resize(allow: bool) {
    RESIZABLE.set(allow);
}

fn edge_handle(hwnd: HWND, cursor: LPARAM) -> Option<LRESULT> {
    let x = cursor as i16 as i32;
    let y = (cursor >> 16) as i16 as i32;
    // SAFETY: the HWND lives through this synchronous hit test. These calls
    // only query its bounds. The signed cursor coordinates include monitor offsets.
    let (r, edge) = unsafe {
        let mut r: RECT = mem::zeroed();
        if IsZoomed(hwnd) != 0 || GetWindowRect(hwnd, &mut r) == 0 {
            return None;
        }
        (r, GetSystemMetrics(SM_CXSIZEFRAME).clamp(5, 12))
    };
    if x < r.left || y < r.top || x >= r.right || y >= r.bottom {
        return None;
    }
    let h = if x < r.left + edge {
        -1
    } else if x >= r.right - edge {
        1
    } else {
        0
    };
    let v = if y < r.top + edge {
        -1
    } else if y >= r.bottom - edge {
        1
    } else {
        0
    };
    let area = match (h, v) {
        (-1, -1) => HTTOPLEFT,
        (1, -1) => HTTOPRIGHT,
        (-1, 1) => HTBOTTOMLEFT,
        (1, 1) => HTBOTTOMRIGHT,
        (0, -1) => HTTOP,
        (0, 1) => HTBOTTOM,
        (-1, 0) => HTLEFT,
        (1, 0) => HTRIGHT,
        _ => return None,
    };
    Some(area as LRESULT)
}

pub fn drain(queue: &mut Vec<Record>) -> bool {
    INPUT.with_borrow_mut(|input| {
        queue.clear();
        mem::swap(&mut input.pending, queue);
        mem::take(&mut input.display_changed)
    })
}

pub fn enable_contact(enabled: bool) {
    INPUT.with_borrow_mut(|input| input.pulse.enable(enabled));
}

pub fn touch_policy(profile:u8,palm:bool) {
    INPUT.with_borrow_mut(|input| input.pen.touch_policy(profile,palm));
}

pub fn refresh_rate(mhz: u32) {
    INPUT.with_borrow_mut(|input| input.pulse.rate(mhz));
}

pub fn begin_frame() {
    INPUT.with_borrow_mut(|input| input.pulse.begin_frame());
}

pub fn contact_ready(now: Instant) -> Action {
    INPUT.with_borrow_mut(|input| input.pulse.dispatch(now))
}

pub fn damaged(hwnd: HWND) -> bool {
    // SAFETY: queried in the owning window's WM_PAINT. No output buffer
    // or background erase, so an exposure is preserved without re-entry.
    unsafe { GetUpdateRect(hwnd, ptr::null_mut(), 0) != 0 }
}

/// Install only on our own winit window, on the creating thread.
pub fn install(hwnd: HWND, notify: impl Fn() + 'static) -> bool {
    INPUT.with_borrow_mut(|input| {
        input.pen.reset_device();
        *input = Input {pen:mem::take(&mut input.pen),..Input::default()};
    });
    // SAFETY: the callback is a static function and keeps no pointer to Rust
    // state. WM_NCDESTROY removes it before Windows can reuse the handle.
    unsafe {
        if SetWindowSubclass(hwnd, Some(input_proc), SUBCLASS_ID, 0) == 0 {
            return false;
        }
        // Winit enables legacy WM_TOUCH on some tablets, which can prevent
        // WM_POINTER delivery. A WM_TOUCH fallback remains in the event loop.
        UnregisterTouchWindow(hwnd);
    }
    INPUT.with_borrow_mut(|input| input.notify = Some(Rc::new(notify)));
    true
}

unsafe extern "system" fn input_proc(
    hwnd: HWND,
    msg: u32,
    w: WPARAM,
    l: LPARAM,
    id: usize,
    _: usize,
) -> LRESULT {
    if msg == WM_NCHITTEST
        && RESIZABLE.try_with(|s| s.get()).unwrap_or(false)
        && let Some(edge) = edge_handle(hwnd, l)
    {
        return edge;
    }
    if msg == WM_NCDESTROY {
        // SAFETY: remove this precise callback during final destruction.
        unsafe { RemoveWindowSubclass(hwnd, Some(input_proc), id) };
    }
    // A nested dispatch can happen during window activation. Never borrow
    // the input state across DefSubclassProc or unwind through a Win32 frame.
    let (handled, post) = INPUT
        .try_with(|input| {
            let mut input = input.try_borrow_mut().ok()?;
            if msg == WM_NCDESTROY {
                input.notify = None;
                input.pulse.enable(false);
            }
            let start = input.pending.len();
            let handled = input.message(hwnd, msg, w, l);
            let contact = input.pending.get(start..).is_some_and(|new| {
                new.iter().any(|record| match record {
                    Record::Pointer(p, _) => matches!(
                        p.phase, Phase::Down | Phase::Move | Phase::Up | Phase::Cancel
                    ),
                    Record::Interrupted => true,
                })
            });
            let post = if contact && input.pulse.contact(Instant::now()) {
                input.notify.clone()
            } else {
                None
            };
            Some((handled, post))
        })
        .ok()
        .flatten()
        .unwrap_or_default();
    // The callback only posts a winit user event. There is no draw, send
    // to another window procedure, or outstanding RefCell borrow here.
    if let Some(post) = post {
        post();
    }
    if handled {
        return 0;
    }
    // SAFETY: pass the original message and arguments on to winit.
    unsafe { DefSubclassProc(hwnd, msg, w, l) }
}

fn promoted(extra: usize) -> bool {
    // MI_WP_SIGNATURE, applied by Windows to pen/touch-promoted mouse input.
    extra & 0xffff_ff00 == 0xff51_5700
}

fn promoted_mouse() -> bool {
    // SAFETY: query the source of the current message on its dispatch
    // thread. The output is a Win32 record containing two integer enums.
    unsafe {
        if promoted(GetMessageExtraInfo() as usize) {
            return true;
        }
        let mut source: INPUT_MESSAGE_SOURCE = mem::zeroed();
        GetCurrentInputMessageSource(&mut source) != 0
            && matches!(source.deviceType, IMDT_PEN | IMDT_TOUCH)
    }
}

fn push(pending: &mut Vec<Record>, contacts: &mut HashMap<u64, Pointer>, mut p: Pointer, stamp:Stamp) {
    if let Some(prev) = contacts.get(&p.id) {
        p.time_us = contact_us(prev.time_us,p.time_us);
        // Some digitizers clear the inverted/eraser bits before reporting
        // pen-up. The contact identity must survive through the final packet.
        if p.phase != Phase::Down {
            p.source = prev.source;
        }
    }
    match p.phase {
        Phase::Down | Phase::Move => {
            contacts.insert(p.id, p);
        }
        Phase::Up | Phase::Cancel | Phase::Leave => {
            contacts.remove(&p.id);
        }
        Phase::Hover => {}
    }
    pending.push(Record::Pointer(p,stamp));
}

impl Input {
    fn interrupt(&mut self, id: Option<u64>) {
        if !self.contacts.is_empty() && id.is_none_or(|id| self.contacts.contains_key(&id)) {
            self.contacts.clear();
            self.pen.reset_history();
            self.mouse = None;
            self.mouse_owner = 0;
            self.pending.push(Record::Interrupted);
        }
    }

    fn message(&mut self, hwnd: HWND, msg: u32, w: WPARAM, l: LPARAM) -> bool {
        let id = (w & 0xffff) as u32;
        match msg {
            WM_POINTERDOWN | WM_POINTERUPDATE | WM_POINTERUP | WM_POINTERENTER
            | WM_POINTERLEAVE => {
                return self.pointer(hwnd, id, msg);
            }
            WM_POINTERCAPTURECHANGED => self.interrupt(Some(u64::from(id))),
            WM_DISPLAYCHANGE => self.display_changed = true,
            WM_CAPTURECHANGED => {
                self.interrupt(Some(MOUSE_ID));
                self.mouse = None;
                self.mouse_owner = 0;
            }
            WM_KILLFOCUS => {
                // Winit sends Focus(false), which finalizes the real samples.
                // A synthetic cancellation here would discard the whole stroke.
                self.contacts.clear();
                self.mouse = None;
                self.mouse_owner = 0;
                self.pen.reset_device();
                self.anchor = TickAnchor::default();
            }
            WM_CANCELMODE => self.interrupt(None),
            WM_MOUSEMOVE | WM_LBUTTONDOWN | WM_LBUTTONUP | WM_RBUTTONDOWN | WM_RBUTTONUP
            | WM_MBUTTONDOWN | WM_MBUTTONUP | WM_LBUTTONDBLCLK | WM_RBUTTONDBLCLK
            | WM_MBUTTONDBLCLK => {
                if promoted_mouse() {
                    return true;
                }
                self.mouse(hwnd, msg, w, l);
                // Keep winit's activation, mouse capture and cursor tracking.
            }
            _ => {}
        }
        false
    }

    fn pointer(&mut self, hwnd: HWND, id: u32, msg: u32) -> bool {
        // SAFETY: all Win32 pointer structures contain scalar fields and
        // opaque handles. Each output pointer is valid for its stated count.
        let mut current: POINTER_INFO = unsafe { mem::zeroed() };
        if unsafe { GetPointerInfo(id, &mut current) } == 0 {
            if matches!(msg, WM_POINTERUP | WM_POINTERLEAVE) {
                self.interrupt(Some(u64::from(id)));
            }
            return false;
        }
        if !matches!(current.pointerType, PT_PEN | PT_TOUCH) {
            return false;
        }
        if self.pen.stale_hover(msg, &current) {
            return true;
        }
        // A coalesced non-contact head may still own undelivered contact
        // rows. Leave the active sample high-water mark in place until
        // those rows have been decoded. Explicit UP/CANCEL stay terminal.
        let resume_hover = msg == WM_POINTERUPDATE && current.pointerType == PT_PEN
            && current.pointerFlags & (POINTER_FLAG_INCONTACT|POINTER_FLAG_UP|POINTER_FLAG_CANCELED|POINTER_FLAG_DOWN)==0
            && self.contacts.contains_key(&u64::from(id));
        if !resume_hover && current.pointerFlags & POINTER_FLAG_CANCELED == 0
            && (msg == WM_POINTERLEAVE
                || (msg == WM_POINTERUPDATE
                    && current.pointerFlags & (POINTER_FLAG_INCONTACT | POINTER_FLAG_UP) == 0))
        {
            // A missing lift must not leave the tool drawing after hover
            // resumes. A real CANCELED packet is handled per contact below.
            self.interrupt(Some(u64::from(id)));
        }
        let batch = Batch {
            mapping: Mapping::new(hwnd, &current),
            clock: Clock::capture(&mut self.anchor),
            msg,
            // SAFETY: the subclass dispatches on this window's owning thread.
            dpi: if current.pointerType == PT_TOUCH {
                match unsafe { GetDpiForWindow(hwnd) } {
                    0 => 96,
                    dpi => dpi,
                }
            } else { 96 },
        };
        let count = if matches!(msg, WM_POINTERUPDATE | WM_POINTERUP)
            && self.contacts.contains_key(&u64::from(id))
        {
            current.historyCount.max(1)
        } else {
            1
        };
        if current.pointerType == PT_PEN {
            let rows = history_or_current(
                &mut self.pens,
                count,
                // SAFETY: the slice contains the requested number of writable
                // records and Windows reports the number of available inputs.
                |n, rows| unsafe { GetPointerPenInfoHistory(id, n, rows.as_mut_ptr()) != 0 },
                // SAFETY: a valid, writable single output packet.
                |row| unsafe { GetPointerPenInfo(id, row) != 0 },
            );
            if resume_hover {
                let head=self.pen.before_hover(batch,&current,rows,&mut self.pending,&mut self.contacts);
                self.interrupt(Some(u64::from(id)));
                self.pen.history(batch,&current,head.as_slice(),&mut self.pending,&mut self.contacts);
            } else {
                self.pen.history(batch, &current, rows, &mut self.pending, &mut self.contacts);
            }
        } else {
            let rows = history_or_current(
                &mut self.fingers,
                count,
                // SAFETY: the slice is sized for every packet Windows may write.
                |n, rows| unsafe { GetPointerTouchInfoHistory(id, n, rows.as_mut_ptr()) != 0 },
                // SAFETY: a valid, writable single output packet.
                |row| unsafe { GetPointerTouchInfo(id, row) != 0 },
            );
            self.pen
                .history(batch, &current, rows, &mut self.pending, &mut self.contacts);
        }
        true
    }

    fn mouse(&mut self, hwnd: HWND, msg: u32, w: WPARAM, l: LPARAM) {
        // MK_LBUTTON, MK_RBUTTON and MK_MBUTTON are 1, 2 and 16.
        let buttons = (w as u32 & 3) | ((w as u32 & 16) >> 2);
        if msg == WM_MOUSEMOVE && self.mouse_owner != 0 && buttons & self.mouse_owner == 0 {
            self.interrupt(Some(MOUSE_ID));
            return;
        }
        let Some(phase) = mouse_step(&mut self.mouse_owner, msg, buttons) else {
            return;
        };
        let buttons = if phase == Phase::Up { 0 } else { buttons };
        let x = l as i16 as i32;
        let y = (l >> 16) as i16 as i32;
        let origin = client_origin(hwnd);
        let clock = Clock::capture(&mut self.anchor);
        let current = MOUSEMOVEPOINT {
            x: x.saturating_add(origin.x),
            y: y.saturating_add(origin.y),
            // SAFETY: read the posting time of the current window message.
            time: unsafe { GetMessageTime() } as u32,
            dwExtraInfo: 0,
        };
        let point = |x, y, ms,phase,buttons| Pointer {
            id: MOUSE_ID,
            phase,
            source: Source::Mouse,
            x: x as f32,
            y: y as f32,
            time_us: message_us(clock.now_us, clock.now_ms, ms),
            buttons,
            pressure: if buttons & 1 != 0 { 1.0 } else { 0.0 },
            tilt_x: 0.0,
            tilt_y: 0.0,
            azimuth: 0.0,
        };
        if (msg == WM_MOUSEMOVE && phase == Phase::Move || phase == Phase::Up)
            && let Some(prev) = self.mouse
        {
            // Recover the coalesced absolute path between dispatched points.
            // Raw relative deltas would ignore the user's OS acceleration.
            let mut history = [current; 64];
            let query = MOUSEMOVEPOINT {
                x: current.x & 0xffff,
                y: current.y & 0xffff,
                ..current
            };
            // SAFETY: history holds exactly 64 writable MOUSEMOVEPOINTs.
            let count = unsafe {
                GetMouseMovePointsEx(
                    mem::size_of::<MOUSEMOVEPOINT>() as u32,
                    &query,
                    history.as_mut_ptr(),
                    64,
                    GMMP_USE_DISPLAY_POINTS,
                )
            };
            if (2..=64).contains(&count) {
                let rows=verified(&history[..count as usize],prev,current,phase==Phase::Up);
                for h in rows.iter().rev() {
                    let hx = signed_axis(h.x, current.x).saturating_sub(origin.x);
                    let hy = signed_axis(h.y, current.y).saturating_sub(origin.y);
                    push(&mut self.pending, &mut self.contacts,
                         point(hx,hy,h.time,Phase::Move,prev.buttons),Stamp::Tick(h.time));
                }
            }
        }
        self.mouse = (buttons != 0).then_some(MouseAnchor{at:current,buttons,movement:msg==WM_MOUSEMOVE});
        push(
            &mut self.pending,
            &mut self.contacts,
            point(x, y, current.time,phase,buttons),
            Stamp::Tick(current.time),
        );
    }
}

// Only the button that began a stroke owns it. A second held button must
// not continue painting past the first release, and a stray button-up
// following capture loss must never be interpreted as a new press.
fn mouse_step(owner: &mut u32, msg: u32, buttons: u32) -> Option<Phase> {
    let pressed = match msg {
        WM_LBUTTONDOWN | WM_LBUTTONDBLCLK => 1,
        WM_RBUTTONDOWN | WM_RBUTTONDBLCLK => 2,
        WM_MBUTTONDOWN | WM_MBUTTONDBLCLK => 4,
        _ => 0,
    };
    if *owner == 0 {
        if pressed & buttons != 0 {
            *owner = pressed;
            Some(Phase::Down)
        } else {
            (msg == WM_MOUSEMOVE && buttons == 0).then_some(Phase::Hover)
        }
    } else if *owner & buttons == 0 {
        *owner = 0;
        Some(Phase::Up)
    } else {
        Some(Phase::Move)
    }
}

fn same_point(a: MOUSEMOVEPOINT, b: MOUSEMOVEPOINT) -> bool {
    a.time == b.time && ((a.x ^ b.x) | (a.y ^ b.y)) & 0xffff == 0
}

#[derive(Clone,Copy)]
struct MouseAnchor {
    at:MOUSEMOVEPOINT,
    buttons:u32,
    movement:bool,
}

/// The absolute movement history is system-wide. Recover only the span
/// owned by this capture. A final button release needs both endpoints,
/// since it may have no corresponding entry in the movement ring at all.
fn verified(history:&[MOUSEMOVEPOINT],previous:MouseAnchor,current:MOUSEMOVEPOINT,
            release:bool)->&[MOUSEMOVEPOINT] {
    let [head,second,..]=history else{return &[];};
    if !same_point(*head,current) || promoted(head.dwExtraInfo)
        || (current.time.wrapping_sub(second.time) as i32)<0
        || (current.time.wrapping_sub(previous.at.time) as i32)<0
    {
        return &[];
    }
    let candidates=&history[1..];
    let rows=between(candidates,previous.at);
    let boundary=candidates.get(rows.len());
    if boundary.is_some_and(|p|!promoted(p.dwExtraInfo)&&same_point(*p,previous.at)){
        return rows;
    }
    // Button messages are not always in the ring. Accept strictly newer
    // positions only for the initial short span or an entirely newer ring.
    if release || current.time.wrapping_sub(previous.at.time)>48
        || previous.movement && !(history.len()==64 && rows.len()==63)
        || boundary.is_some_and(|p|promoted(p.dwExtraInfo)
            || (p.time.wrapping_sub(previous.at.time)as i32)>0)
    {
        return &[];
    }
    rows
}

// A button-down need not have a corresponding entry in the movement
// history. Never replay earlier hover points from the same millisecond.
fn between(history: &[MOUSEMOVEPOINT], previous: MOUSEMOVEPOINT) -> &[MOUSEMOVEPOINT] {
    let mut certain = 0;
    for (i, point) in history.iter().enumerate() {
        let elapsed = point.time.wrapping_sub(previous.time) as i32;
        if elapsed < 0
            || promoted(point.dwExtraInfo)
            || (i > 0 && (history[i - 1].time.wrapping_sub(point.time) as i32) < 0)
        {
            break;
        }
        if elapsed > 0 {
            certain = i + 1;
        } else if same_point(previous, *point) {
            return &history[..i];
        }
    }
    &history[..certain]
}

/// History includes the current point, newest first. Windows can report a
/// larger count than fits in the array, in which case it fills the available
/// rows with the newest packets. Bound even a broken driver's allocation.
/// Re-fetch the actual pen/touch metadata if the history call itself failed.
fn history_or_current<T: Packet>(
    rows: &mut Vec<T>,
    count: u32,
    history: impl FnOnce(&mut u32, &mut [T]) -> bool,
    current: impl FnOnce(&mut T) -> bool,
) -> &[T] {
    let count = count.clamp(1, 16_384);
    let mut n = count;
    if count > 1 && prepare(rows, count) && history(&mut n, &mut rows[..count as usize]) && n > 0 {
        &rows[..n.min(count) as usize]
    } else if prepare(rows, 1) && current(&mut rows[0]) {
        &rows[..1]
    } else {
        &[]
    }
}

// Only the two Win32 POD packet arrays are accepted. The Windows API writes
// every entry returned in the reported sample count.
fn prepare<T: Packet>(rows: &mut Vec<T>, count: u32) -> bool {
    let n = count as usize;
    if n > rows.len() {
        if rows.try_reserve(n - rows.len()).is_err() {
            return false;
        }
        rows.resize_with(n, T::empty);
    }
    true
}

trait Packet {
    fn empty() -> Self;
    fn info(&self) -> &POINTER_INFO;
    fn axes(&self) -> Axes;
}

impl Packet for POINTER_PEN_INFO {
    fn info(&self) -> &POINTER_INFO {
        &self.pointerInfo
    }
    fn axes(&self) -> Axes {
        Axes::pen(self)
    }
    fn empty() -> Self {
        // SAFETY: only scalar fields and nullable handles.
        unsafe { mem::zeroed() }
    }
}

impl Packet for POINTER_TOUCH_INFO {
    fn info(&self) -> &POINTER_INFO {
        &self.pointerInfo
    }
    fn axes(&self) -> Axes {
        Axes::touch(self)
    }
    fn empty() -> Self {
        // SAFETY: only scalar fields and nullable handles.
        unsafe { mem::zeroed() }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample(phase: Phase, source: Source) -> Pointer {
        Pointer {
            id: 7,
            phase,
            source,
            x: 32.5,
            y: 9.25,
            pressure: 0.73,
            tilt_x: 0.3,
            tilt_y: 0.0,
            azimuth: 0.0,
            time_us: 900,
            buttons: 1,
        }
    }

    #[test]
    fn eraser_keeps_identity_through_lift() {
        let mut input = Input::default();
        for p in [
            sample(Phase::Down, Source::Eraser),
            sample(Phase::Move, Source::Eraser),
            sample(Phase::Up, Source::Pen),
        ] {
            push(&mut input.pending, &mut input.contacts, p,Stamp::Counter(p.time_us));
        }
        assert!(input.contacts.is_empty());
        input.interrupt(Some(7));
        assert_eq!(input.pending.len(), 3);
        for e in &input.pending {
            let Record::Pointer(p, stamp) = e else {
                panic!("unexpected interruption")
            };
            assert_eq!(p.source, Source::Eraser);
            assert_eq!(p.time_us, 900);
            assert_eq!(*stamp, Stamp::Counter(900));
        }
    }

    #[test]
    fn packet_order_and_queue_age_are_independent_of_contact_clock_clamping() {
        let mut input=Input::default();
        for (i,time) in [900,900,881,901,1026].into_iter().enumerate() {
            let mut p=sample(if i==0 {Phase::Down} else if i==4 {Phase::Up} else {Phase::Move},Source::Pen);
            p.time_us=time;
            p.x+=i as f32*0.125;
            push(&mut input.pending,&mut input.contacts,p,Stamp::Counter(time));
        }
        assert_eq!(input.pending.len(),5);
        for (i,e) in input.pending.iter().enumerate() {
            let Record::Pointer(p,stamp)=e else {panic!("unexpected interruption")};
            assert_eq!(p.x,32.5+i as f32*0.125);
            assert_eq!(p.time_us,[900,900,900,901,1026][i]);
            let age=[300,300,319,299,174][i];
            assert_eq!(stamp.age(1200,0),Some((std::time::Duration::from_micros(age),false)));
        }
    }

    #[test]
    fn capture_loss_is_ordered_once_after_real_samples() {
        let mut input = Input::default();
        push(
            &mut input.pending,
            &mut input.contacts,
            sample(Phase::Down, Source::Pen),
            Stamp::Tick(1),
        );
        input.interrupt(Some(99));
        input.interrupt(Some(7));
        input.interrupt(None);
        assert!(matches!(
            input.pending.as_slice(),
            [Record::Pointer(..), Record::Interrupted]
        ));
        assert!(input.contacts.is_empty());
    }

    #[test]
    fn mouse_history_honors_stroke_boundaries_and_touch_promotion() {
        let point = |x, time| MOUSEMOVEPOINT {
            x,
            y: 9,
            time,
            dwExtraInfo: 0,
        };
        let history = [point(13, 100), point(12, 99), point(11, 99), point(10, 99)];
        assert_eq!(between(&history, point(11, 99)).len(), 2);
        assert_eq!(between(&history, point(7, 99)).len(), 1);
        assert!(promoted(0xff51_5780));
        assert!(!promoted(0));
        assert_eq!(between(&[point(19, 0)], point(18, u32::MAX)).len(), 1);
    }

    #[test]
    fn mouse_history_rejects_old_promotions_and_nonchronological_tails() {
        let mut path = [MOUSEMOVEPOINT {
            x: 5,
            y: -3,
            time: 12,
            dwExtraInfo: 0,
        }; 3];
        let mut start = path[0];
        start.time = 8;
        path[1].time = 10;
        path[2].time = 11;
        assert_eq!(between(&path, start).len(), 2);
        path[1].dwExtraInfo = 0xff51_5700;
        assert_eq!(between(&path, start).len(), 1);
        let wrapped = MOUSEMOVEPOINT { y: 65533, ..start };
        assert!(same_point(start, wrapped));
        assert!(!same_point(wrapped, path[0]));
    }

    #[test]
    fn verified_mouse_history_requires_a_real_span_through_lift() {
        let point=|x,time|MOUSEMOVEPOINT{x,y:100,time,dwExtraInfo:0};
        let a=point(3,u32::MAX-1);
        let b=point(4,u32::MAX);
        let c=point(5,0);
        let end=point(6,0);
        let prev=MouseAnchor{at:a,buttons:1,movement:true};
        let path=[end,c,b,a];
        let rows=verified(&path,prev,end,true);
        assert_eq!(rows.iter().rev().map(|p|p.x).collect::<Vec<_>>(),[4,5]);
        assert!(verified(&path[..3],prev,end,true).is_empty());
        assert!(verified(&path[..3],prev,end,false).is_empty());
        assert!(verified(&path,prev,point(6,1),true).is_empty());
        let first=MouseAnchor{movement:false,..prev};
        assert_eq!(verified(&path[..3],first,end,false).len(),2);
        assert!(verified(&path[..3],first,end,true).is_empty());
        let untrusted=MOUSEMOVEPOINT{dwExtraInfo:0xff51_5780,..b};
        assert!(verified(&[end,c,untrusted,a],first,end,false).is_empty());
        assert!(verified(&[end,b,c,a],first,end,false).is_empty());
    }

    #[test]
    fn only_fully_overwritten_fresh_mouse_history_can_replace_a_missing_move_anchor() {
        let point=|x,time|MOUSEMOVEPOINT{x,y:9,time,dwExtraInfo:0};
        let prev=MouseAnchor{at:point(12,90),buttons:1,movement:true};
        let ring:[MOUSEMOVEPOINT;64]=std::array::from_fn(|i|point(400-i as i32,100-(i/8)as u32));
        assert_eq!(verified(&ring,prev,ring[0],false).len(),63);
        assert!(verified(&ring[..63],prev,ring[0],false).is_empty());
        assert!(verified(&ring,prev,ring[0],true).is_empty());
        let delayed=MouseAnchor{at:point(12,50),..prev};
        assert!(verified(&ring,delayed,ring[0],false).is_empty());
        let abandoned=MouseAnchor{movement:false,..delayed};
        assert!(verified(&ring,abandoned,ring[0],false).is_empty());
    }

    #[test]
    fn a_single_tick_mouse_roundtrip_is_kept_if_both_endpoints_are_identifiable(){
        let a=MOUSEMOVEPOINT{x:-3,y:7,time:44,dwExtraInfo:0};
        let b=MOUSEMOVEPOINT{x:-5,..a};
        let end=MOUSEMOVEPOINT{x:65533,..a};
        let prev=MouseAnchor{at:a,buttons:1,movement:true};
        let runs=[end,b,a];
        assert_eq!(verified(&runs,prev,end,false).len(),1);
        assert!(verified(&runs[..2],prev,end,false).is_empty());
    }

    #[test]
    fn chord_does_not_paint_after_the_original_button_is_released() {
        let mut owner = 0;
        assert_eq!(mouse_step(&mut owner, WM_LBUTTONDOWN, 1), Some(Phase::Down));
        assert_eq!(mouse_step(&mut owner, WM_RBUTTONDOWN, 3), Some(Phase::Move));
        assert_eq!(mouse_step(&mut owner, WM_LBUTTONUP, 2), Some(Phase::Up));
        assert_eq!(mouse_step(&mut owner, WM_MOUSEMOVE, 2), None);
        assert_eq!(mouse_step(&mut owner, WM_RBUTTONUP, 0), None);
        assert_eq!(mouse_step(&mut owner, WM_MOUSEMOVE, 0), Some(Phase::Hover));
    }

    #[test]
    fn history_failure_retries_the_pressure_and_barrel_packet() {
        let mut packets = Vec::<POINTER_PEN_INFO>::new();
        let rows = history_or_current(
            &mut packets,
            8,
            |_, _| false,
            |pen| {
                pen.penMask = PEN_MASK_PRESSURE;
                pen.pressure = 419;
                pen.penFlags = PEN_FLAG_BARREL;
                true
            },
        );
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].pressure, 419);
        assert_eq!(rows[0].penFlags, PEN_FLAG_BARREL);
    }

    #[test]
    fn more_history_than_announced_preserves_the_newest_complete_prefix() {
        let mut packets = Vec::<POINTER_PEN_INFO>::new();
        let rows = history_or_current(
            &mut packets,
            2,
            |n, rows| {
                *n = 3;
                rows[0].pressure = 600;
                rows[1].pressure = 420;
                true
            },
            |_| panic!("current entry already included"),
        );
        let chronological: Vec<_> = rows.iter().rev().map(|p| p.pressure).collect();
        assert_eq!(chronological, [420, 600]);
    }
}
