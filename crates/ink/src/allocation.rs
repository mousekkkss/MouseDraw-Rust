//! Allocation refusal for a transactional raster owner. Scratch pages,
//! display tiles and both finalization paths share one sticky result.
//! Standalone surfaces retain their pre-existing allocation contract.
use std::{
    collections::HashMap,
    hash::Hash,
    sync::{Arc, atomic::{AtomicBool, Ordering}},
};

#[derive(Default, Clone)]
pub struct StrokeMemory(Option<Arc<Status>>);

#[derive(Default)]
struct Status {
    refused: AtomicBool,
    #[cfg(any(target_os = "linux", target_os = "android"))]
    direct: AtomicBool,
}

impl StrokeMemory {
    pub(crate) fn tracked() -> Self {
        Self(Some(Arc::new(Status::default())))
    }

    /// A refused contact must be rolled back as a whole. No retry or
    /// subsequent successful allocation can clear this decision.
    pub fn refused(&self) -> bool {
        self.0.as_ref().is_some_and(|v| v.refused.load(Ordering::Relaxed))
    }

    /// A storage hint, independent of the sticky failure bit. Only arm
    /// for a tracked, wide RGB writer that shares its frame with a reader.
    pub(crate) fn release_color_pages(&self) {
        #[cfg(any(target_os = "linux", target_os = "android"))]
        if let Some(status) = &self.0 { status.direct.store(true, Ordering::Relaxed); }
    }

    #[cfg(any(target_os = "linux", target_os = "android"))]
    #[inline]
    pub(crate) fn direct_pages(&self) -> bool {
        self.0.as_ref().is_some_and(|s| s.direct.load(Ordering::Relaxed)
            && !s.refused.load(Ordering::Relaxed))
    }

    #[cold]
    #[cfg_attr(feature = "heap-trace", track_caller)]
    pub fn refuse(&self) {
        if let Some(status) = &self.0 {
            let flag = &status.refused;
            #[cfg(not(feature = "heap-trace"))]
            flag.store(true, Ordering::Relaxed);
            #[cfg(feature = "heap-trace")]
            if !flag.swap(true, Ordering::Relaxed) {
                // Only synthetic heap-trace builds need a refusal location.
                // Never include inputs, allocation addresses, paths or names.
                use std::io::Write;
                let caller = std::panic::Location::caller();
                let site = match caller.file().rsplit(['/', '\\']).next() {
                    Some("history.rs") => "target",
                    Some("raster.rs") => "deposit",
                    Some("pigment.rs") => "pigment",
                    Some("coated.rs") => "material",
                    Some("published.rs") => "published",
                    Some("coverage.rs") => "coverage",
                    Some("packet.rs") => "packet",
                    Some("path.rs") => "stroke",
                    Some("allocation.rs") => "allocation",
                    _ => "other",
                };
                let _ = writeln!(std::io::stderr().lock(),
                    "lean_step shortage site={site} line={}", caller.line());
            }
        }
    }

    #[cfg_attr(feature = "heap-trace", track_caller)]
    pub(crate) fn words<T: Copy>(&self, fill: T, n: usize) -> Option<Box<[T]>> {
        if self.refused() { return None; }
        let mut words = Vec::new();
        if self.0.is_none() {
            return Some(vec![fill; n].into_boxed_slice());
        }
        if words.try_reserve_exact(n).is_err() {
            self.refuse();
            return None;
        }
        words.resize(n, fill);
        Some(words.into_boxed_slice())
    }

    // Copy retained planes without first writing a full buffer of zeros.
    #[cfg_attr(feature = "heap-trace", track_caller)]
    pub(crate) fn copy_words<T: Copy>(&self, src: &[T]) -> Option<Box<[T]>> {
        if self.refused() { return None; }
        if self.0.is_none() { return Some(src.into()); }
        let mut words = Vec::new();
        if words.try_reserve_exact(src.len()).is_err() {
            self.refuse();
            return None;
        }
        words.extend_from_slice(src);
        Some(words.into_boxed_slice())
    }

    /// Grow an existing row or index under the same rollback contract.
    #[inline]
    #[cfg_attr(feature = "heap-trace", track_caller)]
    pub(crate) fn space<T>(&self, values: &mut Vec<T>, extra: usize) -> bool {
        if extra > values.capacity() - values.len()
            && self.0.is_some() && values.try_reserve(extra).is_err()
        {
            self.refuse();
            return false;
        }
        true
    }

    // HashMap::entry can grow even before handing out a vacant entry.
    #[inline]
    #[cfg_attr(feature = "heap-trace", track_caller)]
    pub(crate) fn room<K: Hash + Eq, V>(&self, table: &mut HashMap<K,V>) -> bool {
        if table.len() == table.capacity() && self.0.is_some() && table.try_reserve(1).is_err() {
            self.refuse();
            return false;
        }
        true
    }
}
