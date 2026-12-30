use super::*;

fn sample(x:f32,y:f32,time:u64)->InkPoint{InkPoint::new(x+0.5,y+0.5,1.,time)}

#[test]
fn no_contour_across_a_gap_and_a_single_length_replay(){
    for taper in [0.,7.]{
        let brush=Brush{size:4.,hardness:1.,stabilization:0.33,taper_end:taper,..Default::default()};
        let mut pen=Stroke::new(brush.clone(),Tool::Brush,INK,3);
        let mut sheet=Grid::blank(5);
        pen.push(sample(7.,5.,1000),&mut sheet);
        pen.push(sample(32.,5.,7000),&mut sheet);
        pen.start_segment();
        assert!(pen.predict(5000).is_none());
        let first=pen.push(sample(7.,33.,8000),&mut sheet);
        assert!(first[0].break_before&&first[0].distance>22.);
        pen.push(sample(43.,33.,12000),&mut sheet);
        pen.finish_at(sample(48.,33.,14000),&mut sheet);
        assert!(sheet.at(17,5)[3]>0&&sheet.at(17,33)[3]>0);
        assert!(sheet.pixels[10*W..27*W].iter().all(|&c|c==[0;4]));
    }
}

#[test]
fn spacing_and_tip_sequence_continue_over_skipped_travel(){
    let b=Brush{size:6.,spacing:0.41,size_jitter:0.12,flow:0.4,grain:0.12,
        pressure_size:false,..Default::default()};
    let mut full=Grid::blank(7);
    let mut split=Grid::blank(8);
    let mut a=Stroke::new(b.clone(),Tool::Brush,INK,8);
    let mut bseg=Stroke::new(b.clone(),Tool::Brush,INK,8);
    let mut preview=PreviewSampler::new(b,Tool::Brush,INK,8,split.size());
    let start=sample(7.,5.,1000);
    let next=sample(28.,5.,9000);
    let mut aa=Vec::new();
    let mut bb=Vec::new();
    let mut cc=Vec::new();
    for p in [start,next]{
        a.push_into(p,&mut full,&mut aa);
        bseg.push_into(p,&mut split,&mut bb);
        preview.push_into(p,&mut cc);
    }
    bseg.start_segment();
    preview.start_segment();
    let anchor=sample(28.,34.,14000);
    bseg.push_into(anchor,&mut split,&mut bb);
    preview.push_into(anchor,&mut cc);
    let final_=sample(62.,34.,22000);
    a.finish_at_into(sample(62.,5.,17000),&mut full,&mut aa);
    bseg.finish_at_into(final_,&mut split,&mut bb);
    preview.finish_at_into(final_,&mut cc);
    assert_eq!(bb,cc);
    assert_eq!(aa.len(),bb.len());
    assert_eq!(bb.iter().filter(|d|d.break_before).count(),1);
    for (a,b) in aa.iter().zip(bb){
        assert_eq!(a.distance,b.distance);
        assert_eq!(a.x,b.x);
        assert_eq!(a.radius,b.radius);
        assert_eq!(a.flow,b.flow);
    }
    assert!(split.pixels[10*W..27*W].iter().all(|&c|c==[0;4]));
}

#[test]
fn an_idle_return_path_cannot_charge_the_airbrush_or_drag_pigment(){
    for tool in [Tool::Brush,Tool::Smudge]{
        let mut paper=Grid::blank(7);
        for p in &mut paper.pixels[..13*W]{*p=INK;}
        let b=Brush{size:5.,hardness:0.81,airbrush_hz:if tool==Tool::Brush{120.}else{0.},..Default::default()};
        let mut pen=Stroke::new(b,tool,INK,31);
        pen.push(sample(7.,4.,1000),&mut paper);
        pen.push(sample(23.,4.,5000),&mut paper);
        pen.start_segment();
        let resumed=pen.push(sample(14.,32.,700000),&mut paper);
        assert!(resumed.len()<=1);
        pen.finish_at(sample(18.,32.,704000),&mut paper);
        assert!(paper.pixels[14*W..26*W].iter().all(|&c|c==[0;4]));
        if tool==Tool::Smudge{assert!(paper.pixels[27*W..].iter().all(|&c|c==[0;4]));}
    }
}
