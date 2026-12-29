use super::*;
fn pt(x:f64,y:f64)->Point{Point::new(x,y)}
fn canvas(w:u32,h:u32)->Document{Document::new(w,h,Depth::Sixteen).unwrap()}
fn inspect(d:&Document,o:Analysis)->Summary{analyze(d,Source::Layer,o,32*MIB,&Context::standalone()).unwrap()}

#[test]
fn angle_measurement_and_calibration_have_distinct_linear_and_area_units(){
    let line=Line{a:pt(10.,20.),b:pt(30.,40.),c:Some(pt(30.,0.))};
    let scale=Scale::physical("mm",254.).unwrap();
    let metric=line.read(&scale);
    assert!((metric.angle-90.).abs()<1e-8);
    assert!((metric.length-8f64.sqrt()).abs()<1e-8);
    assert_eq!(metric.second,Some(metric.length));
    assert_eq!(line.hit(pt(21.,31.),2.),Some(Handle::Body));
    let moved=line.drag(Handle::Body,pt(0.,0.),pt(3.,4.),false);
    assert_eq!(moved.a,pt(13.,24.));assert_eq!(moved.c,Some(pt(33.,4.)));
    let mut b=Book{line:Some(line),scale,..Default::default()};
    b.record(Source::Ruler,"folder/geometry",None).unwrap();
    assert_eq!(b.log[0].file,"geometry");
    assert_eq!(b.log[0].numeric(Column::Angle),Some(90.));
}
#[test]
fn marker_and_sample_are_non_destructive_and_honor_color_precision(){
    let mut d=canvas(290,120);
    d.active_mut().pixels.row_mut(127,1,290)[0]=[2,3,4,65535];
    d.active_mut().pixels.row_mut(128,1,290)[0]=[4,7,10,65535];
    let ctx=Context::standalone();
    let c=sample(&d,Spot{at:pt(127.5,1.5),size:3},false,&ctx).unwrap();
    assert_eq!(c,[3,5,7,14563]);
    let old=d.active;
    let scale=Scale::default();
    let mut m=Marker::new(d.dimensions(),&scale);
    m.length=100.;m.label=false;
    let id=scale_bar(&mut d,&scale,&m,24*MIB,&ctx).unwrap();
    assert_ne!(old,id);assert!(mousedraw_paths::layer_vector(d.active_layer()).unwrap().is_some());
    assert_eq!(d.layer(old).unwrap().pixels.pixel(127,1)[0],2);
    let revision=d.layers.len();
    m.length=1e7;
    assert!(scale_bar(&mut d,&scale,&m,24*MIB,&ctx).is_err());assert_eq!(d.layers.len(),revision);
}
#[test]
fn transformed_samples_keep_order_and_preserve_other_metadata(){
    let mut d=canvas(100,40);
    d.metadata.insert(ROOT.into(),r#"{"future":{"x":2},"extra":{"colorManagement":{"embed":false},"unrelated":"exact"}}"#.into());
    d.metadata.insert(COLOR.into(),r#"{"version":1,"samples":[],"ignore":23}"#.into());
    let mut b=Book{scale:Scale::physical("cm",300.).unwrap(),..Default::default()};
    b.samples=vec![Spot{at:pt(4.5,11.5),size:1},Spot{at:pt(60.5,22.5),size:11}];
    b.add_note(pt(70.,18.),"".into(),[255,210,50]).unwrap();
    b.notes[0].text="检查".into();b.add_group(vec![pt(13.,19.)]).unwrap();
    b.save(&mut d).unwrap();
    assert_eq!(Book::load(&d).unwrap(),b);
    transform(&mut d,[100,40],[80,40],|[x,y]|[x-20.,y]).unwrap();
    d.width=80;
    let c=Book::load(&d).unwrap();
    assert_eq!(c.samples.len(),1);assert_eq!(c.samples[0].size,11);assert_eq!(c.hidden_samples[0].index,0);
    assert_eq!(c.notes[0].at.x,50.);
    transform(&mut d,[80,40],[100,40],|[x,y]|[x+20.,y]).unwrap();
    d.width=100;
    assert_eq!(Book::load(&d).unwrap(),b);
    let raw:serde_json::Value=serde_json::from_str(&d.metadata[ROOT]).unwrap();
    assert_eq!(raw["extra"]["colorManagement"]["embed"],false);
    assert_eq!(raw["future"]["x"],2);assert_eq!(raw["extra"]["unrelated"],"exact");
    let color:serde_json::Value=serde_json::from_str(&d.metadata[COLOR]).unwrap();
    assert_eq!(color["samples"][0]["x"],4);assert_eq!(color["ignore"],23);
}
#[test]
fn non_uniform_transform_requires_recheck_and_invalid_projection_is_atomic(){
    let mut d=canvas(80,60);
    let b=Book{scale:Scale::physical("mm",100.).unwrap(),line:Some(Line{a:Point::ZERO,b:pt(20.,0.),c:None}),..Default::default()};
    b.save(&mut d).unwrap();
    transform(&mut d,[80,60],[160,60],|[x,y]|[x*2.,y]).unwrap();
    let next=Book::load(&d).unwrap();
    assert!(next.scale.recheck);assert_eq!(next.scale.pixels,200.);
    let old=d.metadata.clone();
    assert!(transform(&mut d,[160,60],[160,60],|_|[f64::NAN,0.]).is_err());
    assert_eq!(d.metadata,old);
}
#[test]
fn frontier_merges_regions_across_tile_seams_and_counts_holes(){
    let mut d=canvas(259,259);
    for x in 125..=130{
        for y in 126..=129{
            if x==125||x==130||y==126||y==129{d.active_mut().pixels.row_mut(x,y,259)[0]=[65535;4];}
        }
    }
    let m=inspect(&d,Analysis::default());
    assert_eq!(m.count,1);
    assert_eq!(m.total.pixels,16);assert_eq!(m.total.perimeter,32);
    assert_eq!(m.total.center,pt(128.,128.));
    assert_eq!(m.total.gray.unwrap().min,65535);
}
#[test]
fn connectivity_threshold_minimum_and_border_exclusion_are_independent(){
    let mut d=canvas(132,130);
    for (x,y,alpha) in [(0,1,65535),(126,126,32895),(127,127,32896),(128,128,32897)]{
        d.active_mut().pixels.row_mut(x,y,132)[0]=[1,2,3,alpha];
    }
    let mut opts=Analysis{markers:true,..Default::default()};
    assert_eq!(inspect(&d,opts).count,3);
    opts.connect=8;opts.exclude_border=true;
    let m=inspect(&d,opts);assert_eq!(m.count,1);assert_eq!(m.markers,vec![pt(128.,128.)]);
    opts.minimum=3;
    assert!(analyze(&d,Source::Layer,opts,32*MIB,&Context::standalone()).is_err());
    assert!(analyze(&d,Source::Layer,Analysis::default(),1,&Context::standalone()).is_err());
}
#[test]
fn gray_median_and_histograms_do_not_quantize_sixteen_bit_statistics(){
    let mut d=canvas(256,128);
    for (i,v) in [1,256,257,65534].into_iter().enumerate(){
        d.active_mut().pixels.row_mut(126+i as u32,7,256)[0]=[v,v,v,65535];
    }
    let result=inspect(&d,Analysis{merged:false,histogram:true,..Default::default()});
    let g=result.total.gray.unwrap();
    assert_eq!((g.min,g.max,g.median),(1,65534,256.5));
    assert_eq!(g.sum,66048);
    let mut b=Book::default();b.record(Source::Layer,"test",Some(&result)).unwrap();
    let channels=b.log[0].channels().unwrap();
    assert_eq!(channels[0][0],1);assert_eq!(channels[4][1],2);assert_eq!(channels[3][255],4);
    b.save(&mut d).unwrap();
    assert_eq!(Book::load(&d).unwrap().log,b.log);
}
#[test]
fn full_selection_uses_u64_area_without_addressing_a_canvas_sized_array(){
    let mut d=canvas(65536,65536);d.selection=Some(mousedraw_canvas::Selection::new(d.dimensions(),u16::MAX));
    let opts=Analysis{markers:true,..Default::default()};
    let out=analyze(&d,Source::Selection,opts,MIB,&Context::standalone()).unwrap();
    assert_eq!(out.total.pixels,1u64<<32);assert_eq!(out.markers[0],pt(32768.,32768.));
}
#[test]
fn malformed_data_and_colliding_ids_cannot_replace_a_valid_book(){
    let mut d=canvas(320,160);
    d.metadata.insert(ROOT.into(),r#"{"extra":{"measurements":{"groups":"future"}}}"#.into());
    let raw=d.metadata.clone();
    assert!(Book::load(&d).is_err());assert_eq!(d.metadata,raw);
    let mut b=Book::default();
    b.groups.push(b.groups[0].clone());
    assert!(b.save(&mut d).is_err());assert_eq!(d.metadata,raw);
}
