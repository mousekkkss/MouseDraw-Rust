//! Ordered document synchronization for an authenticated transport. All
//! encoding, rendering and validation here belongs on the collaboration
//! worker. Input and presentation continue on the independent local canvas.
#![forbid(unsafe_code)]

mod authority;
mod operation;
mod protocol;
mod replica;

pub use authority::Authority;
use mousedraw_canvas::Document;
use mousedraw_delta::{self as delta, Digest};
pub use operation::Replay;
pub use protocol::{Decoder, MAX_FRAME, Message};
pub use replica::Replica;
use serde::{Deserialize, Serialize};
use std::borrow::Cow;
use std::sync::Arc;

pub type Device = u64;
pub type Revision = u64;
pub const DEFAULT_BUDGET: usize = 64 << 20;
const MAX_BUDGET: usize = 1 << 30;
const MAX_BATCH: usize = 24;
const MAX_PENDING: usize = 256;
const INVALID: &str = "协作消息不完整或版本不符";
const LARGE: &str = "同步内容超出当前预算，已保留本机内容";
const CONTEXT: &str = "图层、选区、蒙版或工程设置已变化，请核对本机内容";
const MEMORY: &str = "协作工作内存不足，已保留本机内容";
type Result<T> = std::result::Result<T, String>;

/// Scheduling belongs to the application. Every mode uses the same
/// deduplication, ordering, integrity and conflict checks.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Mode {
    Once,
    Manual,
    Interval,
    Stroke,
    Live,
}

#[derive(Clone, Copy, Default, Debug, PartialEq, Eq)]
pub struct Stats {
    pub revision: Revision,
    pub generation: u64,
    pub pending: usize,
    pub queued_bytes: usize,
    pub peers: usize,
    pub duplicates: u64,
    pub retries: u64,
    pub repairs: u64,
    pub conflicts: u64,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug, Serialize, Deserialize)]
struct Checkpoint {
    revision: Revision,
    hash: Digest,
}

#[derive(Clone, Copy, PartialEq, Eq)]
struct Focus(u64, bool);
impl Focus {
    fn of(doc: &Document) -> Self {
        Self(doc.active, doc.edit_mask)
    }
    fn apply(self, doc: &mut Document) {
        if let Some(layer) = doc.layer(self.0) {
            let mask = self.1 && layer.mask.is_some();
            doc.active = self.0;
            doc.edit_mask = mask;
        }
    }

    fn apply_shared(self, doc: &mut Arc<Document>) -> Result<bool> {
        let old = Self::of(doc);
        if self == old || doc.layer(self.0).is_none() {
            return Ok(false);
        }
        if let Some(owned) = Arc::get_mut(doc) {
            self.apply(owned);
        } else {
            let mut copy = doc.try_history_copy().ok_or(MEMORY)?;
            self.apply(&mut copy);
            *doc = Arc::new(copy);
        }
        Ok(old != Self::of(doc))
    }
}

// Layer navigation is private to a viewport. The protocol's canonical
// document chooses a deterministic active ID; only a Replay selects a
// drawing target. A local focus survives incoming changes while valid.
fn canonicalize(out: &mut Document) {
    if let Some(layer) = out.layers.first() { out.active = layer.id; }
    out.edit_mask = false;
}

/// Ignore device-local navigation when computing guarded edits or history.
/// Most single-layer documents already have the exact canonical focus.
pub fn canonical_view(doc: &Document) -> Result<Cow<'_, Document>> {
    if !doc.edit_mask && doc.layers.first().is_none_or(|l| l.id == doc.active) {
        return Ok(Cow::Borrowed(doc));
    }
    let mut copy = doc.try_history_copy().ok_or(MEMORY)?;
    canonicalize(&mut copy);
    Ok(Cow::Owned(copy))
}

#[cfg(test)]
fn canonical(doc: &Document) -> Document {
    canonical_view(doc).unwrap().into_owned()
}

fn check_budget(budget: usize) -> Result<usize> {
    if !(512..=MAX_BUDGET).contains(&budget) {
        return Err("协作字节预算无效".into());
    }
    Ok(budget)
}
fn payload_budget(budget: usize) -> usize {
    budget.saturating_sub(256)
}
fn size<T: Serialize>(value: &T) -> Result<usize> {
    postcard::to_allocvec(value)
        .map(|b| b.len())
        .map_err(|_| INVALID.into())
}

#[cfg(test)]
mod tests;
