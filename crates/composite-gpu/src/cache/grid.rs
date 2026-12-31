//! A 65536 px page needs a 1 MiB address texture even with only one
//! visible tile. Keep a single mirror and patch the visible cells. A slot
//! can change without a pixel edit (e.g. atlas eviction), and vice versa.
use super::{Coord, Range, Stack};

#[derive(Default)]
pub(crate) struct Grid {
    pub cells: Vec<u32>,
    size: Coord,
    occupied: Range<usize>,
    remaining: usize,
    rows: Range<u32>,
}

impl Grid {
    pub(super) fn begin(&mut self, size: Coord) {
        if self.size != size {
            self.size = size;
            self.cells = vec![0; (size[0] * size[1]) as usize];
            self.remaining = 0;
            self.rows = 0..size[1];
        } else {
            self.rows = size[1]..0;
        }
    }

    fn mark(&mut self, row: u32) {
        self.rows.start = self.rows.start.min(row);
        self.rows.end = self.rows.end.max(row + 1);
    }

    pub(super) fn set(&mut self, [x, y]: Coord, value: u32) {
        let old = &mut self.cells[(y * self.size[0] + x) as usize];
        // Every coordinate occurs once. If all previous nonzero entries
        // were visited, there cannot be any stale cells to clear.
        self.remaining -= usize::from(*old != 0);
        if *old != value {
            *old = value;
            self.mark(y);
        }
    }

    pub(super) fn finish(&mut self, tiles: &[Stack]) -> Range<u32> {
        let width = self.size[0];
        let index = |s: &Stack| (s.coord[1] * width + s.coord[0]) as usize;
        // Scene emits stacks in row-major order. Only removals need to
        // inspect gaps between the new stacks, within the old footprint.
        if self.remaining != 0 {
            let mut start = self.occupied.start;
            let end = self.occupied.end;
            for next in tiles.iter().map(index).chain(std::iter::once(end)) {
                if next < start {
                    continue;
                }
                for i in start..next.min(end) {
                    if self.cells[i] != 0 {
                        self.cells[i] = 0;
                        self.mark(i as u32 / width);
                        self.remaining -= 1;
                        if self.remaining == 0 {
                            break;
                        }
                    }
                }
                if self.remaining == 0 {
                    break;
                }
                start = next + 1;
            }
            debug_assert_eq!(self.remaining, 0);
        }
        self.occupied = tiles.first().map_or(0, index)..tiles.last().map_or(0, |s| index(s) + 1);
        self.remaining = tiles.len();
        self.rows.clone()
    }
}
