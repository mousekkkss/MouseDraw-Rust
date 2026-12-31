//! Read contiguous runs instead of probing a tile directory for each
//! kernel tap. Preserve the vertical-then-horizontal order and f64 products
//! of the scalar sampler. Do not factor the convolution into two roundings.
use super::*;

#[derive(Clone,Copy,Default)]
struct Span<'a> {
    start: usize,
    weights: &'a [f64],
}

impl Axis {
    fn run(&self, i: usize) -> Span<'_> {
        let (first, start) = self.spans[i];
        Span { start: first as usize, weights: &self.weights[start..self.spans[i+1].1] }
    }
}

fn fetch(src: &Tiles, blank: Color, mut x: u32, y: u32, mut line: &mut [Color]) -> bool {
    let mut present = blank != CLEAR;
    let mut row = [[0;4]; SIDE];
    while !line.is_empty() {
        let offset = x as usize % SIDE;
        let n = line.len().min(SIDE-offset);
        let (dst, rest) = line.split_at_mut(n);
        if let Some(page) = src.tile([x/EDGE,y/EDGE]) {
            present = true;
            let first = y as usize % SIDE * SIDE + offset;
            dst.copy_from_slice(page.scan(first, &mut row[..n]));
        } else {
            dst.fill(blank);
        }
        line = rest;
        x += n as u32;
    }
    present
}

#[inline]
fn apply<const BLACK: bool>(accum: &mut [Accumulator], runs: &[Span<'_>],
                            start: usize, line: &[Color], wy: f64) {
    for (dst, span) in accum.iter_mut().zip(runs) {
        let i = span.start.saturating_sub(start);
        let j = start.saturating_sub(span.start);
        if i>=line.len() || j>=span.weights.len() { continue; }
        for (&p, &wx) in line[i..].iter().zip(&span.weights[j..]) {
            if wx == 0. { continue; }
            if BLACK {
                dst.a += f64::from(p[3]) * (wy * wx);
            } else {
                dst.add(p, wy * wx);
            }
        }
    }
}

impl Grid {
    pub(super) fn filtered_page(&self, key: Coord, src: &Tiles, blank: Color,
                                depth: Depth, work: &Work<'_>) -> Result<Vec<Color>> {
        let mut out = vec![blank; PIXELS];
        let [x0,y0] = key.map(|v|v*EDGE);
        let width = (self.size[0]-x0).min(EDGE) as usize;
        let height = (self.size[1]-y0).min(EDGE);
        let mut ranges = [Span::default();SIDE];
        let runs = &mut ranges[..width];
        for (i, span) in runs.iter_mut().enumerate() {
            *span = self.horizontal.run(x0 as usize+i);
        }
        let begin = runs[0].start;
        let end = runs[width-1].start + runs[width-1].weights.len();
        // Even a 16K -> 1 proxy uses the same eight KiB scratch buffer.
        let mut line = [[0;4]; 8*SIDE];
        for j in 0..height {
            let mut sums = [Accumulator::default();SIDE];
            for (sy,wy) in self.vertical.taps(y0+j) {
                if wy==0. {continue;}
                if sy%32==0 {work.checkpoint()?;}
                let mut x = begin;
                while x < end {
                    let n = line.len().min(end-x);
                    let row = &mut line[..n];
                    if fetch(src,blank,x as u32,sy,row) {
                        // Test actual RGB words including hidden colors in
                        // masks. Only skip channels that contribute zero.
                        if row.iter().all(|p| p[..3]==[0,0,0]) {
                            apply::<true>(&mut sums,runs,x,row,wy);
                        } else {
                            apply::<false>(&mut sums,runs,x,row,wy);
                        }
                    }
                    x += n;
                }
            }
            for (dst,v) in out[j as usize*SIDE..][..width].iter_mut().zip(sums) {
                *dst = quantize(v.finish(),depth);
            }
        }
        Ok(out)
    }
}

#[test]
fn all_kernels_match_ordered_scalar_taps_with_masks_clipping_and_wide_strips() {
    let mut src = Tiles::default();
    for x in [0,2,7,8,9] {
        let pixels: Vec<_> = (0..PIXELS).map(|i| {
            let a = (i as u16).wrapping_mul(25841);
            if x==0 || x==7 {alpha(a)}
            else if x==2 {[33,771,997,if i%13==0 {0}else{a}]}
            else {[0,8,11,6].map(|s|(a>>s)%256*257)}
        }).collect();
        let t = Tile::compact_samples(&pixels,true).unwrap();
        src.set([x,0],Some(Arc::new(t)));
    }
    let bytes = ||src.iter().map(|(_,t)|t.buffer_bytes()).sum::<usize>();
    let initial = bytes();
    let ctx = Context::standalone();
    let mut w = Work::new(&ctx, 128<<20);
    for kernel in [Kernel::Nearest,Kernel::Area,Kernel::Linear,Kernel::Cubic,Kernel::Lanczos] {
        for (old,new) in [([1203,11],[3,5]),([1203,15],[43,7]),
                          ([341,99],[157,77]),([155,23],[261,41])] {
            let grid = Grid::new(old,new,kernel,&mut w).unwrap();
            for (blank, depth) in [(CLEAR,Depth::Eight),(alpha(47319),Depth::Sixteen)] {
                for key in keys(new) {
                    let scalar = grid.page(key,blank,depth,&w,|x,y|src.pixel_or(x,y,blank)).unwrap();
                    let strip = grid.filtered_page(key,&src,blank,depth,&w).unwrap();
                    assert!(scalar==strip,"{old:?} {new:?} {key:?} {kernel:?}");
                }
            }
        }
    }
    assert_eq!(initial,bytes());
}
