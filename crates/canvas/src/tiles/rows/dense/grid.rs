//! A caller-supplied, clipped grid from a single page. Keep the lock
//! inside this read. Two layers and their masks may alias the same tile.
use super::*;

struct Grid<'a> {
    x: &'a [u8],
    y: &'a [u8],
    stride: usize,
    dst: &'a mut [Color],
}

impl Grid<'_> {
    #[inline]
    fn copy(self, mut fetch: impl FnMut(usize) -> Color) {
        for (&y, dst) in self.y.iter().zip(self.dst.chunks_mut(self.stride)) {
            let at = usize::from(y) * SIDE;
            for (slot, &x) in dst.iter_mut().zip(self.x) {
                *slot = fetch(at + usize::from(x));
            }
        }
    }
}

impl Tile {
    /// Sample a Cartesian product of page-local positions. The last row
    /// needs no trailing padding and all unrequested pixels stay untouched.
    pub fn copy_grid(&self, x: &[u8], y: &[u8], stride: usize, dst: &mut [Color]) {
        if x.is_empty() || y.is_empty() { return; }
        assert!(stride >= x.len() && dst.len() >= x.len()
            && (dst.len() - x.len()) / stride >= y.len() - 1);
        assert!(x.iter().chain(y).all(|&v| usize::from(v) < SIDE));
        let grid = Grid { x, y, stride, dst };
        let Some(storage) = self.storage() else {
            return self.loaded().unwrap().grid(x, y, stride, grid.dst);
        };
        let Storage::Dense(page) = storage else {
            match storage {
                Storage::Raw(raw) => grid.copy(|i| raw[i]),
                Storage::Solid(p) => grid.copy(|_| p.value),
                Storage::Ramp(p) => {
                    if let Some(raw) = p.full.get() { grid.copy(|i| raw[i]); }
                    else { p.lines.copy_grid(x, y, stride, grid.dst); }
                }
                Storage::Rows(r) => grid.copy(|i| r.row(i / SIDE)[i % SIDE]),
                Storage::Dense(_) => unreachable!(),
            }
            return;
        };
        if let Some(raw) = page.full.get() {
            grid.copy(|i| raw[i]);
            return;
        }
        let guard = page.encoded.read().unwrap_or_else(|e| e.into_inner());
        match &*guard {
            Some(Samples::Palette(v)) => grid.copy(|i| v.pixel(i)),
            Some(Samples::Pair(order, fixed, src)) => grid.copy(|i| order.pixel(*fixed, src[i])),
            Some(Samples::Coat(v)) => grid.copy(|i| v.pixel(i)),
            Some(Samples::Strips(v)) => grid.copy(|i| v.pixel(i)),
            Some(Samples::Ranges(v)) => grid.copy(|i| v.pixel(i)),
            Some(Samples::Multiply(v)) => grid.copy(|i| v.pixel(i)),
            Some(Samples::First(v, origin)) => grid.copy(|i| v.pixel(*origin, i)),
            Some(Samples::Ramps(v)) => v.copy_grid(x, y, stride, grid.dst),
            Some(Samples::Sparse(v)) => grid.copy(|i| v.pixel(i / SIDE, i % SIDE)),
            Some(Samples::Alpha(t, a)) => grid.copy(|i| t.pixel(a[i])),
            Some(Samples::Alpha8(t, a)) => grid.copy(|i| t.pixel(u16::from(a[i]) * 257)),
            Some(Samples::Rgb8(a, data)) => grid.copy(|i| {
                let [r, g, b] = data[i];
                [u16::from(r)*257, u16::from(g)*257, u16::from(b)*257, *a]
            }),
            Some(Samples::SharedBytes(_, data)) => grid.copy(|i| data.pixel(i)),
            Some(Samples::Rgb16(a, data)) => grid.copy(|i| {
                let [r, g, b] = data[i];
                [r, g, b, *a]
            }),
            Some(Samples::Rgba8(data)) => grid.copy(|i| data[i].map(|v| u16::from(v)*257)),
            None => {
                let raw = page.full.get().unwrap();
                grid.copy(|i| raw[i]);
            }
        }
    }
}

#[test]
fn page_grid_preserves_unused_strides_duplicates_and_unsorted_coordinates() {
    let x = [1u8, 127, 27, 27, 0, 4, 12];
    let y = [126u8, 127, 0, 60, 33, 33, 1];
    let blank = [1314; 4];
    for kind in 0..10 {
        let pixels: Vec<_> = (0..PIXELS).map(|i| {
            let v = (i as u16).wrapping_mul(21413);
            let a = u16::from(v as u8) * 257;
            match kind {
                0 => [v, !v, v, a],
                1 => if i % 19 == 0 { [v, v, v, 65534] } else { CLEAR },
                2 => [v % 3, v % 3, 25312, 65535],
                3 => [12345, 54321, 33333, v],
                4 => [30583, 5140, 65535, a],
                5 => [a, !a, a, 65534],
                6 => [v, !v, v, 65534],
                7 => [a, !a, a, a],
                8 => [i as u16 % SIDE as u16, 1924, 3, 4],
                _ => [7; 4],
            }
        }).collect();
        let tile = if kind == 0 { Tile::from_pixels(pixels.clone()).unwrap() }
            else { Tile::compact_samples(&pixels, true).unwrap() };
        for promoted in [false, true] {
            if promoted { let _ = tile.pixels(); }
            let before = tile.buffer_bytes();
            let mut out = [blank; 67];
            tile.copy_grid(&x, &y, 10, &mut out);
            for (i, &col) in out.iter().enumerate() {
                let expected = if i % 10 < x.len() {
                    pixels[usize::from(y[i/10]) * SIDE + usize::from(x[i%10])]
                } else { blank };
                assert_eq!(col, expected, "{kind} {i}");
            }
            assert_eq!(tile.buffer_bytes(), before);
            tile.copy_grid(&[], &y, 0, &mut []);
        }
    }
}
