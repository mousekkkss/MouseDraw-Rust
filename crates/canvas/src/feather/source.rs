//! A scene can retain a cheap reference to a raw mask without actually
//! filtering it. Its output identity must survive eviction from the small
//! CPU cache, and must include the halo on all four sides of a tile.
use super::*;

#[derive(Clone)]
pub struct Source {
    raw: Tiles,
    spec: Spec,
    reach: u32,
}

/// Weak dependencies never retain a private copy of a user mask. Most
/// feathers depend on a three by three window. Bound the extra identities
/// for wide kernels, falling back to invalidation by the entire plane.
pub struct Stamp {
    spec: Spec,
    dependencies: Dependencies,
}

struct Dependencies {
    root: TilesToken,
    low: Coord,
    high: Coord,
    cells: Option<Box<[(Coord, Weak<Tile>)]>>,
}

impl Dependencies {
    fn new(raw: &Tiles, low: Coord, high: Coord) -> Self {
        let mut cells = Vec::new();
        for (key, tile) in raw.window(low, high) {
            if cells.len() == 16 {
                return Self {
                    root: raw.token(),
                    low,
                    high,
                    cells: None,
                };
            }
            cells.push((key, Arc::downgrade(tile)));
        }
        Self {
            root: raw.token(),
            low,
            high,
            cells: Some(cells.into_boxed_slice()),
        }
    }
    fn matches(&self, raw: &Tiles) -> bool {
        if self.root.matches(raw) {
            return true;
        }
        let Some(cells) = &self.cells else {
            return false;
        };
        let mut nearby = raw.window(self.low, self.high);
        for (key, page) in cells {
            let Some((coord, current)) = nearby.next() else {
                return false;
            };
            if *key != coord || page.as_ptr() != Arc::as_ptr(current) {
                return false;
            }
        }
        nearby.next().is_none()
    }
}

impl Source {
    pub fn capture(layer: &Layer, size: Coord) -> Option<Arc<Self>> {
        let raw = layer.mask.as_ref()?;
        if !layer.mask_enabled || layer.mask_density == 0 || size.contains(&0) {
            return None;
        }
        let radius = layer.mask_feather();
        if radius == 0. {
            return None;
        }
        Some(Arc::new(Self {
            raw: raw.clone(),
            spec: Spec {
                radius,
                base: layer.mask_default,
                size,
            },
            reach: layer.mask_halo().div_ceil(EDGE),
        }))
    }

    pub fn resolve(&self, key: Coord) -> Option<Arc<Tile>> {
        project(&self.raw, self.spec, key)
    }

    pub fn stamp(&self, key: Coord) -> Box<Stamp> {
        let low = key.map(|n| n.saturating_sub(self.reach));
        let high = std::array::from_fn(|i| {
            key[i]
                .saturating_add(self.reach)
                .min((self.spec.size[i] - 1) / EDGE)
        });
        Box::new(Stamp {
            spec: self.spec,
            dependencies: Dependencies::new(&self.raw, low, high),
        })
    }
}

impl Stamp {
    /// The render cache checks positions using its own coordinate key.
    pub fn matches(&self, current: &Source) -> bool {
        self.spec == current.spec && self.dependencies.matches(&current.raw)
    }
}

/// Large CPU blocks use the same dependency set for all their output pages.
#[derive(Clone)]
pub(super) struct Block(Arc<Dependencies>);
impl Block {
    pub(super) fn new(raw: &Tiles, low: Coord, high: Coord) -> Self {
        Self(Arc::new(Dependencies::new(raw, low, high)))
    }
    pub(super) fn matches(&self, raw: &Tiles) -> bool {
        self.0.matches(raw)
    }
}
