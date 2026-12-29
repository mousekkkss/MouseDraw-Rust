//! Bounded caches of weak COW identities. No mutex is held while hashing a
//! page. Two concurrent misses may hash the same immutable content safely.
use crate::{
    Digest, LARGE, Result,
    cells::{MAX_PARTS, PART, color_bytes, coverage_bytes, hash},
};
use mousedraw_canvas::{Coord, Selection, SelectionToken, Tile, Tiles, tiles::TilesToken};
use sha2::{Digest as _, Sha256};
use std::{
    collections::{HashMap, VecDeque},
    sync::{Arc, Mutex, MutexGuard, OnceLock, Weak},
};

type Pages = Arc<Vec<(Coord, Digest)>>;
const PAGE_CACHE: usize = 131072;
const ASSET_CACHE: usize = 32 << 20;

pub(super) struct AssetDigests {
    pub content: Digest,
    pub parts: Vec<Digest>,
}

#[derive(Default)]
struct State {
    planes: VecDeque<(TilesToken, Pages)>,
    count: usize,
    tiles: HashMap<usize, (Weak<Tile>, Digest)>,
    selections: VecDeque<(SelectionToken, Pages)>,
    assets: VecDeque<(Weak<[u8]>, Arc<AssetDigests>, usize)>,
    asset_bytes: usize,
}

fn lock() -> MutexGuard<'static, State> {
    static CACHE: OnceLock<Mutex<State>> = OnceLock::new();
    CACHE
        .get_or_init(Default::default)
        .lock()
        .unwrap_or_else(|e| e.into_inner())
}

pub(super) fn plane(tiles: &Tiles) -> Pages {
    if let Some((_, all)) = lock()
        .planes
        .iter()
        .rev()
        .find(|(token, _)| token.matches(tiles))
    {
        return all.clone();
    }
    let mut marks = Vec::with_capacity(tiles.len());
    let mut missing = Vec::new();
    {
        let state = lock();
        for (coord, tile) in tiles.iter() {
            let ptr = Arc::as_ptr(tile);
            if let Some((token, digest)) = state.tiles.get(&(ptr as usize))
                && token.as_ptr() == ptr
            {
                marks.push((coord, *digest));
            } else {
                missing.push((marks.len(), tile));
                marks.push((coord, [0; 32]));
            }
        }
    }
    for &(i, page) in &missing {
        marks[i].1 = hash(&color_bytes(page.pixels()));
    }
    let marks = Arc::new(marks);
    let mut state = lock();
    if state.tiles.len() + missing.len() > PAGE_CACHE {
        state.tiles.retain(|_, (weak, _)| weak.strong_count() != 0);
        if state.tiles.len() + missing.len() > PAGE_CACHE {
            state.tiles.clear();
        }
    }
    for (i, page) in missing.into_iter().take(PAGE_CACHE) {
        state.tiles.insert(
            Arc::as_ptr(page) as usize,
            (Arc::downgrade(page), marks[i].1),
        );
    }
    if marks.len() <= PAGE_CACHE {
        while state.planes.len() >= 512 || state.count + marks.len() > PAGE_CACHE {
            if let Some((_, old)) = state.planes.pop_front() {
                state.count -= old.len();
            } else {
                break;
            }
        }
        state.count += marks.len();
        state.planes.push_back((tiles.token(), marks.clone()));
    }
    marks
}

pub(super) fn selection(selection: &Selection) -> Pages {
    if let Some((_, all)) = lock()
        .selections
        .iter()
        .rev()
        .find(|(token, _)| token.matches(selection))
    {
        return all.clone();
    }
    let pages: Pages = Arc::new(
        selection
            .iter()
            .map(|(p, row)| (p, hash(&coverage_bytes(row))))
            .collect(),
    );
    let mut state = lock();
    if pages.len() <= PAGE_CACHE {
        while state.selections.len() >= 16
            || state.selections.iter().map(|(_, p)| p.len()).sum::<usize>() + pages.len()
                > PAGE_CACHE
        {
            if state.selections.pop_front().is_none() {
                break;
            }
        }
        state
            .selections
            .push_back((selection.token(), pages.clone()));
    }
    pages
}

pub(super) fn asset(bytes: &Arc<[u8]>) -> Result<Arc<AssetDigests>> {
    if bytes.len().div_ceil(PART) > MAX_PARTS {
        return Err(LARGE.into());
    }
    if let Some((_, known, _)) = lock()
        .assets
        .iter()
        .rev()
        .find(|(weak, _, _)| std::ptr::eq(weak.as_ptr(), Arc::as_ptr(bytes)))
    {
        return Ok(known.clone());
    }
    let mut h = Sha256::new()
        .chain_update(b"MouseDraw/asset/1")
        .chain_update((bytes.len() as u64).to_le_bytes());
    let parts = bytes
        .chunks(PART)
        .map(|part| {
            let id = hash(part);
            h.update(id);
            id
        })
        .collect();
    let result = Arc::new(AssetDigests {
        content: h.finalize().into(),
        parts,
    });
    // A weak slice keeps its original allocation until the weak reference
    // expires. Bound its physical size, not just the number of descriptors.
    if bytes.len() <= ASSET_CACHE {
        let mut state = lock();
        while state.assets.len() >= 256 || state.asset_bytes + bytes.len() > ASSET_CACHE {
            if let Some((_, _, size)) = state.assets.pop_front() {
                state.asset_bytes -= size;
            } else {
                break;
            }
        }
        state.asset_bytes += bytes.len();
        state
            .assets
            .push_back((Arc::downgrade(bytes), result.clone(), bytes.len()));
    }
    Ok(result)
}
