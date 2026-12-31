//! Synthetic storage diagnosis only. Sample fixed rows after recording the
//! timed contact and never in a real session. Count candidate byte widths,
//! not encoded lengths. No input or pixel can be reconstructed from them.
use super::*;

pub(super) fn layers(desk: &crate::desk::Desk, step: usize) {
    let mut totals = [0u64; 7];
    let mut hist = [0u64; 17];
    let used = desk.resources.spool.as_ref().map_or(0, |(_, s)| s.used_bytes());
    let plane = desk.editor.doc().current_plane();
    for (index, (_, tile)) in plane.iter().enumerate() {
        let mut buf = [[0; 4]; SIDE];
        // Eight rotating rows per page.
        for y in ((index % 16)..SIDE).step_by(16) {
            let row = tile.scan(y * SIDE, &mut buf);
            for k in 0..4 {
                let mut prior = row[0][k];
                let zig = |v: u16| ((v << 1) ^ ((v as i16 >> 15) as u16)) as u64;
                let mut last = 0u16;
                let mut channel = [0u16;SIDE];
                for (v,p) in channel.iter_mut().zip(row) { *v = p[k]; }
                for group in channel.chunks_exact(16) {
                    let (mut lo,mut hi) = (65535,0);
                    let (mut first,mut second,mut split) = (0u64,0u64,0u64);
                    for &v in group {
                        let delta = v.wrapping_sub(prior);
                        let z = zig(delta);
                        lo = lo.min(v);
                        hi = hi.max(v);
                        first |= z;
                        second |= zig(delta.wrapping_sub(last));
                        let bits = 64 - z.leading_zeros() as u64;
                        hist[bits as usize] += 1;
                        split += bits;
                        last = delta;
                        prior = v;
                    }
                    let span = u64::from(16 - (hi - lo).leading_zeros());
                    let d = 64 - first.leading_zeros() as u64;
                    let dd = 64 - second.leading_zeros() as u64;
                    for (t,n) in totals.iter_mut().zip([256,16*span+21,16*d+7,16*dd+8,
                        (16*span+16).min(16*d).min(16*dd)+9,split,16*d.min(dd)+9]) { *t += n; }
                }
                totals[2] += 16;
                totals[3] += 16;
                totals[4] += 16;
                totals[6] += 16;
            }
        }
    }
    eprintln!("trace_pages {step} {used} {} {} {totals:?} {hist:?}",
        desk.editor.parked().count(), plane.len());
}
