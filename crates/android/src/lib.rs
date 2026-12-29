//! Native Android host. Java owns one looper for the complete lifetime of the desk.
//! Only that looper enters the JNI exports. No Rust object addresses cross into Java.
#![deny(unsafe_op_in_unsafe_fn)]

#[cfg(target_os = "android")]
mod bridge;
#[cfg(target_os = "android")]
mod keys;
#[cfg(any(test, target_os = "android"))]
mod metrics;
#[cfg(any(test, target_os = "android"))]
mod packet;
#[cfg(any(target_os = "android", all(unix, test)))]
mod wake;
