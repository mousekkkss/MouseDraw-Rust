//! A compact binary radix tree over fixed-size SHA-256 key addresses.
//! An untouched subtree contributes its two boundary keys and one digest.
//! Removing or inserting a key collapses unary branches deterministically.
use crate::{
    Digest, INVALID, Result,
    cells::{Inventory, Key},
    wire::{self, Limit},
};
use serde::{Deserialize, Serialize};
use sha2::{Digest as _, Sha256};
use std::collections::BTreeSet;

#[derive(Debug, Copy, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub(super) struct Span {
    low: Digest,
    high: Digest,
    digest: Digest,
}

fn address(key: &Key) -> Result<Digest> {
    Ok(Sha256::new()
        .chain_update(b"MouseDraw/key/1")
        .chain_update(wire::pack(key)?)
        .finalize()
        .into())
}

fn singleton(path: Digest, value: Digest) -> Span {
    let digest = Sha256::new()
        .chain_update(b"MouseDraw/leaf/1")
        .chain_update(path)
        .chain_update(value)
        .finalize()
        .into();
    Span {
        low: path,
        high: path,
        digest,
    }
}

pub(super) fn leaf(key: &Key, value: Digest) -> Result<Span> {
    Ok(singleton(address(key)?, value))
}

fn combine(left: Span, right: Span) -> Span {
    let digest = Sha256::new()
        .chain_update(b"MouseDraw/node/1")
        .chain_update(left.low)
        .chain_update(left.high)
        .chain_update(left.digest)
        .chain_update(right.low)
        .chain_update(right.high)
        .chain_update(right.digest)
        .finalize()
        .into();
    Span {
        low: left.low,
        high: right.high,
        digest,
    }
}

fn finish(span: Span) -> Digest {
    Sha256::new()
        .chain_update(b"MouseDraw/root/1")
        .chain_update(span.low)
        .chain_update(span.high)
        .chain_update(span.digest)
        .finalize()
        .into()
}

fn split(a: &Digest, b: &Digest) -> Result<(usize, u8)> {
    let byte = a.iter().zip(b).position(|(x, y)| x != y).ok_or(INVALID)?;
    Ok((byte, 128u8 >> (a[byte] ^ b[byte]).leading_zeros()))
}

fn fold(nodes: &[Span]) -> Result<Span> {
    if nodes.len() == 1 {
        return Ok(nodes[0]);
    }
    let (byte, bit) = split(&nodes[0].low, &nodes[nodes.len() - 1].high)?;
    let k = nodes.partition_point(|s| s.low[byte] & bit == 0);
    if k == 0 || k == nodes.len() || nodes[k - 1].high[byte] & bit != 0 {
        return Err(INVALID.into());
    }
    Ok(combine(fold(&nodes[..k])?, fold(&nodes[k..])?))
}

fn checked(mut spans: Vec<Span>) -> Result<Digest> {
    spans.sort_unstable_by_key(|s| s.low);
    if spans.is_empty()
        || spans.iter().any(|s| s.low > s.high)
        || spans.windows(2).any(|p| p[0].high >= p[1].low)
    {
        return Err(INVALID.into());
    }
    Ok(finish(fold(&spans)?))
}

pub(super) fn root(data: &Inventory) -> Result<Digest> {
    let mut leaves = Vec::with_capacity(data.len());
    for (key, &value) in data {
        leaves.push(leaf(key, value)?);
    }
    checked(leaves)
}

struct Pair {
    path: Digest,
    before: Option<Digest>,
    after: Option<Digest>,
    open: bool,
}

type Roots = (Option<Span>, Option<Span>);

fn join(a: Option<Span>, b: Option<Span>) -> Option<Span> {
    match (a, b) {
        (Some(left), Some(right)) => Some(combine(left, right)),
        (l, r) => l.or(r),
    }
}

// When a subtree has no touched keys, emit just its root. Gather the old
// and new roots in the same traversal to avoid hashing untouched nodes twice.
fn frontier(nodes: &[Pair], proof: &mut Vec<Span>, limit: &mut Limit) -> Result<Roots> {
    if nodes.len() == 1 {
        let n = &nodes[0];
        let old = n.before.map(|h| singleton(n.path, h));
        let new = if n.before == n.after {
            old
        } else {
            n.after.map(|h| singleton(n.path, h))
        };
        if !n.open {
            limit.charge(96)?;
            proof.push(old.ok_or(INVALID)?);
        }
        return Ok((old, new));
    }
    if nodes.iter().all(|n| !n.open) {
        let mut leaves = Vec::with_capacity(nodes.len());
        for n in nodes {
            leaves.push(singleton(n.path, n.before.ok_or(INVALID)?));
        }
        let same = fold(&leaves)?;
        limit.charge(96)?;
        proof.push(same);
        return Ok((Some(same), Some(same)));
    }
    let (byte, bit) = split(&nodes[0].path, &nodes[nodes.len() - 1].path)?;
    let k = nodes.partition_point(|n| n.path[byte] & bit == 0);
    if k == 0 || k == nodes.len() {
        return Err(INVALID.into());
    }
    let (a, b) = frontier(&nodes[..k], proof, limit)?;
    let (c, d) = frontier(&nodes[k..], proof, limit)?;
    Ok((join(a, c), join(b, d)))
}

pub(super) fn prove(
    before: &Inventory,
    after: &Inventory,
    touched: &BTreeSet<&Key>,
    limit: &mut Limit,
) -> Result<(Digest, Digest, Vec<Span>)> {
    let mut nodes = Vec::with_capacity(before.len().max(after.len()));
    for (key, &old) in before {
        nodes.push(Pair {
            path: address(key)?,
            before: Some(old),
            after: after.get(key).copied(),
            open: touched.contains(key),
        });
    }
    for (key, &new) in after {
        if !before.contains_key(key) {
            nodes.push(Pair {
                path: address(key)?,
                before: None,
                after: Some(new),
                open: true,
            });
        }
    }
    nodes.sort_unstable_by_key(|n| n.path);
    if nodes.is_empty() || nodes.windows(2).any(|p| p[0].path == p[1].path) {
        return Err(INVALID.into());
    }
    let mut proof = Vec::new();
    let (a, b) = frontier(&nodes, &mut proof, limit)?;
    Ok((finish(a.ok_or(INVALID)?), finish(b.ok_or(INVALID)?), proof))
}

pub(super) fn verify(
    proof: &[Span],
    mut old: Vec<Span>,
    mut new: Vec<Span>,
    base: Digest,
    target: Digest,
) -> Result<()> {
    if proof.windows(2).any(|p| p[0].high >= p[1].low) {
        return Err(INVALID.into());
    }
    old.extend_from_slice(proof);
    new.extend_from_slice(proof);
    if checked(old)? != base || checked(new)? != target {
        return Err(INVALID.into());
    }
    Ok(())
}
