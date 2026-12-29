//! Win32 messages must be decoded before the next message is retrieved.
//! The subclass owns no references to the application or its GPU surface.
//! It only appends CPU samples on the window thread. The event loop drains
//! them after dispatch, outside the re-entrant Win32 call stack.

use std::{cell::RefCell, collections::HashMap, mem, ptr, sync::OnceLock};

use mousedraw_studio::{Event, Phase, Pointer, Source};
use windows_sys::Win32::{
    Foundation::{HWND, LPARAM, LRESULT, POINT, RECT, WPARAM},
    Graphics::Gdi::ClientToScreen,
    System::{
        Performance::{QueryPerformanceCounter, QueryPerformanceFrequency},
        SystemInformation::{GetTickCount64, GlobalMemoryStatusEx, MEMORYSTATUSEX},
    },
    UI::{
        Input::{
            KeyboardAndMouse::{GMMP_USE_DISPLAY_POINTS, GetMouseMovePointsEx, MOUSEMOVEPOINT},
            Pointer::*,
            Touch::UnregisterTouchWindow,
        },
        Shell::{DefSubclassProc, RemoveWindowSubclass, SetWindowSubclass},
        WindowsAndMessaging::*,
    },
};

use crate::samples::{azimuth, message_us, precise_axis, signed_axis, ticks_to_us};

pub const MOUSE_ID: u64 = 0;
const SUBCLASS_ID: usize = 0x4d44;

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

pub fn under_pressure() -> bool {
    // SAFETY: GlobalMemoryStatusEx expects a size-prefixed output record.
    unsafe {
        let mut info = mem::zeroed::<MEMORYSTATUSEX>();
        info.dwLength = mem::size_of_val(&info) as u32;
        GlobalMemoryStatusEx(&mut info) != 0
            && (info.dwMemoryLoad >= 90 || info.ullAvailPhys < 512 * 1024 * 1024)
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
    fn capture() -> Self {
        Self {
            now_us: now_us(),
            // SAFETY: GetTickCount64 has no preconditions.
            now_ms: unsafe { GetTickCount64() } as u32,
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
    pending: Vec<Event>,
    contacts: HashMap<u64, Pointer>,
    pens: Vec<POINTER_PEN_INFO>,
    fingers: Vec<POINTER_TOUCH_INFO>,
    mouse: Option<MOUSEMOVEPOINT>,
    display_changed: bool,
}

thread_local! {
    static INPUT: RefCell<Input> = RefCell::new(Input::default());
}

pub fn drain(queue: &mut Vec<Event>) -> bool {
    INPUT.with_borrow_mut(|input| {
        queue.clear();
        mem::swap(&mut input.pending, queue);
        mem::take(&mut input.display_changed)
    })
}

/// Install only on our own winit window, on the creating thread.
pub fn install(hwnd: HWND) -> bool {
    INPUT.with_borrow_mut(|input| *input = Input::default());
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
    if msg == WM_NCDESTROY {
        // SAFETY: remove this precise callback during final destruction.
        unsafe { RemoveWindowSubclass(hwnd, Some(input_proc), id) };
    }
    // A nested dispatch can happen during window activation. Never borrow
    // the input state across DefSubclassProc or unwind through a Win32 frame.
    let handled = INPUT
        .try_with(|input| {
            input
                .try_borrow_mut()
                .is_ok_and(|mut input| input.message(hwnd, msg, w, l))
        })
        .unwrap_or(false);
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

fn push(pending: &mut Vec<Event>, contacts: &mut HashMap<u64, Pointer>, mut p: Pointer) {
    if let Some(prev) = contacts.get(&p.id) {
        p.time_us = p.time_us.max(prev.time_us.saturating_add(1));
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
    pending.push(Event::Pointer(p));
}

impl Input {
    fn interrupt(&mut self, id: Option<u64>) {
        if !self.contacts.is_empty() && id.is_none_or(|id| self.contacts.contains_key(&id)) {
            self.contacts.clear();
            self.mouse = None;
            self.pending.push(Event::Interrupted);
        }
    }

    fn message(&mut self, hwnd: HWND, msg: u32, w: WPARAM, l: LPARAM) -> bool {
        let id = (w & 0xffff) as u32;
        match msg {
            WM_POINTERDOWN | WM_POINTERUPDATE | WM_POINTERUP | WM_POINTERENTER => {
                return self.pointer(hwnd, id, msg);
            }
            WM_POINTERLEAVE => {
                if !self.contacts.contains_key(&u64::from(id)) {
                    return self.pointer(hwnd, id, msg);
                }
            }
            WM_POINTERCAPTURECHANGED => self.interrupt(Some(u64::from(id))),
            WM_DISPLAYCHANGE => self.display_changed = true,
            WM_CAPTURECHANGED => {
                self.interrupt(Some(MOUSE_ID));
                self.mouse = None;
            }
            WM_KILLFOCUS => {
                // Winit sends Focus(false), which finalizes the real samples.
                // A synthetic cancellation here would discard the whole stroke.
                self.contacts.clear();
                self.mouse = None;
            }
            WM_CANCELMODE => self.interrupt(None),
            WM_MOUSEMOVE | WM_LBUTTONDOWN | WM_LBUTTONUP | WM_RBUTTONDOWN | WM_RBUTTONUP
            | WM_MBUTTONDOWN | WM_MBUTTONUP | WM_LBUTTONDBLCLK | WM_RBUTTONDBLCLK
            | WM_MBUTTONDBLCLK => {
                // SAFETY: reads metadata from this thread's current message.
                if promoted(unsafe { GetMessageExtraInfo() } as usize) {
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
            if msg == WM_POINTERUP {
                self.interrupt(Some(u64::from(id)));
            }
            return false;
        }
        if !matches!(current.pointerType, PT_PEN | PT_TOUCH) {
            return false;
        }
        let mapping = Mapping::new(hwnd, &current);
        let clock = Clock::capture();
        let count = if msg == WM_POINTERUPDATE {
            current.historyCount.max(1)
        } else {
            1
        };
        let pending = &mut self.pending;
        let contacts = &mut self.contacts;
        let mut add =
            |info: &POINTER_INFO, source, strength: Option<u32>, barrel, tx: f32, ty: f32| {
                let flags = info.pointerFlags;
                let contact = flags & POINTER_FLAG_INCONTACT != 0;
                let phase = if flags & POINTER_FLAG_CANCELED != 0 {
                    Phase::Cancel
                } else if msg == WM_POINTERLEAVE {
                    Phase::Leave
                } else if msg == WM_POINTERENTER {
                    Phase::Hover
                } else if flags & POINTER_FLAG_DOWN != 0 || msg == WM_POINTERDOWN {
                    Phase::Down
                } else if flags & POINTER_FLAG_UP != 0 || msg == WM_POINTERUP {
                    Phase::Up
                } else if contact {
                    Phase::Move
                } else {
                    Phase::Hover
                };
                let (x, y) = mapping.point(info);
                let second = barrel || flags & POINTER_FLAG_SECONDBUTTON != 0;
                let third = flags & POINTER_FLAG_THIRDBUTTON != 0;
                let buttons =
                    u32::from(contact) | (u32::from(second) << 1) | (u32::from(third) << 3);
                let p = Pointer {
                    id: u64::from(info.pointerId),
                    phase,
                    source,
                    x,
                    y,
                    pressure: if contact {
                        strength.unwrap_or(1024).min(1024) as f32 / 1024.0
                    } else {
                        0.0
                    },
                    tilt_x: tx,
                    tilt_y: ty,
                    azimuth: azimuth(tx, ty),
                    time_us: clock.sample(info),
                    buttons,
                };
                push(pending, contacts, p);
            };
        if current.pointerType == PT_PEN {
            let rows = &mut self.pens;
            // Reserve storage once and reuse it across packets. Win32 history
            // includes the current sample and returns newest first.
            if prepare(rows, count) {
                let mut n = count;
                // SAFETY: the array contains at least count initialized rows.
                let ok = unsafe {
                    if count == 1 {
                        GetPointerPenInfo(id, rows.as_mut_ptr())
                    } else {
                        GetPointerPenInfoHistory(id, &mut n, rows.as_mut_ptr())
                    }
                };
                if ok != 0 && n > 0 && n <= count {
                    for pen in rows[..n as usize].iter().rev() {
                        let source = if pen.penFlags & (PEN_FLAG_INVERTED | PEN_FLAG_ERASER) != 0 {
                            Source::Eraser
                        } else {
                            Source::Pen
                        };
                        let tilt = |flag, angle: i32| {
                            if pen.penMask & flag != 0 {
                                (angle.clamp(-90, 90) as f32).to_radians()
                            } else {
                                0.0
                            }
                        };
                        add(
                            &pen.pointerInfo,
                            source,
                            (pen.penMask & PEN_MASK_PRESSURE != 0).then_some(pen.pressure),
                            pen.penFlags & PEN_FLAG_BARREL != 0,
                            tilt(PEN_MASK_TILT_X, pen.tiltX),
                            tilt(PEN_MASK_TILT_Y, pen.tiltY),
                        );
                    }
                    return true;
                }
            }
            add(&current, Source::Pen, None, false, 0.0, 0.0);
        } else {
            let rows = &mut self.fingers;
            if prepare(rows, count) {
                let mut n = count;
                // SAFETY: the array contains at least count initialized rows.
                let ok = unsafe {
                    if count == 1 {
                        GetPointerTouchInfo(id, rows.as_mut_ptr())
                    } else {
                        GetPointerTouchInfoHistory(id, &mut n, rows.as_mut_ptr())
                    }
                };
                if ok != 0 && n > 0 && n <= count {
                    for touch in rows[..n as usize].iter().rev() {
                        add(
                            &touch.pointerInfo,
                            Source::Finger,
                            (touch.touchMask & TOUCH_MASK_PRESSURE != 0).then_some(touch.pressure),
                            false,
                            0.0,
                            0.0,
                        );
                    }
                    return true;
                }
            }
            add(&current, Source::Finger, None, false, 0.0, 0.0);
        }
        true
    }

    fn mouse(&mut self, hwnd: HWND, msg: u32, w: WPARAM, l: LPARAM) {
        let old = self.contacts.get(&MOUSE_ID).map_or(0, |p| p.buttons);
        // MK_LBUTTON, MK_RBUTTON and MK_MBUTTON are 1, 2 and 16.
        let buttons = (w as u32 & 3) | ((w as u32 & 16) >> 2);
        if msg == WM_MOUSEMOVE && old != 0 && buttons == 0 {
            self.interrupt(Some(MOUSE_ID));
            return;
        }
        let phase = match msg {
            WM_MOUSEMOVE if old == 0 => Phase::Hover,
            WM_MOUSEMOVE => Phase::Move,
            _ if buttons != 0 && old == 0 => Phase::Down,
            _ if buttons != 0 => Phase::Move,
            _ => Phase::Up,
        };
        let x = l as i16 as i32;
        let y = (l >> 16) as i16 as i32;
        let origin = client_origin(hwnd);
        let clock = Clock::capture();
        let current = MOUSEMOVEPOINT {
            x: x.saturating_add(origin.x),
            y: y.saturating_add(origin.y),
            // SAFETY: read the posting time of the current window message.
            time: unsafe { GetMessageTime() } as u32,
            dwExtraInfo: 0,
        };
        let point = |x, y, ms| Pointer {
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
        if phase == Phase::Move
            && msg == WM_MOUSEMOVE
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
                for h in between(&history[1..count as usize], prev).iter().rev() {
                    let hx = signed_axis(h.x, current.x).saturating_sub(origin.x);
                    let hy = signed_axis(h.y, current.y).saturating_sub(origin.y);
                    push(&mut self.pending, &mut self.contacts, point(hx, hy, h.time));
                }
            }
        }
        self.mouse = (buttons != 0).then_some(current);
        push(
            &mut self.pending,
            &mut self.contacts,
            point(x, y, current.time),
        );
    }
}

// A button-down need not have a corresponding entry in the movement
// history. Never replay earlier hover points from the same millisecond.
fn between(history: &[MOUSEMOVEPOINT], previous: MOUSEMOVEPOINT) -> &[MOUSEMOVEPOINT] {
    let mut certain = 0;
    for (i, point) in history.iter().enumerate() {
        let elapsed = point.time.wrapping_sub(previous.time) as i32;
        if elapsed < 0 || promoted(point.dwExtraInfo) {
            break;
        }
        if elapsed > 0 {
            certain = i + 1;
        } else if (previous.x ^ point.x) & 0xffff == 0 && (previous.y ^ point.y) & 0xffff == 0 {
            return &history[..i];
        }
    }
    &history[..certain]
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
}

impl Packet for POINTER_PEN_INFO {
    fn empty() -> Self {
        // SAFETY: only scalar fields and nullable handles.
        unsafe { mem::zeroed() }
    }
}

impl Packet for POINTER_TOUCH_INFO {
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
            push(&mut input.pending, &mut input.contacts, p);
        }
        assert!(input.contacts.is_empty());
        input.interrupt(Some(7));
        assert_eq!(input.pending.len(), 3);
        for (i, e) in input.pending.iter().enumerate() {
            let Event::Pointer(p) = e else {
                panic!("unexpected interruption")
            };
            assert_eq!(p.source, Source::Eraser);
            assert_eq!(p.time_us, 900 + i as u64);
        }
    }

    #[test]
    fn capture_loss_is_ordered_once_after_real_samples() {
        let mut input = Input::default();
        push(
            &mut input.pending,
            &mut input.contacts,
            sample(Phase::Down, Source::Pen),
        );
        input.interrupt(Some(99));
        input.interrupt(Some(7));
        input.interrupt(None);
        assert!(matches!(
            input.pending.as_slice(),
            [Event::Pointer(_), Event::Interrupted]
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
}
