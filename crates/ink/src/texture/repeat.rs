//! A fixed sheet repeats the same four bilinear texels across the stroke.
//! Keep their original f32 values and horizontal differences, never the
//! interpolated contact weight. A stroke owns one immutable brush and the
//! same reduction level for every stationary sample.
use super::{Address, View};

const MAX: usize = 16_384;

#[derive(Default)]
pub(crate) struct Repeat {
    visits: usize,
    table: Option<Table>,
}

struct Table {
    width: u32,
    height: u32,
    taps: Vec<[f32; 4]>,
}

impl Table {
    fn build(v: View<'_>) -> Option<Self> {
        if v.data.len() > MAX { return None; }
        let mut taps = Vec::new();
        taps.try_reserve_exact(v.data.len()).ok()?;
        for y in 0..v.h {
            let next = (y + 1) % v.h;
            for x in 0..v.w {
                let right = (x + 1) % v.w;
                let a = v.texel(x, y);
                let b = v.texel(x, next);
                taps.push([a, v.texel(right, y) - a, b, v.texel(right, next) - b]);
            }
        }
        Some(Self { width: v.w, height: v.h, taps })
    }

    #[inline(always)]
    fn sample<const MASK: bool>(&self, u: f32, v: f32) -> f32 {
        let axis = |p: f32, len: u32| {
            let at = p * len as f32 - 0.5;
            let low = at.floor();
            let i = low as i32;
            let pos = if MASK { (i as u32) & (len - 1) }
                else { i.rem_euclid(len as i32) as u32 };
            (pos, at - low)
        };
        let (x, tx) = axis(u, self.width);
        let (y, ty) = axis(v, self.height);
        let [a, dx, b, dy] = self.taps[(y * self.width + x) as usize];
        let top = a + dx * tx;
        let bottom = b + dy * tx;
        top + (bottom - top) * ty
    }

    fn project<const MASK: bool>(&self, x: u32, y: u32, axes: [f32;4], row: &mut [f32]) {
        let py = y as f32 + 0.5;
        for (i, dst) in row.iter_mut().enumerate() {
            let px = (x + i as u32) as f32 + 0.5;
            *dst = self.sample::<MASK>(px * axes[0] + py * axes[1], px * axes[2] + py * axes[3]);
        }
    }
}

impl Repeat {
    /// Do not build a table for a small tap or retry an allocation after
    /// failure. The bound is 256 KiB per active worker, freed at stroke end.
    pub(crate) fn project(&mut self, v: View<'_>, address: Address, axes: [f32;4],
                          [x,y]: [u32;2], row: &mut [f32]) -> bool {
        if !matches!(address, Address::Repeat | Address::RepeatPowerOfTwo) { return false; }
        if self.table.is_none() {
            if self.visits == usize::MAX || v.data.len() > MAX { return false; }
            self.visits = self.visits.saturating_add(row.len());
            if self.visits < (4 * v.data.len()).max(4096) { return false; }
            self.visits = usize::MAX;
            self.table = Table::build(v);
        }
        let Some(table) = &self.table else { return false; };
        if (table.width, table.height) != (v.w, v.h) { return false; }
        if matches!(address, Address::RepeatPowerOfTwo) {
            table.project::<true>(x, y, axes, row);
        } else {
            table.project::<false>(x, y, axes, row);
        }
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wrap_seams_clipping_and_fractional_offsets_match_every_f32_bit() {
        for (w,h) in [(1,1), (64,32), (67,59), (1,127), (97,89), (128,128)] {
            let words: Vec<_> = (0..w*h).map(|i:u32| (i.wrapping_mul(763291)>>4) as u16).collect();
            let view = View { w, h, data: &words, rgb: None };
            let table = Table::build(view).unwrap();
            let positions = [0., -0., 1., -1., -15.2, 1023.9, 17390.1, -65536.01, 1e10, -1e10];
            for i in 0..32768 {
                let u = if i%3 == 0 { positions[i%10] } else { (i as f32 * 0.81 - 97.5) / w as f32 };
                let v = if i%4 == 0 { positions[i%10] } else { (551.5 - i as f32 * 33.71) / h as f32 };
                let expected = view.sample(u,v,Address::Repeat).to_bits();
                assert_eq!(expected, table.sample::<false>(u,v).to_bits());
                if w.is_power_of_two() && h.is_power_of_two() {
                    assert_eq!(expected, table.sample::<true>(u,v).to_bits());
                }
            }
            let mut cache = Repeat::default();
            let mut row = [0.;128];
            let basis = [0.7, -1.01, 0.012, -0.43];
            assert!(!cache.project(view, Address::Repeat, basis, [0,0], &mut row));
            for y in 0..520 {
                if cache.project(view, view.repeat_mode(false), basis, [100,y], &mut row) {
                    for (i, sample) in row.iter().enumerate() {
                        let x=100.5+i as f32;
                        let py=y as f32+0.5;
                        let expected=view.sample(x*basis[0]+py*basis[1],x*basis[2]+py*basis[3],Address::Repeat);
                        assert_eq!(sample.to_bits(),expected.to_bits());
                    }
                }
            }
            assert!(cache.table.is_some());
        }
        let big=vec![0;129*128];
        assert!(Table::build(View { w:129,h:128,data:&big,rgb:None }).is_none());
    }
}
