//! Bounded compression probe for lossless streaming. Only the amount
//! of deflate search changes; filtering, bit depth and sample bytes don't.
use super::*;

/// Probe a few short scanlines. Dense noise spends most of its time on
/// deflate matches that don't exist. Keep searching on flat and sparse
/// content rather than inflating every empty layer to the fast size.
pub fn png_deflate(plane: Option<&Tiles>, [w,h]: [u32;2]) -> png::DeflateCompression {
    use png::DeflateCompression::Level;
    if w < 64 || h < 16 || u64::from(w)*u64::from(h) < 256*256 {
        return Level(6);
    }
    let Some(plane) = plane else { return Level(4); };
    let mut busy = 0;
    let mut visible = 0;
    let mut line = [[0;4]; 64];
    for k in 0..24 {
        // Stratify both axes to avoid sampling just one textured corner.
        let x = ((w-64) as u64 * ((k*13+5) % 24) / 23) as u32;
        let y = ((h-1) as u64 * (2*k+1) / 48) as u32;
        plane.copy_row_into(x,y,&mut line);
        let mut changes = 0;
        for p in line.windows(2) {
            if p[0].iter().zip(p[1]).any(|(&a,b)| a.abs_diff(b) >= 4096) {
                changes += 1;
            }
        }
        busy += usize::from(changes >= 32);
        visible += usize::from(changes > 0);
    }
    if busy >= 15 { Level(1) }
    else if visible == 0 { Level(6) }
    else { Level(4) }
}

#[cfg(test)]
mod tests {
    use super::*;
    use mousedraw_canvas::tiles::{PIXELS, Tile};
    use std::sync::Arc;
    #[test]
    fn probe_distinguishes_smooth_and_noisy_alpha_without_promoting_tiles() {
        for (pattern, level) in [(0,6),(1,4),(2,1)] {
            let mut t = Tiles::default();
            for x in 0..4 {
                let v:Vec<_>=(0..PIXELS).map(|p| {
                    let stripe = pattern == 2 || (pattern == 1 && x == 1);
                    [0, 0, 0, if stripe { (p as u16).wrapping_mul(31943) } else { p as u16 }]
                }).collect();
                t.set([x,0],Some(Arc::new(Tile::compact_samples(&v,true).unwrap())));
            }
            let before=t.iter().map(|(_,p)|p.buffer_bytes()).sum::<usize>();
            assert!(matches!(png_deflate(Some(&t),[512,128]),
                     png::DeflateCompression::Level(n) if n==level));
            assert_eq!(t.iter().map(|(_,p)|p.buffer_bytes()).sum::<usize>(),before);
        }
    }
}
