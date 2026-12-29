//! android/input.h. Look up only the two API 31 entry points at runtime so
//! the same library still loads on API 26. Other symbols predate API 26.
use super::{encode, length};
use jni::{
    JNIEnv,
    objects::{JByteBuffer, JClass, JObject},
    sys::{jboolean, jint, jobject},
};
use std::{
    ffi::{c_char, c_int, c_void},
    panic::{AssertUnwindSafe, catch_unwind},
    sync::OnceLock,
};

type Input = *const c_void;
type FromJava = unsafe extern "C" fn(*mut jni::sys::JNIEnv, jobject) -> Input;
type Release = unsafe extern "C" fn(Input);

#[link(name = "android")]
unsafe extern "C" {
    fn AMotionEvent_getPointerCount(event: Input) -> usize;
    fn AMotionEvent_getHistorySize(event: Input) -> usize;
    fn AMotionEvent_getEventTime(event: Input) -> i64;
    fn AMotionEvent_getHistoricalEventTime(event: Input, history: usize) -> i64;
    fn AMotionEvent_getAxisValue(event: Input, axis: i32, pointer: usize) -> f32;
    fn AMotionEvent_getHistoricalAxisValue(
        event: Input,
        axis: i32,
        pointer: usize,
        history: usize,
    ) -> f32;
}

#[link(name = "dl")]
unsafe extern "C" {
    fn dlopen(name: *const c_char, flags: c_int) -> *mut c_void;
    fn dlsym(handle: *mut c_void, name: *const c_char) -> *mut c_void;
    fn dlclose(handle: *mut c_void) -> c_int;
}

struct Api {
    copy: FromJava,
    release: Release,
}

static API: OnceLock<Option<Api>> = OnceLock::new();

impl Api {
    fn load() -> Option<Self> {
        // SAFETY: explicit system NDK library, fixed null-terminated C strings.
        // This crate already links libandroid directly for the event getters
        // and the window functions, so closing this extra lookup handle will
        // not unload the API for the lifetime of the JNI exports.
        unsafe {
            const RTLD_NOW: c_int = 2;
            let lib = dlopen(c"libandroid.so".as_ptr(), RTLD_NOW);
            if lib.is_null() {
                return None;
            }
            let copy = dlsym(lib, c"AMotionEvent_fromJava".as_ptr());
            let release = dlsym(lib, c"AInputEvent_release".as_ptr());
            dlclose(lib);
            if copy.is_null() || release.is_null() {
                return None;
            }
            Some(Self {
                copy: std::mem::transmute::<*mut c_void, FromJava>(copy),
                release: std::mem::transmute::<*mut c_void, Release>(release),
            })
        }
    }
}

struct Motion(Input, Release);

impl Drop for Motion {
    fn drop(&mut self) {
        // SAFETY: this guard exclusively owns a non-null fromJava result.
        unsafe { (self.1)(self.0) };
    }
}

impl Motion {
    fn extract(&self, pointer: usize, history: usize, out: &mut [u8]) -> bool {
        // SAFETY: the guard keeps this immutable MotionEvent copy alive.
        let count = unsafe { AMotionEvent_getPointerCount(self.0) };
        let available = unsafe { AMotionEvent_getHistorySize(self.0) };
        if pointer >= count || history != available {
            return false;
        }
        // X, Y, PRESSURE, TILT, ORIENTATION from android/input.h, in that
        // order. Use view-relative coordinates rather than screen-raw axes.
        const AXES: [i32; 5] = [0, 1, 2, 25, 8];
        encode(out, history, |slot| {
            // SAFETY: encode visits only 0..history and one live position,
            // with both pointer count and history size checked above.
            unsafe {
                if let Some(h) = slot {
                    (
                        AMotionEvent_getHistoricalEventTime(self.0, h),
                        AXES.map(|axis| {
                            AMotionEvent_getHistoricalAxisValue(self.0, axis, pointer, h)
                        }),
                    )
                } else {
                    (
                        AMotionEvent_getEventTime(self.0),
                        AXES.map(|axis| AMotionEvent_getAxisValue(self.0, axis, pointer)),
                    )
                }
            }
        })
    }
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_studio_mousedraw_rust_PenSamples_available(
    _env: JNIEnv<'_>,
    _class: JClass<'_>,
) -> jboolean {
    catch_unwind(|| API.get_or_init(Api::load).is_some())
        .unwrap_or(false)
        .into()
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_studio_mousedraw_rust_PenSamples_read(
    env: JNIEnv<'_>,
    _class: JClass<'_>,
    event: JObject<'_>,
    pointer: jint,
    history: jint,
    into: JByteBuffer<'_>,
) -> jboolean {
    catch_unwind(AssertUnwindSafe(|| {
        let Some(Some(api)) = API.get() else {
            return false;
        };
        let Some(bytes) = length(history as usize) else {
            return false;
        };
        if pointer < 0 || event.is_null() || env.get_direct_buffer_capacity(&into).unwrap_or(0) < bytes {
            return false;
        }
        let Ok(dst) = env.get_direct_buffer_address(&into) else {
            return false;
        };
        // SAFETY: Java declares the argument as a non-recycled MotionEvent.
        // The current thread owns all the JNI local references in this call.
        let raw = unsafe { (api.copy)(env.get_raw(), event.as_raw()) };
        if raw.is_null() {
            return false;
        }
        let motion = Motion(raw, api.release);
        // SAFETY: a UI-only direct scratch buffer reserved for this call,
        // capacity checked above. Rust retains no Java memory after return.
        let out = unsafe { std::slice::from_raw_parts_mut(dst, bytes) };
        motion.extract(pointer as usize, history as usize, out)
    }))
    .unwrap_or(false)
    .into()
}
