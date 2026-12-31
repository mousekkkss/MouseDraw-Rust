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
pub use spool::{Archive, FrozenDocument, HistoryRead, Spool};
