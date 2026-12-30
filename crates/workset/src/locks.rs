//! Nonblocking file locks for local document, material and preference I/O.
//! Rust 1.96 does not implement std File locking on Android. Use fs2's
//! native flock on all Unix targets so Linux tests exercise the same path.
//! Windows retains the standard library's LockFileEx implementation.
use std::{fs::File, io};

/// Acquire a nonblocking writer lock. Keep the handle alive through commit
/// and release all of its duplicates before the next independent writer.
pub fn try_lock_exclusive(file: &File) -> io::Result<()> {
    #[cfg(windows)]
    { file.try_lock().map_err(io::Error::from) }
    #[cfg(not(windows))]
    { fs2::FileExt::try_lock_exclusive(file) }
}

/// Acquire a nonblocking reader lock. An unsupported or busy lock returns
/// an error. Never retry the operation with an unlocked file.
pub fn try_lock_shared(file: &File) -> io::Result<()> {
    #[cfg(windows)]
    { file.try_lock_shared().map_err(io::Error::from) }
    #[cfg(not(windows))]
    { fs2::FileExt::try_lock_shared(file) }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn independent_readers_protect_against_a_writer_until_the_last_reader_closes() {
        let scratch = tempfile::tempdir().unwrap();
        let path = scratch.path().join("synthetic-lock");
        let writer = File::create(&path).unwrap();
        let first = File::open(&path).unwrap();
        let other = File::open(&path).unwrap();
        try_lock_shared(&first).unwrap();
        try_lock_shared(&other).unwrap();
        assert!(try_lock_exclusive(&writer).is_err());
        drop(first);
        assert!(try_lock_exclusive(&writer).is_err());
        drop(other);
        try_lock_exclusive(&writer).unwrap();
        let reader = File::open(&path).unwrap();
        assert!(try_lock_shared(&reader).is_err());
        drop(writer);
        try_lock_shared(&reader).unwrap();
    }
}
