//! A checked, one-pointer dense record. Stable Rust's Box::new aborts
//! on failure. Reserve one element before publishing any tile instead.
use super::*;
use std::ops::{Deref, DerefMut};

pub(in crate::tiles) struct Handle(Box<[Dense; 1]>);

impl Deref for Handle {
    type Target = Dense;
    fn deref(&self) -> &Dense { &self.0[0] }
}

impl DerefMut for Handle {
    fn deref_mut(&mut self) -> &mut Dense { &mut self.0[0] }
}

#[cfg(test)]
thread_local! {
    pub(in crate::tiles::rows::dense) static DENY: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

impl Handle {
    pub(super) fn new(value: Dense) -> Option<Self> {
        let mut slot = Vec::new();
        let count = 1;
        #[cfg(test)]
        let count = if DENY.replace(false) { usize::MAX } else { count };
        slot.try_reserve_exact(count).ok()?;
        slot.push(value);
        Some(Self(slot.into_boxed_slice().try_into().ok()?))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn deny<T>(work: impl FnOnce() -> T) -> T {
        assert!(!DENY.replace(true));
        let result = work();
        assert!(!DENY.replace(false), "the injected allocation was never attempted");
        result
    }

    #[test]
    fn a_failed_terminal_header_never_replaces_pixels_or_a_live_alias() {
        assert_eq!(size_of::<Handle>(), size_of::<usize>());
        let mut plane = Tiles::default();
        let tint = [417, 1973, 527];
        let baseline = [3121, 3104, 2345, 43001];
        plane.row_mut(0,0,128)[..128].fill(baseline);
        let copy = plane.clone();
        let token = copy.token();
        assert!(!deny(|| plane.write_multiply(&copy, 0, 0, tint, &[10001; SIDE])));
        assert!(token.matches(&plane));
        assert_eq!(plane.pixel(0,0), baseline);
        assert!(plane.write_multiply(&copy, 0, 0, tint, &[10001; SIDE]));
        assert_ne!(plane.pixel(0,0), baseline);
        assert_eq!(copy.pixel(0,0), baseline);
    }

    #[test]
    fn cold_descriptor_failure_drops_the_unpublished_payload_and_allows_reread() {
        let source: Vec<Color> = (0..PIXELS).map(|i|
            [25111, 18003, 145, (i as u16).wrapping_mul(39111)]
        ).collect();
        assert!(deny(|| Tile::compact_mapped_samples(&source)).is_none());
        assert!(Tile::compact_mapped_samples(&source).unwrap().matches_pixels(&source));
        assert!(deny(|| Tile::split_samples(&source)).is_none());
        assert!(Tile::split_samples(&source).unwrap().matches_pixels(&source));
    }
}
