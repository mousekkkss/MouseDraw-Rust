use super::*;
use std::io::Cursor;

const CAP:usize=48<<20;
fn recipe(command:u16)->Adjustment{
    let mut a=Adjustment::new(command,[18,30,192],[240,17,12]).unwrap();
    match command{
        78=>{a.values[..5].copy_from_slice(&[1.125,1.05,245.,224.,241.]);}
        79=>a.curves[2].insert(1,tone::Knot{input:8123,output:5111}),
        80=>{a.colorize=true;a.toning=[302.,45.,-20.];a.bands[1].shift=[41.,2.,1.];}
        81=>{a.values[4]=-29.;a.preserve=true;}
        82=>{a.values[5]=75.;a.tint=true;}
        84=>a.values=vec![77.,-88.],
        85=>a.values=vec![0.25,0.125,0.875],
        86=>a.values=vec![-1.,25.],
        87=>a.fg=[415,211,55555],
        88=>{a.monochrome=true;a.gray=[40.,20.,40.,9.];}
        89=>a.cube=Some(Arc::new(tone::Cube{name:"三色".into(),size:2,pixels:(0..8).map(|i|[i*17,4,i*9000]).collect()})),
        90=>a.values[0]=28.,
        91=>a.values[0]=32.125,
        92=>{
            a.reverse=true;a.dither=true;
            a.stops.insert(1,tone::Stop{at:14381,color:[1,2000,40000],mid:22222,opacity:55881});
        }
        93=>{a.relative=true;a.values[35]=-43.;}
        94=>{a.neutralize=true;a.values[2]=12.;}
        95=>{a.replace=true;a.samples.push(tone::Sample{color:[34,55,1999],exclude:false});}
        _=>{}
    }
    a.validate().unwrap();a
}
#[test]
fn all_editable_adjustments_survive_precision_records_psd_and_psb(){
    let mut doc=Document::new(3,2,Depth::Sixteen).unwrap();
    doc.paper=None;
    doc.active_mut().pixels.row_mut(0,0,3)[0]=[4197,556,55133,65535];
    for cmd in 78..=95{
        let a=recipe(cmd);
        let mut l=Layer::empty(cmd as u64,a.name());
        effect::set_adjustment(&mut l,&a).unwrap();
        if cmd==83{l.mask=Some(Tiles::default());l.mask_default=65535;}
        doc.layers.push(l);
    }
    let ctx=Context::standalone();
    for format in [Format::Psd,Format::Psb]{
        let mut out=Cursor::new(vec![]);
        let diagnostics=write(&mut out,&doc,format,CAP,&ctx).unwrap();
        assert!(diagnostics.iter().any(|s|s==APPROX));
        let restored=read(Cursor::new(out.get_ref()),Mode::Layers,CAP,&ctx).unwrap();
        assert!(restored.warnings.is_empty(),"{:?}",restored.warnings);
        for cmd in 78..=95{
            let layer=restored.doc.layer(cmd as u64).unwrap();
            let program=effect::compiled(layer).unwrap();
            assert_eq!(program.settings.as_ref(),&recipe(cmd),"command {cmd}");
        }
        let mut left=[[0;4];3];let mut right=left;
        mousedraw_canvas::sample_span(&doc,0,0,true,&mut left);
        mousedraw_canvas::sample_span(&restored.doc,0,0,true,&mut right);
        assert_eq!(left,right);
        let merged=read(out,Mode::Merged,CAP,&ctx).unwrap().doc;
        assert_eq!(merged.active_layer().pixels.pixel(0,0),left[0]);
    }
}
#[test]
fn native_parameters_work_without_the_precision_extension(){
    let ctx=Context::standalone();
    for command in 78..=95{
        let a=recipe(command);
        let mut l=Layer::empty(1,a.name());
        effect::set_adjustment(&mut l,&a).unwrap();
        let mut budget=Budget::new(CAP,&ctx).unwrap();
        let mut blocks=plan(&l,&mut vec![],&mut budget).unwrap();
        blocks.retain(|(t,_)|t!=PRECISE);
        let mut fresh=Layer::empty(2,"new");
        restore(&mut fresh,&mut blocks,&mut budget).unwrap();
        let program=effect::compiled(&fresh).unwrap_or_else(||panic!("command {command}"));
        let copy=&program.settings;
        assert_eq!(copy.command,if command>=94{89}else{command});
        match command{
            78=>assert_eq!(&copy.values[..5],&[1.,1.05,245.,224.,241.]),
            79=>assert_eq!(copy.curves[2][1],tone::Knot{input:word(32),output:word(20)}),
            80=>assert_eq!(copy.toning,a.toning),
            81=>assert!(copy.preserve),
            82|87=>assert_eq!(copy.fg,a.fg),
            88=>assert_eq!(copy.gray,a.gray),
            89=>assert_eq!(copy.cube.as_ref().unwrap().pixels,a.cube.as_ref().unwrap().pixels),
            91=>assert_eq!(copy.values[0],32.),
            92=>assert_eq!(copy.stops[1].color,a.stops[1].color),
            94|95=>assert_eq!(copy.cube.as_ref().unwrap().size,33),
            _=>assert_eq!(copy.values,a.values),
        }
    }
}
#[test]
fn edited_native_control_wins_and_truncation_is_non_destructive(){
    let mut layer=Layer::empty(1,"阈值");
    effect::set_adjustment(&mut layer,&recipe(91)).unwrap();
    let ctx=Context::standalone();
    let mut b=Budget::new(CAP,&ctx).unwrap();
    let mut blocks=plan(&layer,&mut vec![],&mut b).unwrap();
    blocks[0].1[1]=230;
    let mut broken=blocks.clone();
    let mut fresh=Layer::empty(2,"目标");
    restore(&mut fresh,&mut blocks,&mut b).unwrap();
    assert!(b.warnings.iter().any(|s|s==EDITED));
    assert_eq!(effect::compiled(&fresh).unwrap().settings.values,[230.]);
    broken[0].1.truncate(1);
    let mut old=Layer::empty(3,"无效参数");
    old.pixels.row_mut(0,0,1)[0]=[77;4];
    restore(&mut old,&mut broken,&mut b).unwrap();
    assert_eq!(old.pixels.pixel(0,0),[77;4]);
    assert!(!effect::adjustment(&old));assert!(!broken.is_empty());
}
#[test]
fn freehand_curves_and_legacy_lookup_comments_are_checked(){
    let mut a=recipe(79);
    a.curves[1].insert(1,tone::Knot{input:1,output:5});
    let mut pack=Pack::default();
    curves::write(&mut pack,&a);
    assert_eq!(pack.0[0],1);
    let mut out=recipe(79);
    curves::read(&mut Slice(&pack.0),&mut out).unwrap();
    assert_eq!(out.curves[1].len(),256);
    use base64::{Engine,engine::general_purpose::STANDARD};
    let base=tone::Cube{name:"demo".into(),size:2,pixels:vec![[17;3];8]}.write().unwrap();
    let mut crc=flate2::Crc::default();crc.update(base.as_bytes());
    let suffix=STANDARD.encode(br#"{"id":"match","values":[100,100,0]}"#);
    for changed in [false,true]{
        let data=format!("{base}# MouseDraw-tone-v1 {} {suffix}\n",crc.sum()^u32::from(changed));
        let mut p=Pack::default();p.n(1);
        p.fields(&Fields::from([("LUT3DFileData".into(),Field::Data(data.into_bytes()))]));
        let a=controls::read(&(*b"clrL",p.0),None,CAP).unwrap();
        assert_eq!(a.command,if changed{89}else{94});
    }
}
