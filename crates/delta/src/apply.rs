//! Validate before editing. Work on a detached COW snapshot, then re-index
//! the complete result. A failed guard or an orphaned child invalidates the
//! transaction, including any earlier edits in the same packet.
use crate::{
    Decoded, Delta, INVALID, LARGE, MISMATCH, Result, Root,
    cells::{self, Asset, Geometry, Key, PART, Settings},
    wire::{Limit, unpack},
};
use mousedraw_canvas::{Color, Coord, Document, EDGE, MAX_SIDE, PIXELS, Selection, Tile, Tiles};
use std::{borrow::Cow, collections::BTreeMap, sync::Arc};

mod history;
pub use history::HistoryPatch;

// Detached destination pages, not yet installed. A compressed non-conflicting
// page can go directly into its final storage after both witnesses are checked.
// Keep borrowed raw wire pages and true merges as bytes until the last use.
pub(super) enum Body<'a> {
    Raw(Option<Cow<'a, [u8]>>),
    Prepared(Arc<Tile>),
}

impl<'a> Body<'a> {
    pub(super) fn stage(key: &Key, raw: Option<Cow<'a, [u8]>>, compact: bool) -> Result<Self> {
        if compact && matches!(key, Key::Pixels(..) | Key::Mask(..) | Key::Channel(..))
            && let Some(Cow::Owned(ref bytes)) = raw
        {
            return Ok(Self::Prepared(Arc::new(page_words(bytes, true)?)));
        }
        Ok(Self::Raw(raw))
    }

    fn bytes(&self) -> Result<Option<&[u8]>> {
        match self {
            Self::Raw(raw) => Ok(raw.as_deref()),
            Self::Prepared(_) => Err(INVALID.into()),
        }
    }
}

enum Outcome {
    Applied(Document),
    Conflict(Vec<String>),
}

impl Outcome {
    fn finish(self) -> Result<Document> {
        match self {
            Self::Applied(doc) => Ok(doc),
            Self::Conflict(items) => {
                Err(format!("协作冲突，已保留本机内容（{}）", items.join("，")))
            }
        }
    }
}

/// Require an exact base, including the active layer and mask editing state.
pub fn strict(current: &Document, delta: &Delta, budget: usize) -> Result<Document> {
    apply(current, delta, budget, false, None)?.finish()
}

/// Merge a concurrent change against per-field and per-pixel old values.
/// A repeated change already present in the result is a no-op.
/// A sparse default change needs an exact base or a local HistoryPatch.
pub fn merge(current: &Document, delta: &Delta, budget: usize) -> Result<Document> {
    apply(current, delta, budget, true, None)?.finish()
}

/// Report up to 32 conflicts. No file or document is modified by this call.
/// A malformed proof, unavailable merge basis or budget failure is an error.
pub fn conflicts(current: &Document, delta: &Delta, budget: usize) -> Result<Vec<String>> {
    Ok(match apply(current, delta, budget, true, None)? {
        Outcome::Applied(_) => Vec::new(),
        Outcome::Conflict(items) => items,
    })
}

fn apply(
    current: &Document,
    delta: &Delta,
    budget: usize,
    merging: bool,
    history: Option<&HistoryPatch>,
) -> Result<Outcome> {
    let (mut data, mut expected) = if merging {
        let expected = cells::collect(current, false)?;
        let data = delta.verify(budget, crate::Purpose::Merge(&expected))?;
        (data, expected)
    } else {
        (delta.verify(budget, crate::Purpose::Strict)?, cells::collect(current, false)?)
    };
    let local = expected.root()?;
    let concurrent = local != delta.base;
    if concurrent && (!merging || delta.repair) {
        return Err(MISMATCH.into());
    }
    if local == delta.target {
        return Ok(Outcome::Applied(current.clone()));
    }
    let mut collisions = Vec::new();
    for guard in &delta.guards {
        if expected.get(&guard.key) != Some(&guard.hash) {
            if !concurrent {
                return Err(INVALID.into());
            }
            if collisions.len() < 32 {
                collisions.push(guard.key.label());
            }
        }
    }
    if !collisions.is_empty() {
        return Ok(Outcome::Conflict(collisions));
    }
    for (i, edit) in delta.edits.iter().enumerate() {
        let key = &edit.key;
        let now = expected.get(key).copied();
        let mut desired = edit.after.as_ref().map(|b| b.hash);
        if !concurrent && now != edit.before {
            return Err(INVALID.into());
        }
        if concurrent && matches!(key, Key::Geometry) {
            return Ok(Outcome::Conflict(vec![key.label()]));
        }
        if now != edit.before && now != desired {
            if !key.is_page() {
                if collisions.len() < 32 {
                    collisions.push(key.label());
                }
                continue;
            }
            // A v1 patch carries no old settings body. When a peer already
            // has the new settings, they cannot define a missing OLD page.
            if edit.before.is_none() && history.is_none()
                && history::ambiguous_blank(current, delta, key)?
            {
                return Ok(Outcome::Conflict(vec![key.label()]));
            }
            let original = data.originals[i].take();
            let before = original.as_deref();
            let after = data.bodies[i].bytes()?;
            let actual = if now.is_some() {
                Some(cells::read(current, key)?)
            } else {
                None
            };
            let combined = combine_page(
                current,
                key,
                before,
                after,
                actual.as_deref(),
                &mut data.limit,
                &mut collisions,
            )?;
            desired = combined.as_deref().map(cells::hash);
            data.bodies[i] = Body::stage(key, combined.map(Cow::Owned), data.batch)?;
        }
        if let Some(value) = desired {
            expected.insert(key.clone(), value);
        } else {
            expected.remove(key);
        }
    }
    if !collisions.is_empty() {
        return Ok(Outcome::Conflict(collisions));
    }
    let result = materialize(current, delta, &mut data)?;
    if concurrent && let Some(key) = history::collision(current, &result, delta, history) {
        return Ok(Outcome::Conflict(vec![key.label()]));
    }
    if let Err(error) = result.validate() {
        if concurrent {
            return Ok(Outcome::Conflict(vec![error]));
        }
        return Err(error);
    }
    let indexed = cells::collect(&result, false)?;
    if indexed != expected {
        if !concurrent {
            return Err(INVALID.into());
        }
        // For example, deleting a layer would silently drop a page that
        // someone added since the sender's baseline. Never publish it.
        let labels = expected
            .keys()
            .chain(indexed.keys())
            .filter(|key| expected.get(*key) != indexed.get(*key))
            .take(32)
            .map(Key::label)
            .collect();
        return Ok(Outcome::Conflict(labels));
    }
    if !concurrent && indexed.root()? != delta.target {
        return Err(INVALID.into());
    }
    Ok(Outcome::Applied(result))
}

fn combine_page(
    doc: &Document,
    key: &Key,
    before: Option<&[u8]>,
    after: Option<&[u8]>,
    actual: Option<&[u8]>,
    limit: &mut Limit,
    collisions: &mut Vec<String>,
) -> Result<Option<Vec<u8>>> {
    let mut blank = [0u8; 8];
    let (coord, unit) = match key {
        Key::Mask(id, coord) => {
            let layer = doc.layers.iter().find(|l| l.id == *id).ok_or(INVALID)?;
            blank[6..].copy_from_slice(&layer.mask_default.to_le_bytes());
            (*coord, 8)
        }
        Key::Pixels(_, coord) | Key::Channel(_, coord) => (*coord, 8),
        Key::Coverage(coord) => {
            blank[..2]
                .copy_from_slice(&doc.selection.as_ref().ok_or(INVALID)?.base().to_le_bytes());
            (*coord, 2)
        }
        _ => return Err(INVALID.into()),
    };
    let default = &blank[..unit];
    limit.charge(unit * PIXELS)?;
    let mut out = Vec::with_capacity(unit * PIXELS);
    let mut non_default = false;
    for i in 0..PIXELS {
        let at = i * unit;
        let old = before.map_or(default, |v| &v[at..at + unit]);
        let new = after.map_or(default, |v| &v[at..at + unit]);
        let current = actual.map_or(default, |v| &v[at..at + unit]);
        let result = if current == old {
            new
        } else if new == old || new == current {
            current
        } else {
            if collisions.len() < 32 {
                let x = coord[0] * EDGE + i as u32 % EDGE;
                let y = coord[1] * EDGE + i as u32 / EDGE;
                collisions.push(format!("{} 像素 ({x},{y})", key.label()));
            }
            return Ok(None);
        };
        non_default |= result != default;
        out.extend_from_slice(result);
    }
    Ok((non_default || (after.is_some() && actual.is_some())).then_some(out))
}

fn text(bytes: &[u8]) -> Result<Arc<str>> {
    Ok(Arc::from(std::str::from_utf8(bytes).map_err(|_| INVALID)?))
}

fn set_text(map: &mut BTreeMap<String, Arc<str>>, name: &str, raw: Option<&[u8]>) -> Result<()> {
    if let Some(bytes) = raw {
        map.insert(name.to_owned(), text(bytes)?);
    } else {
        map.remove(name);
    }
    Ok(())
}

fn materialize(current: &Document, delta: &Delta, data: &mut Decoded<'_>) -> Result<Document> {
    let mut doc = current.clone();
    let mut order: Option<Vec<u64>> = None;
    let mut base = current.selection.as_ref().map(Selection::base);
    let mut files = BTreeMap::<&str, Option<Vec<u8>>>::new();
    for (edit, value) in delta.edits.iter().zip(&data.bodies) {
        if matches!(value, Body::Prepared(_)) { continue; }
        let raw = value.bytes()?;
        let require = || raw.ok_or(INVALID);
        match &edit.key {
            Key::Geometry => {
                let Geometry([w, h], depth) = unpack(require()?)?;
                if !(1..=MAX_SIDE).contains(&w) || !(1..=MAX_SIDE).contains(&h) {
                    return Err(INVALID.into());
                }
                doc.width = w;
                doc.height = h;
                doc.depth = depth;
            }
            Key::Dpi => doc.dpi = f32::from_bits(unpack(require()?)?),
            Key::Paper => doc.paper = unpack::<Option<Color>>(require()?)?,
            Key::Active => (doc.active, doc.edit_mask) = unpack::<(u64, bool)>(require()?)?,
            Key::Order => order = Some(unpack(require()?)?),
            Key::Layer(id) => {
                let index = doc.layers.iter().position(|layer| layer.id == *id);
                if let Some(raw) = raw {
                    let settings: Settings = unpack(raw)?;
                    if let Some(i) = index {
                        doc.layers[i] = settings.restore(*id, Some(doc.layers[i].clone()));
                    } else {
                        doc.layers.push(settings.restore(*id, None));
                    }
                } else if let Some(i) = index {
                    doc.layers.remove(i);
                }
            }
            Key::Meta(name) => set_text(&mut doc.metadata, name, raw)?,
            Key::LayerMeta(id, name) => {
                if let Some(layer) = doc.layers.iter_mut().find(|l| l.id == *id) {
                    set_text(&mut layer.metadata, name, raw)?;
                } else if raw.is_some() {
                    return Err(INVALID.into());
                }
            }
            Key::Extra(name) => {
                if raw.is_some() {
                    doc.planes.entry(name.clone()).or_default();
                } else {
                    doc.planes.remove(name);
                }
            }
            Key::Selection => base = raw.map(unpack::<u16>).transpose()?,
            Key::Asset(name) => {
                let replacement = if let Some(raw) = raw {
                    let info: Asset = unpack(raw)?;
                    let n = usize::try_from(info.len).map_err(|_| LARGE)?;
                    data.limit.charge(n.saturating_mul(2))?;
                    let mut next = Vec::new();
                    next.try_reserve_exact(n).map_err(|_| LARGE)?;
                    if let Some(previous) = current.assets.get(name) {
                        next.extend_from_slice(&previous[..previous.len().min(n)]);
                    }
                    next.resize(n, 0);
                    Some(next)
                } else {
                    None
                };
                files.insert(name.as_str(), replacement);
            }
            Key::Piece(name, i) => {
                let slot = files.get_mut(name.as_str()).ok_or(INVALID)?;
                if let Some(raw) = raw {
                    let buffer = slot.as_mut().ok_or(INVALID)?;
                    let start = *i as usize * PART;
                    let end = start.checked_add(raw.len()).ok_or(INVALID)?;
                    buffer
                        .get_mut(start..end)
                        .ok_or(INVALID)?
                        .copy_from_slice(raw);
                }
            }
            _ => {}
        }
    }
    for (key, bytes) in files {
        if let Some(bytes) = bytes {
            doc.assets.insert(key.to_owned(), bytes.into());
        } else {
            doc.assets.remove(key);
        }
    }
    if let Some(ids) = order {
        if ids.len() != doc.layers.len() {
            return Err(INVALID.into());
        }
        let mut layers: BTreeMap<_, _> = doc.layers.into_iter().map(|l| (l.id, l)).collect();
        doc.layers = ids
            .into_iter()
            .map(|id| layers.remove(&id).ok_or_else(|| INVALID.to_owned()))
            .collect::<Result<Vec<_>>>()?;
    }
    if let Some(value) = base {
        let size = doc.dimensions();
        if doc
            .selection
            .as_ref()
            .is_none_or(|s| s.size() != size || s.base() != value)
        {
            let mut replacement = Selection::new(size, value);
            if let Some(old) = &doc.selection {
                for (coord, pixels) in old.iter() {
                    if coord[0] * EDGE < size[0] && coord[1] * EDGE < size[1] {
                        data.limit.charge(2 * PIXELS)?;
                        selection_page(&mut replacement, coord, Some(pixels.to_vec()))?;
                    }
                }
            }
            doc.selection = Some(replacement);
        }
    } else {
        doc.selection = None;
    }
    let batch = data.batch;
    for (edit, body) in delta.edits.iter().zip(data.bodies.drain(..)) {
        match &edit.key {
            Key::Pixels(id, p) => {
                let plane = doc
                    .layers
                    .iter_mut()
                    .find(|l| l.id == *id)
                    .map(|l| &mut l.pixels);
                rgba_page(plane, *p, body, batch)?;
            }
            Key::Mask(id, p) => {
                let plane = doc
                    .layers
                    .iter_mut()
                    .find(|l| l.id == *id)
                    .and_then(|l| l.mask.as_mut());
                rgba_page(plane, *p, body, batch)?;
            }
            Key::Channel(name, p) => rgba_page(doc.planes.get_mut(name), *p, body, batch)?,
            Key::Coverage(p) => {
                let raw = body.bytes()?;
                if let Some(sel) = &mut doc.selection {
                    let values = raw.map(|v| {
                        v.chunks_exact(2)
                            .map(|s| u16::from_le_bytes([s[0], s[1]]))
                            .collect()
                    });
                    selection_page(sel, *p, values)?;
                } else if raw.is_some() {
                    return Err(INVALID.into());
                }
            }
            _ => {}
        }
    }
    Ok(doc)
}

fn rgba_page(plane: Option<&mut Tiles>, coord: Coord, body: Body<'_>, batch: bool) -> Result<()> {
    let Some(plane) = plane else {
        return if matches!(body, Body::Raw(None)) { Ok(()) } else { Err(INVALID.into()) };
    };
    let tile = match body {
        Body::Raw(None) => None,
        Body::Prepared(page) => Some(page),
        Body::Raw(Some(bytes)) => {
            let cold = batch || plane.tile(coord).is_some_and(|t| t.contiguous_pixels().is_none());
            Some(Arc::new(page_words(&bytes, cold)?))
        }
    };
    plane.set(coord, tile);
    Ok(())
}

fn page_words(bytes: &[u8], compact: bool) -> Result<Tile> {
    if bytes.len() != 8 * PIXELS { return Err(INVALID.into()); }
    let mut words = Vec::new();
    #[cfg(target_endian = "little")]
    if let Ok(source) = bytemuck::try_cast_slice(bytes) {
        if compact && let Some(page) = Tile::compact_samples(source, true) {
            return Ok(page);
        }
        words.try_reserve_exact(PIXELS).map_err(|_| LARGE)?;
        words.extend_from_slice(source);
        return Tile::from_pixels(words).ok_or_else(||INVALID.into());
    }
    words.try_reserve_exact(PIXELS).map_err(|_| LARGE)?;
    words.extend(bytes.chunks_exact(8)
        .map(|b| std::array::from_fn(|i| u16::from_le_bytes([b[i * 2], b[i * 2 + 1]]))));
    let page = Tile::from_pixels(words).ok_or(INVALID)?;
    Ok(if compact { page.compact_for_memory().unwrap_or(page) } else { page })
}

fn selection_page(s: &mut Selection, p: Coord, values: Option<Vec<u16>>) -> Result<()> {
    let base = s.base();
    if let Some(data) = values {
        s.set_page(p, data)?;
        if s.page(p).is_none() {
            // Preserve the distinction between an explicitly allocated
            // default page and an absent page used in the source snapshot.
            s.row_mut(p[0] * EDGE, p[1] * EDGE)[0] = base;
        }
    } else if s.page(p).is_some() {
        s.set_page(p, vec![base; PIXELS])?;
    }
    Ok(())
}
