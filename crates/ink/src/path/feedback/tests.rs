use crate::{Brush,Dab,InkPoint,PreviewSampler,Tool};

fn sampler(brush:Brush, tool:Tool) -> PreviewSampler {
    PreviewSampler::new(brush,tool,[1103,22991,55101,65535],921,[8192,64])
}

fn train(tool:Tool) -> Brush {
    Brush {
        size:13., count:12, pressure_size:false, hardness:0.62, flow:0.57,
        spacing:0.005, scatter:0.23, stabilization:0.,
        ..Brush::studio_default(tool)
    }
}

fn point(x:f32,p:f32,t:u64) -> InkPoint {
    InkPoint { tilt_x:0.6*p, tilt_y:-0.7*p, ..InkPoint::new(x,31.5,p,t) }
}

fn matches_exactly(a:&[Dab], b:&[Dab]) {
    assert_eq!(a.len(),b.len());
    for (i,(lhs,rhs)) in a.iter().zip(b).enumerate() {
        assert_eq!(lhs,rhs,"contact {i}");
    }
}

#[test]
fn refused_interval_preserves_sensor_state_random_streams_and_all_later_marks() {
    for tool in [Tool::Brush, Tool::Eraser, Tool::Smudge] {
        for sixteen in [false,true] {
            for lift in [None,Some(point(326.5,0.1,27000))] {
                let b=Brush {
                    count:4, size_jitter:0.31, angle_jitter:0.5, stabilization:0.24,
                    pressure_size:true, pressure_smoothing:0.3,
                    ..train(tool)
                }.at_contact(tool,sixteen);
                let mut trial=sampler(b.clone(),tool);
                let mut reference=sampler(b,tool);
                let (mut a,mut b)=(Vec::new(),Vec::new());
                for p in [point(9.5,0.25,1000),point(16.5,0.35,4000)] {
                    reference.push_into(p,&mut b);
                    assert!(trial.try_push_into(p,&mut a,8192));
                }
                let far=point(161.5,0.76,8000);
                let small=a.len()+8;
                assert!(!trial.try_push_into(far,&mut a,small));
                matches_exactly(&a,&b);
                assert_eq!(trial.predict(4000),reference.predict(4000));
                for p in [far,point(184.25,0.42,13000),point(271.5,0.2,18000),point(305.5,0.7,24000)] {
                    if p.time_us==18000 {
                        reference.start_segment();
                        trial.start_segment();
                    }
                    reference.push_into(p,&mut b);
                    assert!(trial.try_push_into(p,&mut a,8192));
                }
                if let Some(up)=lift {reference.finish_at_into(up,&mut b);}
                else {reference.finish_into(&mut b);}
                assert!(trial.try_finish_into(lift,&mut a,8192));
                assert!(a.len()>500);
                matches_exactly(&a,&b);
            }
        }
    }
}

#[test]
fn invisible_groups_and_release_only_displacement_cannot_escape_the_budget() {
    for flow in [0.,0.57] {
        let mut pen=sampler(Brush{ flow,..train(Tool::Eraser) },Tool::Eraser);
        let mut dabs=Vec::new();
        assert!(pen.try_push_into(point(20.5,0.3,1000),&mut dabs,128));
        assert_eq!(dabs.is_empty(),flow==0.);
        let prefix=dabs.clone();
        let far=point(4020.5,0.9,16000);
        assert!(!pen.try_push_into(far,&mut dabs,128));
        matches_exactly(&dabs,&prefix);
        assert!(!pen.try_finish_into(Some(far),&mut dabs,128));
        matches_exactly(&dabs,&prefix);
    }
}

#[test]
fn refused_spray_or_first_smudge_pickup_can_be_retried_without_repeating_the_down_mask() {
    for tool in [Tool::Brush,Tool::Smudge] {
        let spray=tool==Tool::Brush;
        let b=if spray {Brush{airbrush_hz:240.,..train(tool)}} else {
            Brush {size:16.,drag:0.7,pressure_size:false,spacing:0.25,
                ..Brush::studio_default(tool)}
        };
        let mut trial=sampler(b.clone(),tool);
        let mut reference=sampler(b,tool);
        assert_eq!(trial.pull.is_some(),!spray);
        let (mut a,mut b)=(Vec::new(),Vec::new());
        let down=point(31.5,0.4,1000);
        let next=point(if spray {31.5}else{32.5},0.68,501000);
        reference.push_into(down,&mut b);
        assert!(trial.try_push_into(down,&mut a,32));
        // The short smudge does not reach one pitch. Its only addition is
        // the saved down mask, which is inserted during pickup scheduling.
        let limit=if spray{128}else{1};
        assert!(!trial.try_push_into(next,&mut a,limit));
        matches_exactly(&a,&b);
        reference.push_into(next,&mut b);
        assert!(trial.try_push_into(next,&mut a,4096));
        matches_exactly(&a,&b);
        if spray { assert!(a.len()>1000); }
        else {assert_eq!(a.len(),2);assert!(a[1].pickup.is_some());}
        let up=point(34.5,0.11,506000);
        reference.finish_at_into(up,&mut b);
        assert!(trial.try_finish_into(Some(up),&mut a,4096));
        matches_exactly(&a,&b);
    }
}

#[test]
#[ignore="paired release timing of synthetic front-end geometry only"]
fn paired_preview_jump() {
    use std::{hint::black_box,time::Instant};
    const LIMIT:usize=4096;
    let f=|bounded:bool,release:bool| {
        let mut pen=sampler(train(Tool::Eraser),Tool::Eraser);
        let mut dabs=Vec::new();
        pen.push_into(point(20.5,0.45,1000),&mut dabs);
        let prefix=dabs.clone();
        let far=black_box(point(4020.5,0.92,16000));
        let start=Instant::now();
        let accepted=match (bounded,release) {
            (true,true)=>pen.try_finish_into(Some(far),&mut dabs,LIMIT),
            (true,false)=>pen.try_push_into(far,&mut dabs,LIMIT),
            (false,true)=>{pen.finish_at_into(far,&mut dabs);true}
            (false,false)=>{pen.push_into(far,&mut dabs);true}
        };
        black_box(&dabs);
        let ns=start.elapsed().as_nanos();
        assert_ne!(accepted,bounded);
        if bounded {matches_exactly(&dabs,&prefix);}else{assert!(dabs.len()>100_000);}
        (ns,dabs.len())
    };
    for release in [false,true] {
        let (mut n,mut m)=(0,0);
        let (mut raw,mut trial)=(Vec::new(),Vec::new());
        for i in 0..24 {
            let (a,b)=if i%2==0 {(f(false,release),f(true,release))}else{
                let bounded=f(true,release);
                (f(false,release),bounded)
            };
            if i>=3 {
                (n,m)=(a.1,b.1);
                raw.push(a.0);
                trial.push(b.0);
            }
        }
        raw.sort_unstable();
        trial.sort_unstable();
        println!("preview_jump release={release} distance_px=4000 count=12 limit={LIMIT} samples=21 reference_dabs={n} retained_dabs={m} reference_p50_ns={} bounded_p50_ns={} reference_p95_ns={} bounded_p95_ns={}",raw[10],trial[10],raw[19],trial[19]);
    }
}
