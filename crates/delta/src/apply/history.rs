//! A change of mask or selection default edits every missing page. Version
//! one describes explicit page edits, but not a page absent at both ends
//! that the other device may have painted in the meantime.
use super::{Delta, Document, Key, Result, apply, cells};
use crate::{Digest, cache, diff};
use sha2::{Digest as _, Sha256};

/// A local undo/redo entry. The optional witness never goes on the wire,
/// never retains an image and cannot be supplied by the remote peer.
pub struct HistoryPatch {
    encoded: Vec<u8>,
    coverage: Option<Digest>,
}

impl HistoryPatch {
    pub fn new(base: &Document, target: &Document, budget: usize) -> Result<Self> {
        let delta = diff(base, target, budget)?;
        let encoded = delta.encode(budget)?;
        let coverage = witness(base, target, &delta).map(|(_, hash)| hash);
        Ok(Self { encoded, coverage })
    }

    pub fn bytes(&self) -> usize {
        self.encoded.len() + self.coverage.map_or(0, |_| size_of::<Digest>())
    }

    pub fn merge(&self, current: &Document, budget: usize) -> Result<Document> {
        let delta = Delta::decode(&self.encoded, budget)?;
        apply(current, &delta, budget, true, Some(self))?.finish()
    }
}

// Compare only affected planes. Edits to unrelated layers or even the
// colour pixels under this mask must not prevent a local undo. Iterate
// cached content digests, not decoded pixels or allocation identities.
fn witness(base: &Document, target: &Document, delta: &Delta) -> Option<(Key, Digest)> {
    let mut state = None;
    for edit in &delta.edits {
        let (id, old, new, pages) = match &edit.key {
            Key::Layer(id) => {
                let (Some(a), Some(b)) = (base.layer(*id), target.layer(*id)) else { continue };
                let (Some(mask), Some(_)) = (&a.mask, &b.mask) else { continue };
                if a.mask_default == b.mask_default { continue; }
                (*id, a.mask_default, b.mask_default, cache::plane(mask))
            }
            Key::Selection => {
                let (Some(a), Some(b)) = (&base.selection, &target.selection) else { continue };
                if a.base() == b.base() { continue; }
                // Valid layer identifiers are nonzero.
                (0, a.base(), b.base(), cache::selection(a))
            }
            // All page and asset edits follow these settings in key order.
            key if key > &Key::Selection => break,
            _ => continue,
        };
        let (_, hash) = state.get_or_insert_with(|| {
            (edit.key.clone(), Sha256::new().chain_update(b"MouseDraw/local-coverage/1"))
        });
        hash.update(id.to_le_bytes());
        hash.update(old.to_le_bytes());
        hash.update(new.to_le_bytes());
        hash.update((pages.len() as u64).to_le_bytes());
        for &([x, y], digest) in pages.iter() {
            hash.update(x.to_le_bytes());
            hash.update(y.to_le_bytes());
            hash.update(digest);
        }
    }
    state.map(|(key, hash)| (key, hash.finalize().into()))
}

pub(super) fn collision(
    current: &Document,
    target: &Document,
    delta: &Delta,
    history: Option<&HistoryPatch>,
) -> Option<Key> {
    let expected = history.and_then(|h| h.coverage);
    match witness(current, target, delta) {
        Some((key, actual)) if expected != Some(actual) => Some(key),
        // Someone has already changed the default. This local history
        // step no longer has its original plane, even if page keys match.
        None if expected.is_some() => delta.edits.iter()
            .find(|e| matches!(e.key, Key::Layer(_) | Key::Selection))
            .map(|e| e.key.clone()),
        _ => None,
    }
}

// A remote may already have applied just the settings of a change while
// the two devices independently filled the same formerly implicit page.
// Neither the old page nor its original fill is available in this case.
pub(super) fn ambiguous_blank(current: &Document, delta: &Delta, key: &Key) -> Result<bool> {
    let parent = match key {
        Key::Mask(id, _) => Key::Layer(*id),
        Key::Coverage(_) => Key::Selection,
        _ => return Ok(false),
    };
    let Ok(i) = delta.edits.binary_search_by(|e| e.key.cmp(&parent)) else {
        return Ok(false);
    };
    let Some(after) = &delta.edits[i].after else { return Ok(false) };
    Ok(cells::hash(&cells::read(current, &parent)?) == after.hash)
}
