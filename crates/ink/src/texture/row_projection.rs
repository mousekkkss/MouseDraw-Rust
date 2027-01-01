//! Paired projection cost of stationary sheets. Candidate kernels have
//! to match every f32 sample, including seams, before use by the renderer.
use super::*;
use std::{hint::black_box, time::Instant};

struct Table {
    w: u32,
    h: u32,
    inv: [u32;2],
    taps: Vec<[f32;4]>,
}

impl Table {
    fn new(view: View<'_>) -> Self {
        let (w,h) = (view.w, view.h);
        let mut taps = Vec::with_capacity(view.data.len());
        for y in 0..h {
            let next = (y+1)%h;
            for x in 0..w {
                let right = (x+1)%w;
                let a = view.texel(x,y);
                let b = view.texel(x,next);
                taps.push([a,view.texel(right,y)-a,b,view.texel(right,next)-b]);
            }
        }
        Self { w,h,inv:[reciprocal(w),reciprocal(h)],taps }
    }

    #[inline(always)]
    fn read<const METHOD: u8>(&self, u: f32, v: f32) -> f32 {
        let coord = |p: f32, len: u32, k: usize| {
            let q = p * len as f32 - 0.5;
            let (lower, word) = if METHOD == 2 {
                let i = q as i32;
                let n = i - i32::from((i as f32) > q);
                (n as f32,n)
            } else {
                let low=q.floor();
                (low,low as i32)
            };
            let first = if METHOD == 0 {
                word.rem_euclid(len as i32) as u32
            } else if METHOD == 3 {
                (word as u32)&(len-1)
            } else {
                wrap(word,len,self.inv[k])
            };
            (first,q-lower)
        };
        let (x,tx) = coord(u,self.w,0);
        let (y,ty) = coord(v,self.h,1);
        let [a,dx,b,dy] = self.taps[(y*self.w+x) as usize];
        let top = a + dx*tx;
        top + (b + dy*tx - top)*ty
    }
}

fn encode<const MODE:u8>(view:View<'_>, table:&Table, axes:[f32;4], row:&mut[f32], left:u32, y:u32) {
    let py = y as f32+0.5;
    let mask = view.w.is_power_of_two() && view.h.is_power_of_two();
    let address = if mask { Address::RepeatPowerOfTwo } else { Address::Repeat };
    let reciprocal = Address::RepeatBy(table.inv);
    for (i, sample) in row.iter_mut().enumerate() {
        let px = (left+i as u32) as f32+0.5;
        let u = px*axes[0]+py*axes[1];
        let v = px*axes[2]+py*axes[3];
        *sample = match MODE {
            0 => view.sample(u,v,address),
            1 => view.sample(u,v,reciprocal),
            2 => table.read::<0>(u,v),
            3 if mask => table.read::<3>(u,v),
            3 => table.read::<1>(u,v),
            _ => table.read::<2>(u,v),
        };
    }
}

#[test]
#[ignore="isolated same-process synthetic paper sampling"]
fn compare_projection_rows() {
    const N:usize = 5;
    let methods = [encode::<0>,encode::<1>,encode::<2>,encode::<3>,encode::<4>];
    for (w,h,angle) in [(67,59,0.39_f32),(7,11,-1.71),(64,64,-0.61),
        (256,256,0.13),(97,89,0.),(1021,811,2.7),(1,1,0.)] {
        let data:Vec<_>=(0..w*h).map(|i:u32| (i.wrapping_mul(1234567)>>7) as u16).collect();
        let view = View{w,h,data:&data,rgb:None};
        let start = Instant::now();
        let table = Table::new(view);
        let setup = start.elapsed().as_nanos();
        let (sin,cos) = angle.sin_cos();
        let axes = [cos/(1.31*w as f32),sin/(1.31*w as f32),
                    -sin/(1.31*h as f32),cos/(1.31*h as f32)];
        let mut times = [[0u128;N];5];
        let mut buffers:[Vec<f32>;5]=std::array::from_fn(|_|vec![0.;1024*768]);
        for pass in 0..N+1 {
            for pos in 0..5 {
                let k=(pos+pass)%5;
                let mut slices=black_box(&mut buffers[k]).chunks_exact_mut(128);
                let start=Instant::now();
                for y in 0..768 {
                    for x in 0..8 {
                        methods[k](view,&table,axes,slices.next().unwrap(),721+x*128,508+y);
                    }
                }
                let ns = start.elapsed().as_nanos();
                if pass!=0 { times[k][pass-1]=ns; }
            }
            for k in 1..5 {
                assert!(buffers[k] == buffers[0], "projection differs at {w}x{h} kernel {k}");
            }
        }
        let medians=times.map(|mut t| { t.sort_unstable(); t[N/2] });
        println!("sheet_kernel {w} {h} {setup} {medians:?}");
    }
}
