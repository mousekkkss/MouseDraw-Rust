use crate::{keys, packet, wake::Wake};
use jni::JNIEnv;
use jni::objects::{JByteBuffer, JObject, JString, JValue};
use jni::sys::{jboolean, jfloat, jint, jlong, jobject};
use mousedraw_studio::{App, Event, Phase, Pointer, Request, Source};
use raw_window_handle::{AndroidDisplayHandle, AndroidNdkWindowHandle};
use std::cell::RefCell;
use std::ffi::c_void;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::PathBuf;
use std::ptr::NonNull;
use std::sync::Arc;

#[link(name = "android")]
unsafe extern "C" {
    fn ANativeWindow_fromSurface(env: *mut jni::sys::JNIEnv, surface: jobject) -> *mut c_void;
    fn ANativeWindow_release(window: *mut c_void);
}

/// Owns exactly one NDK reference, including on attach failure or unwinding.
struct Window(NonNull<c_void>);

impl Drop for Window {
    fn drop(&mut self) {
        // SAFETY: the only constructor adopts a reference from fromSurface.
        unsafe { ANativeWindow_release(self.0.as_ptr()) }
    }
}

struct Session {
    // The desk and any associated GPU surfaces must drop before the NDK reference.
    app: App,
    window: Option<Window>,
    wake: Arc<Wake>,
}

impl Session {
    fn detach(&mut self, retry: bool) {
        if retry {
            self.app.suspend_graphics();
        } else {
            // A destroyed Surface terminates a retry even if no native
            // reference remains after an unsuccessful acquisition.
            self.app.detach();
        }
        self.window = None;
    }
}

thread_local! {
    static SESSION: RefCell<Option<Session>> = const { RefCell::new(None) };
}

fn on_desk<T>(callback: impl FnOnce(&mut Session) -> Result<T, String>) -> Result<T, String> {
    SESSION.with(|slot| {
        let mut active = slot.try_borrow_mut().map_err(|_| "重复进入绘画线程")?;
        callback(active.as_mut().ok_or("绘画线程尚未就绪")?)
    })
}

fn checked<T: Default>(
    mut env: JNIEnv<'_>,
    body: impl FnOnce(&mut JNIEnv<'_>) -> Result<T, String>,
) -> T {
    let result = catch_unwind(AssertUnwindSafe(|| body(&mut env)));
    let message = match result {
        Ok(Ok(value)) => return value,
        Ok(Err(message)) => message,
        Err(_) => "工作台发生异常，请保留恢复副本".to_owned(),
    };
    if !env.exception_check().unwrap_or(true) {
        let _ = env.throw_new("java/lang/IllegalStateException", message);
    }
    T::default()
}

fn string(env: &mut JNIEnv<'_>, text: &JString<'_>) -> Result<String, String> {
    env.get_string(text)
        .map(Into::into)
        .map_err(|_| "无法读取平台文字".to_owned())
}

fn dispatch(env: &mut JNIEnv<'_>, host: &JObject<'_>, app: &mut App) -> Result<(), String> {
    for request in app.take_requests() {
        let (kind, text) = match request {
            Request::Window(mousedraw_studio::WindowOp::ToggleFullscreen) => (15, String::new()),
            Request::Window(_) => continue,
            Request::WindowLimit(limit) => (14,limit.to_string()),
            Request::Open | Request::PickDirectory { .. } => (0, String::new()),
            Request::SaveAs { name } => (1, name),
            Request::Share(path) | Request::EditPsd{path,..} => (2, path.to_string_lossy().into_owned()),
            Request::Copy(text) => (3, text),
            Request::Paste => (4, String::new()),
            Request::Exit => (5, String::new()),
            Request::Keyboard { session: 0, .. } => (7, String::new()),
            Request::Keyboard { session, sensitive: true, .. } => (10, session.to_string()),
            Request::Keyboard { session, .. } => (6, session.to_string()),
            Request::EditorLine { session, top, height } => (16, format!("{session}:{top}:{height}")),
            Request::ScanPairing => (8, String::new()),
            Request::OpenBatch => (9, String::new()),
            Request::RestoreAndroid => (11, String::new()),
            Request::ReleaseAndroidCopy(path) => (12, path.to_string_lossy().into_owned()),
            Request::TouchPolicy { profile, palm } => (13, (profile.min(2) * 2 + u8::from(palm)).to_string()),
        };
        let arg = env.new_string(text).map_err(|_| "平台请求过大")?;
        env.call_method(
            host,
            "request",
            "(ILjava/lang/String;)V",
            &[JValue::Int(kind), JValue::Object(arg.as_ref())],
        )
        .map_err(|_| "无法发送平台请求")?;
        env.delete_local_ref(arg).map_err(|_| "无法释放平台请求")?;
    }
    Ok(())
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_studio_mousedraw_rust_RenderLoop_create(
    env: JNIEnv<'_>,
    _host: JObject<'_>,
    directory: JString<'_>,
    vault_root: JString<'_>,
    vault_provider: JObject<'_>,
) -> jint {
    checked(env, |env| {
        let root = PathBuf::from(string(env, &directory)?);
        let font = [
            "/system/fonts/NotoSansCJK-Regular.ttc",
            "/system/fonts/NotoSansSC-Regular.otf",
            "/system/fonts/NotoSansCJKsc-Regular.otf",
            "/system/fonts/DroidSansFallback.ttf",
        ]
        .iter()
        .find_map(|path| std::fs::read(path).ok());
        let wake = Wake::new().map_err(|_| "无法创建绘画通知通道")?;
        let mut app = App::new(root, true, font);
        // Failure to bind secure storage must not prevent offline drawing.
        if let Ok(path) = string(env, &vault_root)
            && !path.is_empty()
            && let Ok(vm) = env.get_java_vm()
            && let Ok(global) = env.new_global_ref(&vault_provider)
        {
            app.set_vault(mousedraw_vault::Vault::android(path.into(),vm,global));
        } else if env.exception_check().unwrap_or(false) {
            let _ = env.exception_clear();
        }
        app.set_waker(wake.callback());
        let reader = wake.reader();
        SESSION.with(|slot| {
            slot.replace(Some(Session {
                app,
                window: None,
                wake,
            }))
        });
        Ok(reader)
    })
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_studio_mousedraw_rust_RenderLoop_consumeWake(
    env: JNIEnv<'_>,
    _host: JObject<'_>,
) -> jint {
    checked(env, |_| {
        on_desk(|session| {
            let Session { app, window, wake } = session;
            let consumed = wake.consume_ready(|| {
                // Same owner as frame(). Refill the two bounded ink slots
                // before vsync, without creating a sample, polling other
                // jobs, finishing the last stroke or acquiring a surface.
                if window.is_some() {
                    // consume_ready already rearmed the native descriptor.
                    app.worker_ready(|| {});
                }
            })
                .map_err(|_| "无法接收后台更新".to_owned())?;
            // A previously held frame may also have been cancelled by a
            // geometry or memory barrier. Let Java clear its old wait.
            Ok(if !consumed { 0 } else if app.frame_pending() && !app.frame_ready() { 1 } else { 2 })
        })
    })
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_studio_mousedraw_rust_RenderLoop_attach(
    env: JNIEnv<'_>,
    _host: JObject<'_>,
    surface: JObject<'_>,
    width: jint,
    height: jint,
    scale: jfloat,
) {
    checked(env, |env| {
        on_desk(|session| {
            if session.window.is_some() {
                session.detach(false);
            }
            // SAFETY: SurfaceHolder.Callback keeps this Android Surface alive
            // until the rendering looper acknowledges the detach barrier.
            let raw = unsafe { ANativeWindow_fromSurface(env.get_raw(), surface.as_raw()) };
            let window = Window(NonNull::new(raw).ok_or("画布窗口不可用")?);
            let display = AndroidDisplayHandle::new();
            let handle = AndroidNdkWindowHandle::new(window.0);
            session.window = Some(window);
            // SAFETY: the retained window outlives the wgpu surface.
            let attached = unsafe {
                session.app.attach(
                    display.into(),
                    handle.into(),
                    width.max(1) as u32,
                    height.max(1) as u32,
                    scale.max(0.5),
                )
            };
            if attached.is_err() {
                // App::attach keeps the sample log across failed retries and
                // does not install a display on error.
                session.window = None;
            }
            attached
        })
    });
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_studio_mousedraw_rust_RenderLoop_resize(
    env: JNIEnv<'_>,
    _host: JObject<'_>,
    width: jint,
    height: jint,
    scale: jfloat,
) {
    checked(env, |_| {
        on_desk(|session| {
            session
                .app
                .resize(width.max(0) as u32, height.max(0) as u32, scale.max(0.5));
            Ok(())
        })
    });
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_studio_mousedraw_rust_RenderLoop_detach(
    env: JNIEnv<'_>,
    _host: JObject<'_>,
    retry: jboolean,
) {
    checked(env, |_| {
        SESSION.with(|slot| {
            if let Some(session) = slot.borrow_mut().as_mut() {
                session.detach(retry != 0);
            }
        });
        Ok(())
    });
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_studio_mousedraw_rust_RenderLoop_pausedWrites(
    env: JNIEnv<'_>,
    _host: JObject<'_>,
    elapsed_ms: jlong,
) -> jlong {
    checked(env, |_| {
        on_desk(|session| {
            let age = std::time::Duration::from_millis(elapsed_ms.max(0) as u64);
            // No UI dispatch or attached Surface is needed to finish the
            // immutable snapshots already owned by the project's writers.
            Ok(session.app.service_paused_writes(age)
                .map_or(0, |wait| wait.as_millis().max(1) as jlong))
        })
    })
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_studio_mousedraw_rust_RenderLoop_destroy(
    env: JNIEnv<'_>,
    _host: JObject<'_>,
) {
    checked(env, |_| {
        SESSION.with(|slot| {
            if let Some(mut session) = slot.take() {
                session.detach(false);
            }
        });
        Ok(())
    });
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_studio_mousedraw_rust_RenderLoop_frame(
    env: JNIEnv<'_>,
    host: JObject<'_>,
    wake_delay_ns: jlong,
) -> jlong {
    checked(env, |env| {
        on_desk(|session| {
            // A watchdog can arrive before an unrelated worker's socket
            // callback. Leave that byte for consumeWake until the texture
            // is ready, otherwise this check cannot service the ink slot.
            if session.app.frame_pending() && !session.app.frame_ready() {
                return Ok(crate::frame::PENDING);
            }
            if !session.app.frame_pending() && let Ok(ns) = u64::try_from(wake_delay_ns) {
                session.app.frame_wake(std::time::Duration::from_nanos(ns));
            }
            session.wake.begin_frame().map_err(|_| "无法接收后台更新")?;
            let before = session.app.frame_submissions();
            let delay = session.app.frame()?;
            let submitted = session.app.frame_submissions() != before;
            dispatch(env, &host, &mut session.app)?;
            if session.app.frame_pending() { return Ok(crate::frame::PENDING); }
            Ok(crate::frame::reply(submitted, delay))
        })
    })
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_studio_mousedraw_rust_RenderLoop_points(
    env: JNIEnv<'_>,
    host: JObject<'_>,
    buffer: JByteBuffer<'_>,
    length: jint,
    received_ns: jlong,
) {
    let received = std::time::Instant::now();
    checked(env, |env| {
        let capacity = env
            .get_direct_buffer_capacity(&buffer)
            .map_err(|_| "笔迹缓冲区无效")?;
        let used = length as usize;
        if used > capacity || !used.is_multiple_of(packet::STRIDE) {
            return Err("笔迹缓冲区长度无效".to_owned());
        }
        let start = env
            .get_direct_buffer_address(&buffer)
            .map_err(|_| "笔迹缓冲区不可用")?;
        // SAFETY: the direct buffer is a local JNI reference for the entire
        // call. PointerStream recycles it only when this invocation returns.
        let bytes = unsafe { std::slice::from_raw_parts(start, used) };
        on_desk(|session| {
            if packet::ends_in_lift(bytes) {
                session.app.begin_lift_batch(used / packet::STRIDE);
            } else {
                session.app.begin_pointer_batch(used / packet::STRIDE);
            }
            for row in bytes.chunks_exact(packet::STRIDE) {
                let Some(point) = packet::decode(row) else {
                    continue;
                };
                let phase = match point.phase {
                    0 => Phase::Down,
                    1 => Phase::Move,
                    2 => Phase::Up,
                    3 => Phase::Cancel,
                    4 => Phase::Hover,
                    _ => Phase::Leave,
                };
                let source = match point.source {
                    0 => Source::Pen,
                    1 => Source::Eraser,
                    2 => Source::Mouse,
                    _ => Source::Finger,
                };
                let pointer = Pointer {
                    id: point.id,
                    phase,
                    source,
                    x: point.x,
                    y: point.y,
                    pressure: point.pressure,
                    tilt_x: point.tilt_x,
                    tilt_y: point.tilt_y,
                    azimuth: point.azimuth,
                    time_us: point.time_us,
                    buttons: point.buttons,
                };
                if let Some(age) = point.age(received_ns) {
                    session.app.input_delivery(age, point.coarse);
                    if let Some(at) = received.checked_sub(age) {
                        session.app.pointer_at(pointer, at);
                        continue;
                    }
                }
                session.app.event(Event::Pointer(pointer));
            }
            session.app.end_pointer_batch();
            dispatch(env, &host, &mut session.app)
        })
    });
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_studio_mousedraw_rust_RenderLoop_signal(
    env: JNIEnv<'_>,
    host: JObject<'_>,
    kind: jint,
    a: jfloat,
    b: jfloat,
    c: jfloat,
    d: jfloat,
) {
    checked(env, |env| {
        let event = match kind {
            0 => Event::Focus(a != 0.0),
            1 | 12 | 13 | 15 => {
                use crate::metrics::{self, Metric};
                match metrics::decode(kind, a, b, c) {
                    Some(Metric::Hz(rate)) => Event::RefreshHz(rate),
                    Some(Metric::Thermal(level)) => Event::ThermalLevel(level),
                    Some(Metric::PowerSaver(enabled)) => Event::PowerSaver(enabled),
                    Some(Metric::Memory {
                        available_mib,
                        total_mib,
                        low,
                    }) => Event::MemoryBudget {
                        available_mib,
                        total_mib,
                        low,
                    },
                    None => return Ok(()),
                }
            }
            2 => Event::MemoryPressure,
            3 => Event::Pause,
            4 => Event::Resume,
            5 => Event::Back,
            6 => Event::Scroll {
                x: a,
                y: b,
                dx: c,
                dy: d,
            },
            7 => Event::Ui(egui::Event::Copy),
            8 => Event::Ui(egui::Event::Cut),
            9 => Event::SavePath(None),
            10 => Event::Interrupted,
            11 => Event::OpenCancelled,
            14 => Event::WindowState {
                custom: false,
                maximized: false,
                fullscreen: a != 0.0,
            },
            _ => return Err("未知平台事件".to_owned()),
        };
        on_desk(|session| {
            session.app.event(event);
            dispatch(env, &host, &mut session.app)
        })
    });
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_studio_mousedraw_rust_RenderLoop_text(
    env: JNIEnv<'_>,
    host: JObject<'_>,
    kind: jint,
    value: JString<'_>,
    editor: jint,
) {
    use egui::{Event as Ui, ImeEvent};
    checked(env, |env| {
        let value = string(env, &value)?;
        let event = match kind {
            0 => Event::Open(value.into()),
            1 => Event::SavePath(Some(value.into())),
            2 => Event::Paste(value),
            3 => Event::Status(value),
            4 => Event::Ui(Ui::Text(value)),
            5 => Event::Ui(Ui::Ime(ImeEvent::Enabled)),
            6 => Event::Ui(Ui::Ime(ImeEvent::Preedit(value))),
            7 => Event::Ui(Ui::Ime(ImeEvent::Commit(value))),
            8 => Event::Ui(Ui::Ime(ImeEvent::Disabled)),
            9 => Event::Pairing((!value.is_empty() && value.len() <= 192).then_some(value)),
            10 => Event::BatchFiles(value.lines().filter(|s|!s.is_empty()).map(Into::into).collect()),
            11 => Event::Ui(Ui::Copy),
            12 => Event::Ui(Ui::Cut),
            13 => Event::Ui(Ui::Paste(value)),
            14 if editor > 0 => Event::Back,
            15 if editor == 0 && std::path::Path::new(&value).is_absolute()
                && value.ends_with(".mds") => Event::AndroidCopy(value.into()),
            _ => return Err("未知文本事件".to_owned()),
        };
        on_desk(|session| {
            if editor != 0 && !session.app.accepts_editor(editor as u32) {
                return Ok(());
            }
            session.app.event(event);
            dispatch(env, &host, &mut session.app)
        })
    });
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_studio_mousedraw_rust_RenderLoop_key(
    env: JNIEnv<'_>,
    host: JObject<'_>,
    code: jint,
    flags: jint,
    state: jint,
    editor: jint,
) {
    checked(env, |env| {
        let modifiers = keys::modifiers(flags);
        on_desk(|session| {
            if editor != 0 && !session.app.accepts_editor(editor as u32) {
                return Ok(());
            }
            if state < 0 {
                if let Some(key) = keys::key(code) {
                    session.app.editor_strokes(editor as u32, key, modifiers, state.unsigned_abs());
                }
                return Ok(());
            }
            session.app.event(Event::Modifiers(modifiers));
            if editor == 0
                && let Some(name) = crate::physical::name(code)
                && session.app.shortcut_key(name, state != 0, state > 1, modifiers)
            {
                return dispatch(env, &host, &mut session.app);
            }
            if let Some(key) = keys::key(code) {
                session.app.event(Event::Ui(egui::Event::Key {
                    key,
                    physical_key: Some(key),
                    pressed: state != 0,
                    repeat: state > 1,
                    modifiers,
                }));
            }
            dispatch(env, &host, &mut session.app)
        })
    });
}
