//! Reattach a file's immutable page locations to the exact COW roots
//! reconstructed from its former editor. Never transfer locations between
//! files or use document revisions as proof of pixel identity.
use super::{Arc, Axis, PlaneState, Stamp};
use mousedraw_canvas::Tiles;
use mousedraw_workset::VerifiedThaw;

fn reconnect(
    state: &mut Arc<PlaneState>,
    thaw: &VerifiedThaw,
    position: usize,
    tiles: &Tiles,
) -> bool {
    // A duplicated plane or another live commit may still share this
    // state. Keep the original accelerator intact for its other owners.
    let Some(state) = Arc::get_mut(state) else { return false };
    let Some(original) = thaw.original(position) else { return false };
    if !original.same_origin(&state.token)
        || state.token.matches(tiles)
        || state.plane.count() != tiles.len()
        || !state.pages.refresh(tiles)
    {
        return false;
    }
    state.token = tiles.token();
    true
}

impl Stamp {
    /// Refresh weak cache identities after a verified hibernation read.
    /// Returns the number of planes reattached. A shared or missing cache
    /// is a normal miss. No pixel reads, allocations or filesystem access.
    /// The normal save still validates the original file, root and stamp.
    pub fn rebind(&mut self, thaw: &VerifiedThaw) -> usize {
        if self.incomplete.is_some() || self.head.version.generation != self.generation
            || self.head.version.revision != self.revision
        {
            return 0;
        }
        let Some(cache) = self.cache.as_mut().and_then(Arc::get_mut) else { return 0 };
        let doc = thaw.document();
        let mut count = 0;
        let mut position = 0;
        // Advance even when this file has no entry for an axis. Positions
        // belong to the frozen document, not the destination BTreeMap.
        for layer in &doc.layers {
            let pixels = (Axis::Pixels(layer.id), &layer.pixels);
            let mask = layer.mask.as_ref().map(|tiles| (Axis::Mask(layer.id), tiles));
            for (axis, tiles) in std::iter::once(pixels).chain(mask) {
                if let Some(state) = cache.planes.get_mut(&axis) {
                    count += usize::from(reconnect(state, thaw, position, tiles));
                }
                position += 1;
            }
        }
        // Both sets of extension names are already ordered. Merge them
        // without cloning names or assuming identical key sets.
        let mut extras = cache.planes.range_mut(Axis::Extra(String::new())..).peekable();
        for (name, tiles) in &doc.planes {
            while extras.next_if(|(key, _)| matches!(key, Axis::Extra(k) if k < name)).is_some() {}
            if let Some((_, state)) = extras.next_if(|(key, _)| matches!(key, Axis::Extra(k) if k == name)) {
                count += usize::from(reconnect(state, thaw, position, tiles));
            }
            position += 1;
        }
        count
    }
}
