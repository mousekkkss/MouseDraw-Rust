use super::*;
use mousedraw_canvas::{Brush,Depth,Tool};
use mousedraw_ink::{Curve, Driver, InputSource};

fn example(brush:Brush)->Replay {
    Replay{
        layer:1,mask:false,
        spec:StrokeSpec{tool:Tool::Brush,seed:17,color:[8224,25443,13364,65535],brush:brush.normalized()},
        points:vec![InkPoint::new(16.5,15.5,1.,200),InkPoint::new(18.5,15.5,1.,450)],
        up:Some(InkPoint::new(19.5,15.5,1.,700)),
    }
}

fn assert_transport(replay:&Replay,depth:Depth,tiles:bool) {
    let d=Document::new(72,36,depth).unwrap();
    let after=replay.apply(&d).unwrap();
    let op=Proposal::prepare(2,1,&d,&after,Some(replay.clone()),DEFAULT_BUDGET).unwrap().unwrap();
    assert_eq!(matches!(op.action,Action::Tiles(_)),tiles);
    let encoded=postcard::to_allocvec(&op).unwrap();
    let wire:Proposal=postcard::from_bytes(&encoded).unwrap();
    let verified=wire.apply(&d,true,DEFAULT_BUDGET).unwrap();
    assert_eq!(delta::digest(&verified).unwrap(),delta::digest(&after).unwrap());
}

#[test]
fn active_painter_stamps_never_shift_the_ink6_tuple_or_rewrite_a_previous_preset() {
    let mut b=Brush{size:16.,opacity:0.79,hardness:1.,spacing:0.25,
        pressure_size:false,..Default::default()};
    b.dynamics.velocity_size=Curve(vec![[0.,1.],[1.,0.875]]);
    let old=example(b.clone());
    let legacy=postcard::to_allocvec(&old).unwrap();
    b.controls.painter_stamps=true;
    let active=example(b.clone());
    assert!(!active.portable());
    assert!(postcard::to_allocvec(&active).is_err());
    assert!(postcard::to_allocvec(&active.spec.brush).is_err());
    b.flow=0.8;
    let inactive=example(b);
    for depth in [Depth::Eight,Depth::Sixteen]{
        let read:Replay=postcard::from_bytes(&legacy).unwrap();
        assert_eq!(read.spec.brush,old.spec.brush);
        assert_eq!(postcard::to_allocvec(&read).unwrap(),legacy);
        assert_transport(&read,depth,false);
        assert_transport(&active,depth,true);
        assert_transport(&inactive,depth,false);
    }
}

#[test]
fn continuous_speed_driver_uses_ink6_until_a_real_hold_changes_its_width() {
    let mut b = Brush {
        size:16., opacity:0.79, hardness:1., speed_damping:0.5, speed_limit:1.,
        pressure_size:false, ..Default::default()
    };
    b.controls.size.push(Driver {source:InputSource::Speed, invert:true, ..Default::default()});
    let mut line = example(b);
    line.points[1].x = 40.5;
    line.up = Some(line.points[1]);
    let mut lift = line.clone();
    lift.up.as_mut().unwrap().time_us += 250;
    let mut held = lift.clone();
    held.points.push(lift.up.unwrap());
    held.up = Some(InkPoint::new(52.5,15.5,1.,1000));
    let mut pressure = lift.clone();
    pressure.up.as_mut().unwrap().pressure = 0.5;
    let mut filtered = lift.clone();
    filtered.spec.brush.stabilization = 0.7;
    for depth in [Depth::Eight,Depth::Sixteen] {
        for s in [&line,&pressure,&filtered] {
            assert!(s.portable());
            assert_transport(s,depth,false);
        }
        for s in [&held,&lift] {
            assert!(!s.portable());
            assert!(postcard::to_allocvec(s).is_err());
            assert_transport(s,depth,true);
            // The unmodified five-field historical tuple remains readable.
            // A relay cannot silently attest it under the changed sampler.
            let spec = postcard::to_allocvec(&(SPEC_LAYOUT,&s.spec)).unwrap();
            let old = postcard::to_allocvec(&(s.layer,s.mask,spec,&s.points,s.up)).unwrap();
            let read:Replay = postcard::from_bytes(&old).unwrap();
            assert_eq!(read.points,s.points);
            assert_eq!(read.up,s.up);
            assert_eq!(read.spec.brush,s.spec.brush);
            assert!(!read.portable());
        }
    }
}
