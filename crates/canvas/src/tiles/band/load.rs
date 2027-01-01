//! Ordered history already knows every coordinate before decoding any
//! pixels. Reserve all row vectors while the pixel working set is small.
use super::*;
use crate::Coord;
use std::collections::VecDeque;

impl Tiles {
    /// Decode a plane in input order. A refused directory reservation
    /// returns Ok(None), and a reader error discards the unpublished plane.
    /// Unsorted input retains set() semantics, including last write wins.
    pub fn try_load_pages<T, E>(
        entries: &[(Coord, T)], mut read: impl FnMut(&T) -> Result<Arc<Tile>, E>,
    ) -> Result<Option<Self>, E> {
        Self::try_load_present(entries, |_, item| read(item).map(Some))
    }

    /// Pre-reserve the same directory for a recovering reader. A missing
    /// page creates no tile, not even a transparent one. This matters for
    /// masks, where implicit pixels can have a nonzero default.
    pub fn try_load_present<T, E>(
        entries: &[(Coord, T)],
        mut read: impl FnMut(Coord, &T) -> Result<Option<Arc<Tile>>, E>,
    ) -> Result<Option<Self>, E> {
        if entries.len() <= SMALL {
            let Some(mut plane) = Self::for_load(entries.len()) else { return Ok(None); };
            for (coord, item) in entries {
                if let Some(page) = read(*coord, item)? { plane.set(*coord, Some(page)); }
            }
            return Ok(Some(plane));
        }

        let mut count = 1;
        for pair in entries.windows(2) {
            let [x, y] = pair[0].0;
            let [next_x, next_y] = pair[1].0;
            if key(x, y) >= key(next_x, next_y) {
                let mut plane = Self::default();
                for ([x, y], item) in entries {
                    let Some(page) = read([*x, *y], item)? else { continue; };
                    let Some(slot) = plane.page_or_new(*x, *y, || Some(page.clone())) else {
                        return Ok(None);
                    };
                    *slot = page;
                }
                return Ok(Some(plane));
            }
            count += usize::from(next_y != y);
        }

        // Use the root allocation itself as a queue. Only multi-column
        // rows need storage now. Pop each pending buffer before appending
        // its completed row. At every step the queue holds at most count
        // rows, including singletons. Both Vec conversions reuse storage.
        let Some(rows) = reserved::<Entry>(count) else { return Ok(None); };
        #[cfg(test)]
        let allocation = rows.as_ptr();
        let mut rows = VecDeque::from(rows);
        let groups = || entries.chunk_by(|a, b| a.0[1] == b.0[1]);
        for group in groups().filter(|g| g.len() > 1) {
            let Some(slots) = reserved(group.len()) else { return Ok(None); };
            rows.push_back((group[0].0[1], Band::Shared(Arc::new(slots))));
        }
        let mut plane = Self::default();
        for group in groups() {
            let y = group[0].0[1];
            let band = if let [([x, _], item)] = group {
                let Some(page) = read([*x, y], item)? else { continue; };
                Band::One((*x, page))
            } else {
                let Some((expected, Band::Shared(mut slots))) = rows.pop_front() else {
                    unreachable!("multi-column rows are reserved in input order");
                };
                debug_assert_eq!(expected, y);
                let target = Arc::get_mut(&mut slots).unwrap();
                debug_assert!(target.capacity() >= group.len());
                for ([x, _], item) in group {
                    if let Some(page) = read([*x, y], item)? { target.push((*x, page)); }
                }
                match target.len() {
                    0 => continue,
                    1 => Band::One(target.pop().unwrap()),
                    _ => Band::Shared(slots),
                }
            };
            debug_assert!(rows.len() < rows.capacity());
            rows.push_back((y, band));
        }
        Arc::get_mut(&mut plane.0).unwrap().rows = rows.into();
        #[cfg(test)]
        assert!(allocation == plane.0.rows.as_ptr(), "root storage changed during decode");
        Ok(Some(plane))
    }
}

#[test]
fn repaired_directories_skip_whole_bands_and_keep_implicit_mask_pixels_absent() {
    let mut pixels = Tiles::default();
    pixels.row_mut(0, 0, 128)[0] = [3, 7, 17, 0];
    let page = pixels.tile([0, 0]).unwrap();
    let mut entries: Vec<_> = (0..80u32).map(|i| ([i % 8, i / 8], i)).collect();
    for reverse in [false, true] {
        if reverse { entries.reverse(); }
        for n in [7, 32, 33, 80] {
            for all_missing in [false, true] {
                let keep = |[x, y]: Coord| !all_missing && (y % 3 == 0 || y % 3 == 1 && x == 4);
                let mut read = 0;
                let output = Tiles::try_load_present(&entries[..n], |key, &index| {
                    assert_eq!(key, [index % 8, index / 8]);
                    read += 1;
                    Ok::<_, ()>(keep(key).then(|| page.clone()))
                }).unwrap().unwrap();
                assert_eq!(read, n);
                assert_eq!(output.len(), entries[..n].iter().filter(|v| keep(v.0)).count());
                for (i, &(key, _)) in entries.iter().enumerate() {
                    assert_eq!(output.tile(key).is_some(), i < n && keep(key));
                }
                assert_eq!(output.iter().count(), output.len());
            }
        }
    }
}
