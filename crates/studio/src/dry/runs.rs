//! A native packet may contain many short disconnected lines. Only an
//! individual line needs an uninterrupted prefix to use the dry pen's
//! batched rasterizer. Keep the existing 64-sample cancellation boundaries.
use mousedraw_canvas::InkPoint;

pub(crate) struct Run<'a> {
    pub points:&'a [InkPoint],
    pub lift:bool,
    pub last:bool,
}

pub(crate) fn runs<'a>(
    points:&'a [InkPoint],offset:usize,mut gaps:&'a [usize],
)->impl Iterator<Item=Run<'a>> {
    let mut first=0;
    std::iter::from_fn(move || {
        if first==points.len() {return None;}
        let here=offset+first;
        let mut lift=false;
        while let Some((&gap,rest))=gaps.split_first() {
            if gap>here {break;}
            lift|=gap==here;
            gaps=rest;
        }
        let count=(points.len()-first).min(64-first%64);
        let count=gaps.first().map_or(count,|&gap|count.min(gap-here));
        let start=first;
        first+=count;
        Some(Run{points:&points[start..first],lift,last:first==points.len()})
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn offsets_lifts_and_cancellation_boundaries_cover_each_sample_once() {
        let points:Vec<_>=(0..196).map(|i| InkPoint::new(i as f32,0.,1.,i)).collect();
        let gaps=[2,11,12,15,74,75,75,76,138,142,195,196,200];
        for n in [0,1,2,3,63,64,65,66,127,128,129,184,185] {
            let mut next=11;
            for run in runs(&points[11..11+n],11,&gaps) {
                let end=next+run.points.len();
                assert!(end>next && end<=11+n);
                assert_eq!(run.points,&points[next..end]);
                assert_eq!(run.lift,gaps.contains(&next));
                assert_eq!(run.last,end==11+n);
                assert!(!(next+1..end).any(|j|gaps.contains(&j)));
                assert_eq!((next-11)/64,(end-12)/64);
                next=end;
            }
            assert_eq!(next,11+n);
        }
        let plain:Vec<_>=runs(&points,0,&[]).map(|r|(r.points.len(),r.lift,r.last)).collect();
        assert_eq!(plain,[(64,false,false),(64,false,false),(64,false,false),(4,false,true)]);
    }
}
