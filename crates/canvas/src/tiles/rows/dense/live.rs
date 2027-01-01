//! Bounded storage for a confirmed ordinary pigment on initially blank
//! tiles. The renderer still computes unassociated RGBA16. Only accept a
//! span if the exact result (including the hidden color) can be represented.
//! Mixed material, edits through a raw slice and promoted pages fall back.
use super::*;
mod mixed;

impl Dense {
    pub(super) fn pigment(samples: Samples, opaque: Option<bool>) -> Option<Handle> {
        Handle::new(Self {
            encoded: RwLock::new(Some(samples)),
            full: OnceLock::new(),
            source: None,
            opaque,
        })
    }

    fn new_ink(rgb: [u16; 3], copy: Option<&[u16]>, transient: bool) -> Option<Tile> {
        #[cfg(test)]
        if Tile::reject_ink_plane() { return None; }
        let mut a: RawPage<u16> = RawPage::zeroed(transient)?;
        if let Some(values) = copy { a.copy_from_slice(values); }
        let data = Samples::Alpha(Tint { rgb, clear_zero: true }, a);
        Some(Tile::new(Storage::Dense(Self::pigment(data, None)?)))
    }

    fn fork(&self, rgb: [u16; 3], transient: bool) -> Option<Tile> {
        if self.opaque.is_some() { return None; }
        let guard = self.encoded.read().unwrap_or_else(|e| e.into_inner());
        let Samples::Alpha(t, src) = guard.as_ref()? else { return None; };
        if t.rgb != rgb { return None; }
        Self::new_ink(rgb, Some(src), transient)
    }

    pub(in crate::tiles::rows) fn coverage(&self) -> bool {
        if let Some(opaque) = self.opaque { return opaque; }
        let guard = self.encoded.read().unwrap_or_else(|e| e.into_inner());
        match &*guard {
            Some(Samples::Coat(v)) => v.opaque(),
            Some(Samples::Strips(v)) => v.all(|p| p[3] == u16::MAX),
            Some(Samples::Multiply(v)) => (0..PIXELS).all(|i| v.pixel(i)[3] == u16::MAX),
            Some(Samples::First(v, origin)) => v.opaque(*origin),
            Some(Samples::Alpha(_, src)) => src.iter().all(|&a| a == u16::MAX),
            Some(Samples::Pair(order, _, src)) if order.channel().is_some() =>
                src.iter().all(|p| p[1] == u16::MAX),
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
    /// A direct normal packet with no pre-stroke page can publish the
    /// exact visible alpha. No RGB reconstruction or post-hoc comparison
    /// is needed. Decline for a different color, raw or promoted page.
    #[cfg(test)]
    pub(crate) fn write_levels(&mut self, x: u32, y: u32, rgb: [u16;3], src: &[u16]) -> Option<bool> {
        self.deposit_levels(x, y, rgb, src, false)
    }

    pub(crate) fn deposit_levels(&mut self, x: u32, y: u32, rgb: [u16;3], src: &[u16], transient: bool) -> Option<bool> {
        let key @ [cx,cy] = coord(x, y);
        let start = offset(x,y);
        assert!(src.len() <= SIDE - start % SIDE);
        let range = start..start + src.len();
        let visible = src.iter().any(|&a| a != 0);
        let fresh = if let Some(tile) = self.tile(key) {
            let Some(Storage::Dense(page)) = tile.storage() else { return None; };
            if page.opaque.is_some() { return None; }
            let guard = page.encoded.read().unwrap_or_else(|e| e.into_inner());
            let Samples::Alpha(t, data) = guard.as_ref()? else { return None; };
            if t.rgb != rgb { return None; }
            if &data[range.clone()] == src { return Some(false); }
            if !visible { return None; }
            None
        } else {
            if !visible { return Some(false); }
            Some(Arc::new(Dense::new_ink(rgb, None, transient)?))
        };
        let tile = self.page_or_new(cx, cy, || fresh)?;
        if Arc::get_mut(tile).is_none() {
            let Some(Storage::Dense(page)) = tile.storage() else { return None; };
            *tile = Arc::new(page.fork(rgb, transient)?);
        }
        let current = Arc::get_mut(tile)?;
        let Some(Storage::Dense(page)) = current.storage_mut() else { return None; };
        let Samples::Alpha(_, data) = page.encoded.get_mut().unwrap_or_else(|e| e.into_inner()).as_mut()?
            else { return None; };
        data[range].copy_from_slice(src);
        page.source = None;
        Some(true)
    }

    /// The history writer splits spans at tile boundaries before calling.
    #[cfg(test)]
    pub(crate) fn write_pigment(&mut self, x: u32, y: u32, rgb: [u16; 3], src: &[Color]) -> bool {
        self.deposit_pigment(x, y, rgb, src, false)
    }

    pub(crate) fn deposit_pigment(&mut self, x: u32, y: u32, rgb: [u16; 3], src: &[Color], transient: bool) -> bool {
        let [cx, cy] = coord(x, y);
        let start = offset(x, y);
        assert!(src.len() <= SIDE - start % SIDE);
        let exact = compatible(rgb, src);
        #[cfg(feature = "heap-trace")]
        let mut failed = "directory";
        let Some(tile) = self.page_or_new(cx, cy, || {
            let fresh = if exact { Dense::new_ink(rgb, None, transient) } else { None }
                .or_else(|| Tile::blank_ink(CLEAR, transient, start));
            #[cfg(feature = "heap-trace")]
            if fresh.is_none() { failed = if exact { "ink_and_blank" } else { "blank" }; }
            Some(Arc::new(fresh?))
        }) else {
            #[cfg(feature = "heap-trace")]
            multiply::trace::failed(failed, self.tile([cx, cy]).map(AsRef::as_ref));
            return false;
        };
        if exact && Arc::get_mut(tile).is_none()
            && let Some(Storage::Dense(page)) = tile.storage()
            && let Some(next) = page.fork(rgb, transient)
        {
            *tile = Arc::new(next);
        }
        // Also detach existing Weak identities for durable caches. Never
        // update storage that can still be read by another owner.
        let range = start..start + src.len();
        if exact && let Some(current) = Arc::get_mut(tile)
            && let Some(Storage::Dense(page)) = current.storage_mut()
            && page.opaque.is_none()
            && let Some(Samples::Alpha(t, data)) = page.encoded.get_mut().unwrap_or_else(|e|e.into_inner())
            && t.rgb == rgb
        {
            debug_assert!(t.clear_zero);
            for (a, p) in data[range].iter_mut().zip(src) { *a = p[3]; }
            debug_assert!(page.full.get().is_none());
            page.source = None;
            return true;
        }
        if matches!(tile.storage(), Some(Storage::Dense(_))) && mixed::write(tile, rgb, start, src, transient) {
            return true;
        }
        let Some(target) = Tile::working_span(tile, transient, start, src.len()) else {
            if let Some(next) = tile.patch_live_ink(start, src, rgb, exact) {
                *tile = Arc::new(next);
                #[cfg(feature = "heap-trace")]
                {
                    use std::io::Write;
                    let _ = writeln!(std::io::stderr().lock(), "lean_step ink_span_recovered");
                }
                return true;
            }
            #[cfg(feature = "heap-trace")]
            multiply::trace::failed("working_span", Some(tile));
            return false;
        };
        target.copy_from_slice(src);
        true
    }
}

#[inline]
fn byte(v: u16) -> u8 {
    let t = v.saturating_add(128);
    ((t - (t >> 8)) >> 8) as u8
}

impl Tile {
    /// Fully byte-expanded RGBA is a fixed point of the regular
    /// eight-bit quantizer. Reusing this page avoids an expansion and
    /// a second conversion after an ordered final pass.
    pub(in crate::tiles) fn stored_rgba8(&self) -> bool {
        let Some(Storage::Dense(page)) = self.storage() else { return false; };
        page.opaque.is_some() && matches!(
            page.encoded.read().unwrap_or_else(|e| e.into_inner()).as_ref(),
            Some(Samples::Rgba8(_)))
    }

    /// The display still owns the full working page. Write final 8-bit
    /// values into their own half-size page instead of copying all 16-bit
    /// words only to overwrite them. Skip sparse and uniform candidates
    /// so the ordinary blank or repeated-row encoder remains available.
    pub(in crate::tiles) fn quantized_prefix(&self) -> Option<Self> {
        let Some(Storage::Raw(src)) = self.storage() else { return None; };
        let mut marked = 0;
        let mut varied = 0;
        for y in (2..SIDE).step_by(8) {
            let row = &src[y*SIDE..][..SIDE];
            for x in (3..SIDE).step_by(16) {
                marked += usize::from(row[x][3] >= 129);
                varied += usize::from(row[x][..3] != row[x+1][..3]);
            }
        }
        if marked < 48 || varied < 8 { return None; }
        // A fixed group of 16 RGBA pixels lets the compiler use packed
        // integer operations without changing the rounding rule. Each
        // full page has an integral number of groups, including padding.
        let (groups, tail) = src.as_flattened().as_chunks::<64>();
        if !tail.is_empty() { return None; }
        // Follow the writer's backing choice. A heap prefix may be
        // reusing pigment buffers released by the preceding band.
        let pixels = if matches!(src, RawPage::Anonymous(_)) {
            let mut pixels = RawPage::<[u8; 4]>::zeroed(true)?;
            let (output, _) = pixels.as_flattened_mut().as_chunks_mut::<64>();
            for (dst, &channels) in output.iter_mut().zip(groups) {
                *dst = channels.map(byte);
            }
            pixels
        } else {
            let mut pixels = Vec::new();
            pixels.try_reserve_exact(PIXELS).ok()?;
            for &channels in groups {
                let row = channels.map(byte);
                pixels.extend_from_slice(row.as_chunks::<4>().0);
            }
            pixels.into_boxed_slice().into()
        };
        let opaque = pixels.iter().all(|c| c[3] == 255);
        let data = Samples::Rgba8(pixels);
        Some(Self::new(Storage::Dense(Dense::pigment(data, Some(opaque))?)))
    }

    /// Convert directly from the A16 snapshot. An almost transparent
    /// pigment may quantize to zero but must keep its original rounded
    /// RGB, even when the same tile also contains transparent black.
    pub(in crate::tiles) fn quantized_ink(&self, w: usize, h: usize) -> Option<Self> {
        let Some(Storage::Dense(page)) = self.storage() else { return None; };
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
        let transient = matches!(data, RawPage::Anonymous(_));
        let samples = if clear && hidden {
            Samples::Rgba8(packed_plane(&data[..], transient, |&a| {
                if a == 0 { [0;4] } else { [r,g,b,byte(a)] }
            })?)
        } else {
            let alpha = packed_plane(&data[..], transient, |&a| byte(a))?;
            // Let ordinary pruning withdraw a fully empty quantized page.
            if (r | g | b) == 0 && alpha.iter().all(|&a| a == 0) { return None; }
            let rgb = [r,g,b].map(|v| u16::from(v)*257);
            Samples::Alpha8(Tint { rgb, clear_zero: clear }, alpha)
        };
        Some(Self::new(Storage::Dense(Dense::pigment(samples, Some(opaque))?)))
    }
}

#[cfg(test)]
mod tests;
#[cfg(test)]
mod conversion;
