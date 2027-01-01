//! A short-lived link from an exact, frozen COW root to its restored
//! replacement. Only the worker can establish this link. An editable
//! document or a list of caller-supplied tokens cannot create one.
use super::{Context, Document, FrozenDocument, MAX_LAYERS, planes};
use mousedraw_canvas::TilesToken;

const WORDS: usize = (MAX_LAYERS * 2).div_ceil(64);

/// Read-only wake result. The frozen directory already owns the original
/// weak identities. A fixed bit per possible plane avoids both a new page
/// table and on-demand scans of the scratch directory on the UI thread.
pub struct VerifiedThaw {
    document: Document,
    source: FrozenDocument,
    eligible: [u64; WORDS],
}

impl VerifiedThaw {
    pub fn document(&self) -> &Document {
        &self.document
    }

    /// Layer pixels, optional mask, then extension planes in map order.
    /// None also covers an ordinary (non-history) freeze with no COW tokens.
    pub fn original(&self, index: usize) -> Option<&TilesToken> {
        let word = self.eligible.get(index / 64)?;
        if *word & (1u64 << (index % 64)) == 0 { return None; }
        Some(&self.source.0.tokens.get(index)?.0)
    }

    /// Giving the caller a mutable owner ends the association.
    pub fn into_document(self) -> Document {
        self.document
    }
}

impl FrozenDocument {
    /// Thaw through the ordinary bounded decoder, including all integrity,
    /// cancellation and document checks. The page directory is immutable.
    /// Every proof-bearing record has been checked against the exact encoded
    /// input by Stored::load or Stored::verify, even for a previously decoded
    /// resident. A repeated reference can only share that same record.
    pub fn thaw_verified(&self, context: &Context, limit: usize) -> Result<VerifiedThaw, String> {
        let document = self.thaw_with_limit(context, limit)?;
        let entries = &self.0.pages.0.planes;
        let mut eligible = [0; WORDS];
        if self.0.tokens.len() == entries.len() && entries.len() <= MAX_LAYERS * 2
            && planes(&document).count() == entries.len()
        {
            for (index, (plane, restored)) in entries.iter().zip(planes(&document)).enumerate() {
                if plane.len() != restored.len() { continue; }
                // No weak identities for a partial proof. The empty plane
                // has no payload and was reconstructed from the same slot.
                let mut proven = true;
                for chunk in plane.chunks(1024) {
                    if context.cancelled() { context.checkpoint()?; }
                    if chunk.iter().any(|(_, block)| block.identity.proof.is_none()) {
                        proven = false;
                        break;
                    }
                }
                if proven { eligible[index / 64] |= 1u64 << (index % 64); }
            }
        }
        context.checkpoint()?;
        Ok(VerifiedThaw { document, source: self.clone(), eligible })
    }
}
