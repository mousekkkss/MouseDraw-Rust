//! Bounded storage for a confirmed ordinary pigment on initially blank
//! tiles. The renderer still computes unassociated RGBA16. Only accept a
//! span if the exact result (including the hidden color) can be represented.
//! Mixed material, edits through a raw slice and promoted pages fall back.
use super::*;

impl Dense {
    fn pigment(samples: Samples, opaque: Option<bool>) -> Box<Self> {
        Box::new(Self {
            encoded: RwLock::new(Some(samples)),
            full: OnceLock::new(),
            source: None,
            opaque,
        })
    }

    fn new_ink(rgb: [u16; 3], copy: Option<&[u16]>) -> Option<Tile> {
        let mut a = Vec::new();
        a.try_reserve_exact(PIXELS).ok()?;
        if let Some(values) = copy {
            a.extend_from_slice(values);
        } else {
            a.resize(PIXELS, 0);
        }
        let data = Samples::Alpha(Tint { rgb, clear_zero: true }, a.into_boxed_slice());
        Some(Tile::new(Storage::Dense(Self::pigment(data, None))))
    }

    fn fork(&self, rgb: [u16; 3]) -> Option<Tile> {
        if self.opaque.is_some() { return None; }
        let guard = self.encoded.read().unwrap_or_else(|e| e.into_inner());
        let Samples::Alpha(t, src) = guard.as_ref()? else { return None; };
        if t.rgb != rgb { return None; }
        Self::new_ink(rgb, Some(src))
    }

    pub(in crate::tiles::rows) fn coverage(&self) -> bool {
        if let Some(opaque) = self.opaque { return opaque; }
        let guard = self.encoded.read().unwrap_or_else(|e| e.into_inner());
        match &*guard {
            Some(Samples::Alpha(_, src)) => src.iter().all(|&a| a == u16::MAX),
            None => self.full.get().unwrap().iter().all(|p| p[3] == u16::MAX),
            _ => unreachable!("only full precision pigment is writable"),
        }
    }
}

fn compatible(rgb: [u16; 3], src: &[Color]) -> bool {
    // The last write always contributes a nonzero pixel. This maintains
    // the dense-page invariant used by pruning and empty layer detection.
    let mut nonzero = false;
    let mut exact = true;
    for &[r,g,b,a] in src {
        let same = (r == rgb[0]) & (g == rgb[1]) & (b == rgb[2]);
        nonzero |= a != 0;
        exact &= (same & (a != 0)) | ((r | g | b | a) == 0);
    }
    exact & nonzero
}

impl Tiles {
    /// The history writer splits spans at tile boundaries before calling.
    pub(crate) fn write_pigment(&mut self, x: u32, y: u32, rgb: [u16; 3], src: &[Color]) {
        let [cx, cy] = coord(x, y);
        let start = offset(x, y);
        assert!(src.len() <= SIDE - start % SIDE);
        let band = Arc::make_mut(&mut self.0).entry(cy).or_default();
        let pages = Arc::make_mut(band);
        let exact = compatible(rgb, src);
        let tile = pages.entry(cx).or_insert_with(|| {
            Arc::new(if exact { Dense::new_ink(rgb, None).unwrap_or_default() } else { Tile::default() })
        });
        if exact && Arc::strong_count(tile) > 1
            && let Storage::Dense(page) = &tile.storage
            && let Some(next) = page.fork(rgb)
        {
            *tile = Arc::new(next);
        }
        // Also detach existing Weak identities for durable caches. Never
        // update storage that can still be read by another owner.
        let current = Arc::make_mut(tile);
        let range = start..start + src.len();
        if exact && let Storage::Dense(page) = &mut current.storage
            && page.opaque.is_none()
            && let Some(Samples::Alpha(t, data)) = page.encoded.get_mut().unwrap_or_else(|e|e.into_inner())
            && t.rgb == rgb
        {
            debug_assert!(t.clear_zero && page.full.get().is_none());
            current.opaque.take();
            page.source = None;
            for (a, p) in data[range].iter_mut().zip(src) { *a = p[3]; }
            return;
        }
        current.writable()[range].copy_from_slice(src);
    }
}

#[inline]
fn byte(v: u16) -> u8 {
    ((u32::from(v) + 128) / 257) as u8
}

impl Tile {
    /// Convert directly from the A16 snapshot. An almost transparent
    /// pigment may quantize to zero but must keep its original rounded
    /// RGB, even when the same tile also contains transparent black.
    pub(in crate::tiles) fn quantized_ink(&self, w: usize, h: usize) -> Option<Self> {
        let Storage::Dense(page) = &self.storage else { return None; };
        if page.opaque.is_some() { return None; }
        let guard = page.encoded.read().unwrap_or_else(|e| e.into_inner());
        let Samples::Alpha(t, data) = guard.as_ref()? else { return None; };
        if w < SIDE || h < SIDE {
            // A different canvas size can leave old pixels beyond a new
            // right or bottom edge. Do not quantize any of that padding.
            if data[h*SIDE..].iter().any(|&a| a != 0)
                || (w < SIDE && data[..h*SIDE].chunks_exact(SIDE)
                    .any(|row| row[w..].iter().any(|&a| a != 0)))
            { return None; }
        }
        let [r,g,b] = t.rgb.map(byte);
        let clear = data.contains(&0);
        let hidden = (r | g | b) != 0 && data.iter().any(|&a| a != 0 && a <= 128);
        let opaque = !clear && data.iter().all(|&a| a >= 65407);
        let samples = if clear && hidden {
            let mut pixels = Vec::new();
            pixels.try_reserve_exact(PIXELS).ok()?;
            pixels.extend(data.iter().map(|&a| if a == 0 { [0;4] } else { [r,g,b,byte(a)] }));
            Samples::Rgba8(pixels.into_boxed_slice())
        } else {
            let mut alpha = Vec::new();
            alpha.try_reserve_exact(PIXELS).ok()?;
            alpha.extend(data.iter().copied().map(byte));
            // Let ordinary pruning withdraw a fully empty quantized page.
            if (r | g | b) == 0 && alpha.iter().all(|&a| a == 0) { return None; }
            let rgb = [r,g,b].map(|v| u16::from(v)*257);
            Samples::Alpha8(Tint { rgb, clear_zero: clear }, alpha.into_boxed_slice())
        };
        Some(Self::new(Storage::Dense(Dense::pigment(samples, Some(opaque)))))
    }
}

#[cfg(test)]
mod tests;
