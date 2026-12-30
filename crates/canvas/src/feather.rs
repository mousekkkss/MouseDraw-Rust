//! Non-destructive feather for hand-painted masks. Radius is expressed in
//! document pixels. A projection never replaces raw pixels in a document,
//! undo state, project or synchronization message.
use crate::effect::OLD_ROW;
use crate::{
    Coord, Layer, Tile, Tiles,
    tiles::{self, EDGE, PIXELS, SIDE, TilesToken},
};
use std::{
    cell::RefCell,
    collections::VecDeque,
    sync::{Arc, Mutex, Weak},
};

mod kernel;
mod source;
pub use kernel::Kernel;
pub use source::{Source, Stamp};
#[cfg(test)]
mod tests;

const PSD: &str = "psd.feather";
const MAX: f64 = 512.;
const MAX_ROWS: usize = 8 << 20;
const SHARED_PAGES: usize = 128;

fn bounded(n: f64) -> f64 {
    if n.is_finite() { n.clamp(0., MAX) } else { 0. }
}

#[derive(serde::Deserialize)]
struct Hint {
    #[serde(rename = "maskFeather")]
    feather: Option<f64>,
}

struct Radius {
    row: Weak<str>,
    px: Option<f64>,
}

thread_local! {
    // Do not reparse an entire layer descriptor for each sampled pixel.
    // Weak identities also distinguish a second allocation after undo.
    static RADII: RefCell<VecDeque<Radius>> = const { RefCell::new(VecDeque::new()) };
    static LOCAL: RefCell<VecDeque<Page>> = const { RefCell::new(VecDeque::new()) };
}

fn legacy(row: &Arc<str>) -> Option<f64> {
    if row.len() > MAX_ROWS {
        return None;
    }
    RADII.with(|cell| {
        let mut recent = cell.borrow_mut();
        if let Some(item) = recent
            .iter()
            .find(|v| std::ptr::eq(v.row.as_ptr(), Arc::as_ptr(row)))
        {
            return item.px;
        }
        let px = serde_json::from_str::<Hint>(row)
            .ok()
            .and_then(|h| h.feather);
        if recent.len() >= 32 {
            recent.pop_back();
        }
        recent.push_front(Radius {
            row: Arc::downgrade(row),
            px,
        });
        px
    })
}

impl Layer {
    /// Read older native PSD imports and MDS rows without rewriting either.
    pub fn mask_feather(&self) -> f64 {
        self.metadata
            .get(OLD_ROW)
            .and_then(legacy)
            .or_else(|| self.metadata.get(PSD)?.parse().ok())
            .map_or(0., bounded)
    }
    pub fn set_mask_feather(&mut self, px: f64) -> Result<(), String> {
        if !px.is_finite() || !(0.0..=MAX).contains(&px) {
            return Err("蒙版羽化半径应在 0 到 512 像素之间".into());
        }
        if self.mask_feather() == px && !self.metadata.contains_key(PSD) {
            return Ok(());
        }
        let mut row = match self.metadata.get(OLD_ROW) {
            Some(text) if text.len() > MAX_ROWS => return Err("蒙版图层扩展信息过大".into()),
            Some(text) => serde_json::from_str::<serde_json::Map<String, serde_json::Value>>(text)
                .map_err(|_| "无法更新蒙版图层的扩展信息")?,
            None => serde_json::Map::new(),
        };
        if px == 0. {
            row.remove("maskFeather");
        } else {
            row.insert("maskFeather".into(), px.into());
        }
        if row.is_empty() {
            self.metadata.remove(OLD_ROW);
        } else {
            let text = serde_json::to_string(&row).map_err(|e| e.to_string())?;
            if text.len() > MAX_ROWS {
                return Err("蒙版图层扩展信息过大".into());
            }
            self.metadata.insert(OLD_ROW.into(), text.into());
        }
        self.metadata.remove(PSD);
        Ok(())
    }

    /// Alpha before density. Disabled masks can still be inspected or applied
    /// explicitly. Callers decide whether the mask participates in the stack.
    pub fn mask_tile(&self, size: Coord, key: Coord) -> Option<Arc<Tile>> {
        let input = self.mask.as_ref()?;
        let radius = self.mask_feather();
        if radius == 0. {
            return input.tile(key).cloned();
        }
        let spec = Spec {
            size,
            base: self.mask_default,
            radius,
        };
        project(input, spec, key)
    }
    pub fn mask_weight_at(&self, size: Coord, x: u32, y: u32) -> u16 {
        if self.mask.is_none() || !self.mask_enabled || self.mask_density == 0 {
            return u16::MAX;
        }
        if self.mask_feather() == 0. {
            return self.mask_weight(x, y);
        }
        let page = self.mask_tile(size, tiles::coord(x, y));
        self.mask_strength(page.map_or(self.mask_default, |p| p.pixels()[tiles::offset(x, y)][3]))
    }
    pub fn mask_halo(&self) -> u32 {
        if !self.mask_enabled || self.mask_density == 0 || self.mask.is_none() {
            return 0;
        }
        let r = self.mask_feather();
        if r == 0. {
            return 0;
        }
        if r <= 4. {
            return (4. * r).ceil() as u32;
        }
        Kernel::new(r, true).halo() as u32
    }
}

#[derive(Clone, Copy, PartialEq)]
struct Spec {
    size: Coord,
    base: u16,
    radius: f64,
}

#[derive(Clone)]
struct Page {
    input: source::Block,
    spec: Spec,
    coord: Coord,
    tile: Option<Arc<Tile>>,
}
impl Page {
    fn fits(&self, mask: &Tiles, spec: Spec, key: Coord) -> bool {
        self.coord == key && self.spec == spec && self.input.matches(mask)
    }
}
static SHARED: Mutex<VecDeque<Page>> = Mutex::new(VecDeque::new());

pub fn trim() {
    LOCAL.with(|c| c.borrow_mut().clear());
    RADII.with(|c| c.borrow_mut().clear());
    SHARED.lock().unwrap_or_else(|e| e.into_inner()).clear();
}
fn remember(page: Page) -> Option<Arc<Tile>> {
    LOCAL.with(|cell| {
        let mut recent = cell.borrow_mut();
        if recent.len() >= 4 {
            recent.pop_back();
        }
        recent.push_front(page.clone());
    });
    page.tile
}

fn project(mask: &Tiles, spec: Spec, key: Coord) -> Option<Arc<Tile>> {
    if key[0] >= spec.size[0].div_ceil(EDGE) || key[1] >= spec.size[1].div_ceil(EDGE) {
        return None;
    }
    if let Some(value) = LOCAL.with(|cell| {
        cell.borrow()
            .iter()
            .find(|p| p.fits(mask, spec, key))
            .map(|p| p.tile.clone())
    }) {
        return value;
    }
    {
        let mut cache = SHARED.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(i) = cache.iter().position(|p| p.fits(mask, spec, key)) {
            let page = cache.remove(i).unwrap();
            cache.push_front(page.clone());
            return remember(page);
        }
    }
    // Blurring is independent of the shared lock. Wide kernels amortize
    // their halo across adjacent requests instead of expanding a full sheet.
    let pages = compute(mask, spec, key);
    let mut cache = SHARED.lock().unwrap_or_else(|e| e.into_inner());
    let mut answer = None;
    for p in pages {
        let page = if let Some(found) = cache.iter().find(|q| q.fits(mask, spec, p.coord)) {
            found.clone()
        } else {
            if cache.len() >= SHARED_PAGES {
                cache.pop_back();
            }
            cache.push_front(p.clone());
            p
        };
        if page.coord == key {
            answer = Some(page);
        }
    }
    drop(cache);
    remember(answer.expect("the requested mask page belongs to its block"))
}

/// Read a sparse alpha span once per source row. Outside the image the
/// boundary is transparent even for a reveal-all mask with a white default.
fn compute(mask: &Tiles, spec: Spec, key: Coord) -> Vec<Page> {
    let k = Kernel::new(spec.radius, true);
    let halo = k.halo();
    let block = if halo >= SIDE { 2 } else { 1 };
    let origin = key.map(|n| n / block * block);
    let [x, y] = origin.map(|v| v as usize * SIDE);
    let [w, h] = spec.size.map(|v| v as usize);
    let extent = block as usize * SIDE;
    let (ow, oh) = (extent.min(w - x), extent.min(h - y));
    let left = x.saturating_sub(halo);
    let top = y.saturating_sub(halo);
    let right = w.min(x + ow + halo);
    let bottom = h.min(y + oh + halo);
    let lo = tiles::coord(left as u32, top as u32);
    let hi = tiles::coord((right - 1) as u32, (bottom - 1) as u32);
    let untouched = mask.window(lo, hi).next().is_none();
    let interior = x >= halo && y >= halo && x + ow + halo <= w && y + oh + halo <= h;
    let constant = untouched && (spec.base == 0 || interior);
    let nx = ow.div_ceil(SIDE);
    let ny = oh.div_ceil(SIDE);
    let mut pages = Vec::with_capacity(nx * ny);
    let input = source::Block::new(mask, lo, hi);
    for j in 0..ny {
        for i in 0..nx {
            pages.push(Page {
                input: input.clone(),
                spec,
                coord: [origin[0] + i as u32, origin[1] + j as u32],
                tile: None,
            });
        }
    }
    if constant {
        return pages;
    }

    // Horizontal filtering retains only the columns to be returned.
    // Even a 512px radius needs at most 256 * 3328 floating point values.
    let rows = bottom - top;
    let mut strip = vec![0.; ow * rows];
    let mut line = vec![0.; right - left];
    let mut pad = Vec::new();
    let mut flat = vec![f64::from(spec.base); right - left];
    k.line(&mut flat, false, &mut pad);
    for (r, slice) in strip.chunks_exact_mut(ow).enumerate() {
        let yy = (top + r) as u32;
        let ty = yy / EDGE;
        let mut read = mask.window([lo[0], ty], [hi[0], ty]).peekable();
        if read.peek().is_none() {
            slice.copy_from_slice(&flat[x - left..x - left + ow]);
            continue;
        }
        line.fill(f64::from(spec.base));
        for ([cx, _], page) in read {
            let start = cx as usize * SIDE;
            let a = start.max(left);
            let b = (start + SIDE).min(right);
            let p = tiles::offset(a as u32, yy);
            for (v, c) in line[a - left..b - left]
                .iter_mut()
                .zip(&page.pixels()[p..p + b - a])
            {
                *v = f64::from(c[3]);
            }
        }
        k.line(&mut line, false, &mut pad);
        slice.copy_from_slice(&line[x - left..x - left + ow]);
    }
    let mut output = vec![vec![[0u16; 4]; PIXELS]; pages.len()];
    line.resize(rows, 0.);
    for col in 0..ow {
        for (r, v) in line.iter_mut().enumerate() {
            *v = strip[r * ow + col];
        }
        k.line(&mut line, false, &mut pad);
        for (r, v) in line[y - top..y - top + oh].iter().enumerate() {
            let page = r / SIDE * nx + col / SIDE;
            output[page][r % SIDE * SIDE + col % SIDE][3] = v.round().clamp(0., 65535.) as u16;
        }
    }
    for (p, words) in pages.iter_mut().zip(output) {
        if !words.iter().all(|v| v[3] == spec.base) {
            p.tile = Tile::from_pixels(words).map(Arc::new);
        }
    }
    pages
}
