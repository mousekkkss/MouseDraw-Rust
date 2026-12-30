//! Final 8-bit conversion, after the last stroke and before publishing history.
use super::*;

#[inline]
fn quantize(pixels: &mut [Color]) {
    // For t=256*h+l, floor(t/257) is h when l>=h and h-1 otherwise.
    // Subtracting h before shifting gives exactly that borrow. Saturating
    // at 65535 retains the last bin. This includes RGB below zero alpha.
    for channel in pixels.as_flattened_mut() {
        let t = channel.saturating_add(128);
        let q = (t - (t >> 8)) >> 8;
        *channel = q | (q << 8);
    }
}

impl Tiles {
    pub(crate) fn quantize_eight(&mut self, [width, height]: Coord, dirty: &BTreeSet<Coord>) {
        if dirty.is_empty() {return;}
        let bands=Arc::make_mut(&mut self.0);
        for &[cx,cy] in dirty {
            let w = width.saturating_sub(cx * EDGE).min(EDGE) as usize;
            let h = height.saturating_sub(cy * EDGE).min(EDGE) as usize;
            if w==0 || h==0 {continue;}
            // Acquire the writable page once, including any copy necessary
            // to protect the visible prefix or a compact history snapshot.
            let band=Arc::make_mut(bands.entry(cy).or_default());
            let page=Arc::make_mut(band.entry(cx).or_default()).writable();
            let visible=&mut page[..h*SIDE];
            if w==SIDE {
                quantize(visible);
            } else {
                for row in visible.chunks_exact_mut(SIDE) {quantize(&mut row[..w]);}
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{rgba16, rgba8};
    use std::time::Instant;

    fn reference(pixels:&mut Tiles, size:Coord, dirty:&BTreeSet<Coord>) {
        for &[cx, cy] in dirty {
            let width=(size[0]-cx*EDGE).min(EDGE);
            for y in cy*EDGE..((cy+1)*EDGE).min(size[1]) {
                for c in pixels.row_mut(cx*EDGE,y,size[0]).iter_mut().take(width as usize) {
                    *c=rgba16(rgba8(*c));
                }
            }
        }
    }

    fn identical(a:&Tiles,b:&Tiles) {
        assert_eq!(a.len(),b.len());
        for (key,tile) in a.iter() {
            assert!(b.tile(key).is_some_and(|t| t.read_pixels()==tile.read_pixels()), "different tile {key:?}");
        }
    }

    #[test]
    fn every_word_rounds_exactly_once_even_under_zero_alpha() {
        let mut data:Vec<Color>=(0..PIXELS).map(|i|std::array::from_fn(|k|(4*i+k) as u16)).collect();
        let source=data.clone();
        quantize(&mut data);
        assert_eq!(data.len()*4,65536);
        for (&original,&pixel) in source.iter().zip(&data) {
            assert_eq!(pixel,rgba16(rgba8(original)), "input {original:?}");
        }
        let mut hidden=[[9111,65533,128,0],[129,384,385,0],[9732,133,2179,127]];
        let expected=hidden.map(|x|rgba16(rgba8(x)));
        quantize(&mut hidden);
        quantize(&mut hidden);
        assert_eq!(hidden,expected);
    }

    fn page(index:u16,flat:bool)->Tile {
        let data=(0..PIXELS).map(|i|{
            let n=if flat {i % (SIDE*5)} else {i};
            let n=(n as u16).wrapping_mul(39989).wrapping_add(index);
            [n, !n, n.rotate_left(5), if n % 7==0 {0} else {n.rotate_right(7)}]
        }).collect();
        let raw=Tile::from_pixels(data).unwrap();
        if flat {raw.compact_rows().unwrap()} else {raw}
    }

    #[test]
    fn sparse_partial_pages_preserve_invisible_strips_and_published_snapshots() {
        let mut original=Tiles::default();
        for (i,key) in [[0,0],[1,0],[0,1],[1,1],[2,1]].into_iter().enumerate() {
            original.set(key,Some(Arc::new(page(i as u16,i%2==1))));
        }
        let mut after=original.clone();
        let size=[EDGE*3-7,EDGE+13];
        let keys=BTreeSet::from([[0,0],[1,0],[0,1],[2,1]]);
        after.quantize_eight(size,&BTreeSet::new());
        assert!(after.same(&original));
        let original_id=original.token();
        let packed=original.tile([1,0]).unwrap().buffer_bytes();
        assert!(packed<BYTES);
        after.quantize_eight(size,&keys);
        assert!(!original_id.matches(&after));
        assert!(Arc::ptr_eq(original.tile([1,1]).unwrap(),after.tile([1,1]).unwrap()));
        assert_eq!(original.tile([1,0]).unwrap().buffer_bytes(),packed);
        assert!(after.tile([2,0]).is_none());
        let mut expected=original.clone();
        reference(&mut expected,size,&keys);
        identical(&after,&expected);
        for (i,key) in [[0,0],[1,0],[0,1],[1,1],[2,1]].into_iter().enumerate() {
            assert!(original.tile(key).unwrap().read_pixels()==page(i as u16,i%2==1).read_pixels());
        }
    }

    #[test]
    #[ignore="paired release conversion of dirty pages; no raster or screen timing"]
    fn paired_quantize_delivery() {
        for size in [[EDGE,EDGE],[9*EDGE-27,6*EDGE-11]] {
            let mut source=Tiles::default();
            for y in 0..size[1].div_ceil(EDGE) {
                for x in 0..size[0].div_ceil(EDGE) {
                    let id=(x+13*y) as u16;
                    source.set([x,y],Some(Arc::new(page(id,false))));
                }
            }
            let keys=source.iter().map(|(k,_)|k).collect::<BTreeSet<_>>();
            let mut expected=source.clone();
            reference(&mut expected,size,&keys);
            for shared in [false,true] {
                let mut times=[Vec::new(),Vec::new()];
                for cycle in 0..24 {
                    for step in 0..2 {
                        let i=(step+cycle)%2;
                        let mut pixels=if shared {
                            source.clone()
                        } else {
                            let mut result=Tiles::default();
                            for (key,tile) in source.iter() {
                                result.set(key,Some(Arc::new(tile.as_ref().clone())));
                            }
                            result
                        };
                        let start=Instant::now();
                        if i==0 {reference(&mut pixels,size,&keys);}
                        else {pixels.quantize_eight(size,&keys);}
                        let ns=start.elapsed().as_nanos();
                        identical(&pixels,&expected);
                        if cycle>=3 {times[i].push(ns);}
                    }
                }
                let [mut old,mut new]=times;
                old.sort_unstable();
                new.sort_unstable();
                println!("measurement quantize depth=Eight pages={} shared={shared} width={} height={} repetitions=21 reference_p50_ns={} optimized_p50_ns={} reference_p95_ns={} optimized_p95_ns={}",
                    keys.len(),size[0],size[1],old[10],new[10],old[19],new[19]);
            }
        }
    }
}
