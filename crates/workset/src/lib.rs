//! Bounded background execution and lossless cold storage for immutable
//! canvas snapshots. No UI, render driver or platform event loop is required.
//!
//! Submit cheap, shared canvas snapshots to a Scheduler. Keep the original
//! in memory while a job runs, then check the revision before installing the
//! returned Archive or FrozenDocument. Ticket::try_take never waits. The
//! temporary files are local, session-scoped scratch space. The application's
//! regular save and crash-recovery paths remain responsible for durability.

#![forbid(unsafe_code)]

mod codec;
mod locks;
mod scheduler;
mod spool;

pub use locks::{try_lock_exclusive, try_lock_shared};
pub use scheduler::{Context, Load, Priority, Scheduler, Stats, Ticket};
pub use spool::{Archive, FirstCapture, FrozenDocument, HistoryRead, Spool, VerifiedThaw};

/// A seekable source borrowed only for the duration of a decode.
pub trait ReadSeek: std::io::Read + std::io::Seek {}
impl<T: std::io::Read + std::io::Seek> ReadSeek for T {}

/// Keep one concrete buffered reader type across image decoder entry points.
/// The original source still enforces its own read limits and seek semantics.
/// Dynamic dispatch sits below the buffer, away from per-byte parsing.
pub fn buffered_input(source: &mut dyn ReadSeek) -> std::io::BufReader<&mut dyn ReadSeek> {
    std::io::BufReader::new(source)
}
