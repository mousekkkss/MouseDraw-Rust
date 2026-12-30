//! Timed stationary contacts. The pen owns the actual pulse phase. These
//! packets advance its clock, including at rates below two sprays per second.
use super::Desk;
use std::time::{Duration,Instant};

const MAX_INTERVAL_US:u64=500_000;

fn cadence(hz:f32)->Option<Duration>{
    if !hz.is_finite() || hz<=0. {return None;}
    let period=(1_000_000./f64::from(hz.clamp(0.1,240.))).ceil() as u64;
    // Leave half a packet of scheduling slack. Whole numbers of waits
    // reach a pulse boundary even at 1 Hz. Round up to the next microsecond
    // so a 24 Hz hold cannot miss its first pulse by a fraction of a tick.
    let waits=period.div_ceil(MAX_INTERVAL_US/2);
    Some(Duration::from_micros(period.div_ceil(waits)))
}

impl Desk {
    pub fn spray(&mut self)->Option<Duration> { self.spray_at(Instant::now()) }

    fn spray_at(&mut self,now:Instant)->Option<Duration>{
        self.input.contact?;
        if self.input.trace.as_ref().is_some_and(|trace|trace.paused()){return None;}
        let (last,hz)=self.input.spray?;
        let wait=cadence(hz)?;
        let elapsed=now.saturating_duration_since(last);
        if elapsed<wait {return Some(wait-elapsed);}

        // Start at the most recent submitted tip, including any constraints
        // or adjustments for delayed native input. Keep the existing one-
        // second ceiling after suspension, split at the pen's 500 ms limit.
        let mut point=self.paint.spray_point()?;
        let mut remaining=elapsed.as_micros().min(1_000_000) as u64;
        while remaining>0 {
            let step=remaining.min(MAX_INTERVAL_US);
            point.time_us=point.time_us.saturating_add(step);
            self.paint.point(&mut self.editor,point);
            remaining-=step;
        }
        self.input.last=Some(point);
        self.input.spray=Some((now,hz));
        Some(wait)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Source,paint::ActionResults};
    use mousedraw_canvas::{Brush,Depth,Document,Editor,InkPoint,StrokeSpec,Tool};

    fn start(hz:f32,depth:Depth)->(Desk,Document,Instant) {
        let mut d=Desk::new(Default::default(),false,None);
        d.gallery.open=false;
        let doc=Document::new(64,36,depth).unwrap();
        d.editor=Editor::new(doc.clone());
        d.paint.sharing=true;
        d.paint.action_results=Some(ActionResults::default());
        let spec=StrokeSpec {
            tool:Tool::Brush,seed:67,color:[19007,32733,65129,65535],
            brush:Brush { size:12.,hardness:1.,spacing:0.25,pressure_size:false,
                airbrush_hz:hz,flow:0.5,spray_flow:0.5,..Default::default() },
        };
        let point=InkPoint::new(16.5,15.5,1.,1000);
        assert!(d.paint.start(&mut d.editor,spec,point));
        let now=Instant::now();
        d.input.spray=(hz>0.).then_some((now,hz));
        d.input.contact=Some((Source::Pen,1));
        d.input.last=Some(point);
        (d,doc,now)
    }

    fn completed(d:&mut Desk,doc:&Document,up:InkPoint)->mousedraw_coop::Replay {
        d.paint.release_at(&mut d.editor,up,Instant::now());
        d.finish_ink();
        let (_,_,recording)=d.paint.recorded.pop_front().unwrap();
        let (_,action)=d.paint.action_results.as_mut().unwrap().strokes.pop_front().unwrap();
        assert!(action.release);
        assert_eq!(&action.points[..action.points.len()-1],recording.points.as_slice());
        assert_eq!(action.points.last(),recording.up.as_ref());
        assert!(recording.portable());
        let replay=recording.apply(doc).unwrap();
        for y in 0..36 {
            for x in 0..64 {
                assert_eq!(d.editor.doc().current_plane().pixel(x,y),replay.current_plane().pixel(x,y));
            }
        }
        recording
    }

    #[test]
    fn one_hertz_is_one_extra_spray_in_one_second_even_when_a_frame_is_late(){
        for depth in [Depth::Eight,Depth::Sixteen] {
            for timing in [&[250,500,750,1000][..], &[280,620,1000][..], &[1000][..]] {
                let (mut d,doc,now)=start(1.,depth);
                assert_eq!(d.spray_at(now+Duration::from_millis(249)),Some(Duration::from_millis(1)));
                for &at in timing {
                    assert_eq!(d.spray_at(now+Duration::from_millis(at)),Some(Duration::from_millis(250)));
                }
                let up=InkPoint::new(16.5,15.5,1.,1_001_000);
                let recording=completed(&mut d,&doc,up);
                assert!(recording.points.windows(2).all(|p|p[1].time_us-p[0].time_us<=500_000));
                assert_eq!(recording.points.last(),Some(&up));
                let mut reference=Editor::new(doc.clone());
                assert!(reference.begin(recording.spec));
                reference.push(InkPoint::new(16.5,15.5,1.,1000));
                reference.push(InkPoint::new(16.5,15.5,1.,501_000));
                assert!(reference.end_at(up));
                let pixel=d.editor.doc().current_plane().pixel(16,15);
                assert_eq!(pixel,reference.doc().current_plane().pixel(16,15));
                if depth==Depth::Sixteen {assert_eq!(pixel[3],40960);}
                assert!(d.editor.undo());
                assert_eq!(d.editor.doc().current_plane().pixel(16,15),[0;4]);
                assert!(d.spray_at(now+Duration::from_secs(3)).is_none());
            }
        }
    }

    #[test]
    fn late_packets_retain_each_pressure_and_pose_without_repeating_the_hold(){
        let (mut d,doc,now)=start(24.,Depth::Sixteen);
        let wait=Duration::from_micros(41667);
        assert_eq!(d.spray_at(now),Some(wait));
        assert_eq!(d.spray_at(now+wait),Some(wait));
        let mut raw=InkPoint::new(20.5,16.5,0.25,41_000);
        raw.tilt_x=0.25;
        raw.tilt_y=0.41;
        d.paint.point(&mut d.editor,raw);
        let more=InkPoint {pressure:0.8,azimuth:1.23,time_us:41_200,..raw};
        d.paint.point(&mut d.editor,more);
        assert_eq!(d.spray_at(now+wait+wait),Some(wait));
        let up=InkPoint {pressure:0.2,x:23.5,time_us:83_200,..more};
        let record=completed(&mut d,&doc,up);
        assert_eq!(record.points.len(),5);
        assert_eq!(record.points[2],InkPoint {time_us:42_667,..raw});
        assert_eq!(record.points[3],InkPoint {time_us:42_667,..more});
        assert_eq!(record.points[4],InkPoint {time_us:84_334,..more});
        assert_eq!(record.up,Some(InkPoint {time_us:84_334,..up}));
    }

    #[test]
    fn idle_or_cancelled_contacts_cannot_schedule_a_spray() {
        for rate in [0.,-1.,f32::NAN,f32::INFINITY] {
            assert_eq!(cadence(rate),None);
        }
        for rate in [0.,0.1,240.] {
            let (mut d,_,now)=start(rate,Depth::Sixteen);
            if rate==0. {assert!(d.spray_at(now).is_none());}
            d.paint.cancel(&mut d.editor);
            assert!(d.spray_at(now+Duration::from_secs(1)).is_none());
            assert!(d.paint.recorded.is_empty());
            assert!(d.editor.doc().current_plane().is_empty());
        }
    }
}
