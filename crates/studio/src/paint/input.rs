//! The producer needs the complete contact until a commit is acknowledged,
//! even when the worker disappears after accepting the last batch.
use std::{ops::{Deref, DerefMut, Range}, sync::Arc};

#[cfg(test)]
mod tests;

#[cfg_attr(test, derive(Debug))]
pub(super) enum InputLog<T> {
    Owned(Vec<T>),
    Released(Arc<Vec<T>>),
}

impl<T> Default for InputLog<T> {
    fn default() -> Self { Self::Owned(Vec::new()) }
}

impl<T> Deref for InputLog<T> {
    type Target = Vec<T>;
    #[inline]
    fn deref(&self) -> &Vec<T> {
        match self {
            Self::Owned(samples) => samples,
            Self::Released(samples) => samples,
        }
    }
}

impl<T> DerefMut for InputLog<T> {
    #[inline]
    fn deref_mut(&mut self) -> &mut Vec<T> {
        match self {
            Self::Owned(samples) => samples,
            Self::Released(_) => unreachable!("input cannot change after release"),
        }
    }
}

impl<T: Clone> InputLog<T> {
    #[inline]
    pub(super) fn packet(&mut self, range: Range<usize>, replay: bool) -> Self {
        if replay && range.start == 0 && range.end == self.len() && !range.is_empty() {
            return self.share_released();
        }
        Self::Owned(self[range].to_vec())
    }

    // The Arc only owns a Vec header. Its original allocation, including
    // capacity for a recorded up, stays put across a full mailbox.
    #[cold]
    fn share_released(&mut self) -> Self {
        match self {
            Self::Owned(samples) => {
                let shared = Arc::new(std::mem::take(samples));
                *self = Self::Released(shared.clone());
                Self::Released(shared)
            }
            Self::Released(shared) => Self::Released(shared.clone()),
        }
    }

    pub(super) fn into_shared(self) -> Arc<Vec<T>> {
        match self {
            Self::Owned(samples) => Arc::new(samples),
            Self::Released(samples) => samples,
        }
    }

    pub(super) fn into_owned(self) -> Vec<T> {
        match self {
            Self::Owned(samples) => samples,
            // The serial worker drops its reference before the reply.
            // An independent, stale reader must keep its original view.
            Self::Released(samples) => Arc::unwrap_or_clone(samples),
        }
    }
}

// The synthetic worker harnesses consume whole batches, inspect slices
// and compare both sides of a disconnected mailbox.
#[cfg(test)]
mod harness {
    use super::InputLog;

    impl<T> AsRef<[T]> for InputLog<T> {
        fn as_ref(&self) -> &[T] { self.as_slice() }
    }
    impl<T: PartialEq, R: AsRef<[T]> + ?Sized> PartialEq<R> for InputLog<T> {
        fn eq(&self, other: &R) -> bool { self.as_slice() == other.as_ref() }
    }
    impl<T: PartialEq> PartialEq<InputLog<T>> for Vec<T> {
        fn eq(&self, other: &InputLog<T>) -> bool { self.as_slice() == other.as_slice() }
    }
    impl<T: Clone> IntoIterator for InputLog<T> {
        type Item = T;
        type IntoIter = std::vec::IntoIter<T>;
        fn into_iter(self) -> Self::IntoIter { self.into_owned().into_iter() }
    }
    impl<'a, T> IntoIterator for &'a InputLog<T> {
        type Item = &'a T;
        type IntoIter = std::slice::Iter<'a, T>;
        fn into_iter(self) -> Self::IntoIter { self.iter() }
    }
}
