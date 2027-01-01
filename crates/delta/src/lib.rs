//! Sparse, lossless document changes for synchronization. No disk or network
//! access. Callers own authentication, ordering, acknowledgment and durable
//! conflict copies. Every operation takes a borrowed immutable snapshot.
#![forbid(unsafe_code)]

mod apply;
mod cache;
mod cells;
mod merkle;
mod wire;

use cells::{Inventory, Key};
use mousedraw_canvas::Document;
use serde::{Deserialize, Serialize};
use std::{
    borrow::Cow,
    collections::{BTreeMap, BTreeSet},
};
use wire::{Block, Limit};

pub use apply::{HistoryPatch, conflicts, merge, strict};
pub type Digest = [u8; 32];
type Result<T> = std::result::Result<T, String>;
const VERSION: u8 = 1;
const INVALID: &str = "协作差量结构或内容校验失败";
const LARGE: &str = "协作差量超过字节预算，请分批或使用完整工程同步";
const MISMATCH: &str = "本机工程已不同于差量基准，请先对账";
const MAX_ENTRIES: usize = 1_048_576;

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
struct Mark {
    key: Key,
    hash: Digest,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
struct Edit {
    key: Key,
    before: Option<Digest>,
    after: Option<Block>,
    undo: Option<Block>,
}

// Every mode validates the entire reversible patch and charges its full
// expansion. Only a merge against a different local page needs old bytes.
enum Purpose<'a> {
    Wire,
    Strict,
    Merge(&'a Inventory),
}

struct Decoded<'a> {
    limit: Limit,
    batch: bool,
    bodies: Vec<apply::Body<'a>>,
    originals: Vec<Option<Vec<u8>>>,
}

/// Content-addressed old/new roots and an authenticated update frontier.
/// Use encode/decode on their own or nest this in a bounded serde message.
/// Both strict and merge verify a nested message again before applying it.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
pub struct Delta {
    version: u8,
    repair: bool,
    pub base: Digest,
    pub target: Digest,
    edits: Vec<Edit>,
    guards: Vec<Mark>,
    proof: Vec<merkle::Span>,
}

/// Compact reconciliation inventory. Contains no raw pixel or file contents.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
pub struct Summary {
    version: u8,
    pub digest: Digest,
    marks: Vec<Mark>,
}

/// Full document content, including active layer and mask editing mode.
pub fn digest(doc: &Document) -> Result<Digest> {
    cells::collect(doc, false)?.root()
}

/// Replay context includes masks, selection, layer properties, attachments
/// and extension planes. Local focus and ordinary painting pages are excluded.
pub fn context(doc: &Document) -> Result<Digest> {
    cells::collect(doc, true)?.root()
}

pub fn summary(doc: &Document, budget: usize) -> Result<Summary> {
    let inventory = cells::collect(doc, false)?;
    let mut limit = Limit::new(budget)?;
    limit.charge(40)?;
    for key in inventory.keys() {
        limit.key(key, 64)?;
    }
    let value = Summary {
        version: VERSION,
        digest: inventory.root()?,
        marks: inventory
            .into_iter()
            .map(|(key, hash)| Mark { key, hash })
            .collect(),
    };
    Ok(value)
}

pub fn diff(base: &Document, target: &Document, budget: usize) -> Result<Delta> {
    let prior = cells::collect(base, false)?;
    build(prior, Some(base), target, budget)
}

/// Build a patch in the direction remote -> authority. The recipient should
/// use strict(), so edits made while the repair was in transit are protected.
pub fn repair(authority: &Document, remote: &Summary, budget: usize) -> Result<Delta> {
    let prior = remote.checked(budget)?;
    build(prior, None, authority, budget)
}

fn build(
    prior: Inventory,
    source: Option<&Document>,
    target: &Document,
    budget: usize,
) -> Result<Delta> {
    let mut limit = Limit::new(budget)?;
    limit.charge(96)?;
    let next = cells::collect(target, false)?;
    let mut changed = BTreeSet::new();
    for (key, old) in &prior {
        if next.get(key) != Some(old) {
            limit.key(key, 192)?;
            changed.insert(key);
        }
    }
    for key in next.keys() {
        if !prior.contains_key(key) {
            limit.key(key, 192)?;
            changed.insert(key);
        }
    }
    let mut guards = BTreeSet::new();
    let mut edits = Vec::with_capacity(changed.len());
    let mut packer = wire::Packer::new();
    for &key in &changed {
        let before = prior.get(key).copied();
        let mut old = if let Some(doc) = source
            && before.is_some()
            && key.is_page()
        {
            Some(cells::read(doc, key)?.into_owned())
        } else {
            None
        };
        let after = if let Some(hash) = next.get(key) {
            let raw = cells::read(target, key)?;
            if let Some(data) = &mut old {
                xor(data, &raw);
            }
            Some(packer.make(key, *hash, raw, &mut limit)?)
        } else {
            None
        };
        let undo = old
            .map(|bytes| packer.make(key, cells::hash(&bytes), Cow::Owned(bytes), &mut limit))
            .transpose()?;
        edits.push(Edit {
            key: key.clone(),
            before,
            after,
            undo,
        });
        key.dependencies(&mut guards);
    }
    let mut witnesses = Vec::new();
    for key in guards {
        if changed.contains(&key) {
            continue;
        }
        let hash = *prior.get(&key).ok_or(INVALID)?;
        limit.key(&key, 64)?;
        witnesses.push(Mark { key, hash });
    }
    let touched: BTreeSet<&Key> = changed
        .into_iter()
        .chain(witnesses.iter().map(|m| &m.key))
        .collect();
    let (base, to, proof) = merkle::prove(&prior, &next, &touched, &mut limit)?;
    Ok(Delta {
        version: VERSION,
        repair: source.is_none(),
        base,
        target: to,
        edits,
        guards: witnesses,
        proof,
    })
}

fn xor(into: &mut [u8], bytes: &[u8]) {
    for (a, b) in into.iter_mut().zip(bytes) {
        *a ^= *b;
    }
}

impl Summary {
    pub fn len(&self) -> usize {
        self.marks.len()
    }
    pub fn is_empty(&self) -> bool {
        self.marks.is_empty()
    }

    fn checked(&self, budget: usize) -> Result<Inventory> {
        let mut limit = Limit::new(budget)?;
        limit.charge(40)?;
        if self.version != VERSION || self.is_empty() || self.len() > MAX_ENTRIES {
            return Err(INVALID.into());
        }
        let mut inventory = BTreeMap::new();
        let mut prior = None;
        for mark in &self.marks {
            limit.key(&mark.key, 64)?;
            if prior.is_some_and(|k| k >= &mark.key) {
                return Err(INVALID.into());
            }
            prior = Some(&mark.key);
            inventory.insert(mark.key.clone(), mark.hash);
        }
        if inventory.root()? != self.digest {
            return Err(INVALID.into());
        }
        Ok(inventory)
    }

    pub fn encode(&self, budget: usize) -> Result<Vec<u8>> {
        self.checked(budget)?;
        wire::encode(self, budget)
    }
    pub fn decode(bytes: &[u8], budget: usize) -> Result<Self> {
        let value: Self = wire::decode(bytes, budget)?;
        value.checked(budget)?;
        Ok(value)
    }
}

impl Delta {
    pub fn len(&self) -> usize {
        self.edits.len()
    }
    pub fn is_empty(&self) -> bool {
        self.edits.is_empty()
    }
    pub fn changed_pages(&self) -> usize {
        self.edits.iter().filter(|e| e.key.is_page()).count()
    }

    pub fn encode(&self, budget: usize) -> Result<Vec<u8>> {
        self.verify(budget, Purpose::Wire)?;
        wire::encode(self, budget)
    }

    pub fn decode(bytes: &[u8], budget: usize) -> Result<Self> {
        let value: Self = wire::decode(bytes, budget)?;
        value.verify(budget, Purpose::Wire)?;
        Ok(value)
    }

    /// Validate all old and new hashes before touching a COW page. The
    /// expansion budget is also charged for compressed payloads and keys.
    fn verify(&self, budget: usize, purpose: Purpose<'_>) -> Result<Decoded<'_>> {
        if self.version != VERSION
            || self.len() > MAX_ENTRIES
            || self.guards.len() > MAX_ENTRIES
            || self.proof.len() > MAX_ENTRIES
        {
            return Err(INVALID.into());
        }
        let mut limit = Limit::new(budget)?;
        limit.charge(96)?;
        limit.charge(self.proof.len().saturating_mul(96))?;
        let mut dependencies = BTreeSet::new();
        let batch = !matches!(purpose, Purpose::Wire) && self.changed_pages() >= 16;
        let mut bodies = Vec::new();
        let mut originals = Vec::new();
        let mut prior = None;
        let mut old = Vec::new();
        let mut new = Vec::new();
        for edit in &self.edits {
            limit.key(&edit.key, 192)?;
            if prior.is_some_and(|k| k >= &edit.key)
                || edit.before == edit.after.as_ref().map(|v| v.hash)
            {
                return Err(INVALID.into());
            }
            prior = Some(&edit.key);
            edit.key.dependencies(&mut dependencies);
            if let Some(hash) = edit.before {
                old.push(merkle::leaf(&edit.key, hash)?);
            }
            let body = if let Some(payload) = &edit.after {
                let bytes = payload.checked_raw(&edit.key, &mut limit)?;
                new.push(merkle::leaf(&edit.key, payload.hash)?);
                Some(bytes)
            } else {
                None
            };
            let need_old = !self.repair && edit.key.is_page() && edit.before.is_some();
            if need_old != edit.undo.is_some() {
                return Err(INVALID.into());
            }
            let overlaps = matches!(purpose, Purpose::Merge(current) if {
                let now = current.get(&edit.key).copied();
                now != edit.before && now != edit.after.as_ref().map(|v| v.hash)
            });
            let mut original = None;
            if let Some(block) = &edit.undo {
                let mut old = block.checked_raw(&edit.key, &mut limit)?.into_owned();
                if let Some(after) = &body {
                    xor(&mut old, after);
                }
                if Some(cells::hash(&old)) != edit.before {
                    return Err(INVALID.into());
                }
                if overlaps { original = Some(old); }
            }
            if !matches!(purpose, Purpose::Wire) {
                bodies.push(apply::Body::stage(&edit.key, body, batch && !overlaps)?);
                originals.push(original);
            }
        }
        for edit in &self.edits {
            dependencies.remove(&edit.key);
        }
        if self.guards.len() != dependencies.len() {
            return Err(INVALID.into());
        }
        for (required, mark) in dependencies.iter().zip(&self.guards) {
            limit.key(&mark.key, 64)?;
            if required != &mark.key {
                return Err(INVALID.into());
            }
            let leaf = merkle::leaf(&mark.key, mark.hash)?;
            old.push(leaf);
            new.push(leaf);
        }
        merkle::verify(&self.proof, old, new, self.base, self.target)?;
        Ok(Decoded {
            limit,
            batch,
            bodies,
            originals,
        })
    }
}

trait Root {
    fn root(&self) -> Result<Digest>;
}
impl Root for Inventory {
    fn root(&self) -> Result<Digest> {
        merkle::root(self)
    }
}

#[cfg(test)]
mod tests;
