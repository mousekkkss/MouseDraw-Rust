//! A second pigment may differ in just one color channel. Preserve that
//! channel and alpha in full precision from the first mixed span. Decisions
//! use the actual raster output, never just the brush settings.
use super::*;

fn put(data: &mut [[u16; 2]], at: usize, channel: usize, src: &[Color]) {
    for (pair, p) in data[at..].iter_mut().zip(src) {
        *pair = [p[channel], p[3]];
    }
}

impl Dense {
    // A published page or a single-pigment page needs a new allocation.
    // Hold the read guard through the copy so a simultaneous promotion
    // can never replace the pixels while this writer is consuming them.
    fn mixed_copy(&self, rgb: [u16; 3], at: usize, src: &[Color], transient: bool) -> Option<Tile> {
        if self.opaque.is_some() { return None; }
        let guard = self.encoded.read().unwrap_or_else(|e| e.into_inner());
        let mut data: RawPage<[u16; 2]>;
        let (order, fixed, lane) = match guard.as_ref()? {
            Samples::Alpha(t, alpha) if t.clear_zero => {
                let (order, fixed) = duo::Order::glaze(t.rgb, rgb)?;
                if !order.accepts(fixed, src) { return None; }
                let lane = order.channel()?;
                data = RawPage::zeroed(transient)?;
                for (pair, &a) in data.iter_mut().zip(alpha.iter()) {
                    *pair = [if a == 0 { 0 } else { t.rgb[lane] }, a];
                }
                (order, fixed, lane)
            }
            Samples::Pair(order, fixed, old) => {
                let lane = order.channel()?;
                if !order.accepts(*fixed, src) { return None; }
                data = RawPage::zeroed(transient)?;
                data.copy_from_slice(old);
                (*order, *fixed, lane)
            }
            _ => return None,
        };
        put(&mut data, at, lane, src);
        let pair = Samples::Pair(order, fixed, data);
        Some(Tile::new(Storage::Dense(Self::pigment(pair, None))))
    }
}

pub(super) fn write(tile: &mut Arc<Tile>, rgb: [u16; 3], at: usize, src: &[Color], transient: bool) -> bool {
    if let Some(current) = Arc::get_mut(tile)
        && let Storage::Dense(page) = &mut current.storage
        && page.opaque.is_none()
        && let Some(Samples::Pair(order, fixed, data)) =
            page.encoded.get_mut().unwrap_or_else(|e| e.into_inner())
    {
        let Some(lane) = order.channel() else { return false; };
        if !order.accepts(*fixed, src) { return false; }
        current.opaque.take();
        page.source = None;
        put(data, at, lane, src);
        return true;
    }
    let Storage::Dense(page) = &tile.storage else { return false; };
    let Some(next) = page.mixed_copy(rgb, at, src, transient) else { return false; };
    *tile = Arc::new(next);
    true
}

#[cfg(test)]
mod tests;
