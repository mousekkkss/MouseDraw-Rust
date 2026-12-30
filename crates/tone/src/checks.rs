use super::*;
use std::sync::Arc;
fn make(code:u16)->Adjustment{Adjustment::new(code,[5,9,15],[244,224,191]).unwrap()}
fn program(a:Adjustment)->Program{Program::compile(Arc::new(a)).unwrap()}
#[test]
fn all_eighteen_models_roundtrip_and_preserve_alpha_and_invisible_rgb(){
    assert_eq!(DEFINITIONS.len(),18);
    for d in DEFINITIONS{
        let a=make(d.command);
        let repr=serde_json::to_vec(&a).unwrap();
        assert_eq!(serde_json::from_slice::<Adjustment>(&repr).unwrap(),a);
        let p=program(a);
        let invisible=[14,18,43,0];
        assert_eq!(p.apply(invisible,0,0),invisible);
        for n in [0,1,257,25578,65535]{
            let x=p.apply([n,33215,4,272],131,134);
            assert_eq!(x[3],272)
        }
    }
}
#[test]
fn neutral_adjustments_preserve_all_low_bits(){
    for command in [78,79,80,81,84,85,86,88,93,94,95]{
        let p=program(make(command));
        for input in [[1,2,3,1],[1694,279,65534,23001],[60113,120,3751,257],[65535,65535,65535,65535]]{
            assert_eq!(p.apply(input,127,129),input,"command {command}")
        }
    }
}
#[test]
fn curves_do_not_overshoot_and_master_runs_before_channel(){
    let mut a=make(79);
    a.curves[0].insert(1,Knot{input:2000,output:4000});
    a.curves[1].insert(1,Knot{input:4000,output:13000});
    let p=program(a);
    assert_eq!(p.apply([2000,2000,2000,7],0,0),[13000,4000,4000,7]);
    let mut prev=0;
    for i in 0..=65535{
        let red=p.apply([i,0,0,65535],0,0)[0];
        assert!(red>=prev);prev=red;
    }
}
#[test]
fn match_statistics_are_coverage_weighted_and_replace_supports_exclusions(){
    let mut src=Samples::default();src.add([65535;4],1);src.add([0,0,0,1],65535);
    src.add([65535;4],0);
    let stat=src.finish().unwrap();
    assert!((stat.mean[0]-127.5).abs()<1e-8);
    let mut a=make(95);a.replace=true;a.samples.push(Sample{color:[1,2,3],exclude:false});
    let p=program(a.clone());
    assert_eq!(p.apply([1,2,3,6],0,0),[1285,2313,3855,6]);
    a.samples.push(Sample{color:[1,2,3],exclude:true});
    assert_eq!(program(a).apply([1,2,3,6],0,0),[1,2,3,6]);
}
#[test]
fn malformed_adjustments_fail_closed(){
    let mut a=make(78);a.values[2]=0.;assert!(a.validate().is_err());
    let mut a=make(79);a.curves[0][1].input=0;assert!(a.validate().is_err());
    let mut a=make(87);a.values[0]=f64::NAN;assert!(a.validate().is_err());
    let old=serde_json::json!({"id":"invert","values":[]});
    assert_eq!(program(legacy(&old).unwrap()).apply([0,1,2,7],0,0),[65535,65534,65533,7]);
}

#[test]
fn alpha_curve_targets_existing_coverage_without_creating_hidden_pixels(){
    let mut a=make(79);
    let old=serde_json::to_value(&a).unwrap();
    assert!(old.get("alpha_curve").is_none());
    a=serde_json::from_value(old).unwrap();
    a.alpha_curve=vec![Knot{input:0,output:0},Knot{input:24801,output:15801},Knot{input:65535,output:47001}];
    let p=program(a.clone());
    assert_eq!(p.apply([189,1,65534,24801],0,0),[189,1,65534,15801]);
    assert_eq!(p.apply([42,65535,64,65535],0,0),[42,65535,64,47001]);
    assert_eq!(p.apply([1,15,40,0],0,0),[1,15,40,0]);
    a.alpha_curve[1].input=0;
    assert!(a.validate().is_err());
}
