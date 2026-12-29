//! Native Android host. Java owns one looper for the complete lifetime of the desk.
//! Only that looper touches the desk. A stateless NDK sampler also accepts
//! synchronous MotionEvent copies on the UI thread. No Rust object addresses
//! cross into Java.
#![deny(unsafe_op_in_unsafe_fn)]

#[cfg(target_os = "android")]
mod bridge;
#[cfg(any(test, target_os = "android"))]
mod frame;
#[cfg(target_os = "android")]
mod keys;
#[cfg(any(test, target_os = "android"))]
mod metrics;
#[cfg(any(test, target_os = "android"))]
mod motion;
#[cfg(any(test, target_os = "android"))]
mod packet;
#[cfg(any(test, target_os = "android"))]
mod physical;
#[cfg(any(target_os = "android", all(unix, test)))]
mod wake;
