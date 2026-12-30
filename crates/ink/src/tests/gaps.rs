use super::*;

fn sample(x:f32,y:f32,time:u64)->InkPoint{InkPoint::new(x+0.5,y+0.5,1.,time)}

#[test]
fn disconnected_motion_cannot_turn_a_completed_tap_even_during_taper_replay() {
    for high in [false,true] {
        for taper_end in [0.,7.] {
            let b=Brush {
                size:14., pressure_size:false, hardness:1., spacing:0.08,
                ratio:0.25, follow_initial:true, flow:0.43, opacity:0.79,
                contact:Contact::Legacy, sampling:Sampling::Legacy,
                taper_end,..Default::default()
            }.at_contact(Tool::Brush,high);
            let mut pen=Stroke::new(b.clone(),Tool::Brush,INK,13);
            let mut preview=PreviewSampler::new(b,Tool::Brush,INK,13,[W as u32,H as u32]);
            let mut sheet=Grid::blank(7);
            let (mut actual,mut shown)=(Vec::new(),Vec::new());
            for p in [sample(13.,20.,1000),sample(13.,20.,1100)] {
                pen.push_into(p,&mut sheet,&mut actual);
                preview.push_into(p,&mut shown);
            }
            assert_eq!(actual.len(),1);
            let tap=sheet.clone();
            assert!(tap.at(18,20)[3]>0 && tap.at(13,25)[3]==0);
            pen.start_segment();
            preview.start_segment();
            let same_tap=|sheet:&Grid| {
                for y in 0..H {
                    let r=W*y..W*y+32;
                    assert_eq!(&sheet.pixels[r.clone()],&tap.pixels[r],"tap row {y}");
                }
            };
            for p in [sample(56.,4.,20000),sample(56.,24.,23000)] {
                pen.push_into(p,&mut sheet,&mut actual);
                preview.push_into(p,&mut shown);
                same_tap(&sheet);
            }
            assert_eq!(actual,shown);
            assert!(actual[1].break_before && actual[1].angle.sin()>0.99);
            let up=sample(56.,37.,27000);
            pen.finish_at(up,&mut sheet);
            same_tap(&sheet);
            assert!(sheet.at(56,21)[3]>0);
            assert!(sheet.pixels.chunks_exact(W).all(|row|row[32..44].iter().all(|c| c[3]==0)));
        }
    }
}

#[test]
fn repeated_returns_share_one_opacity_ceiling_for_paint_and_erase() {
    for tool in [Tool::Brush,Tool::Eraser] {
        for high in [false,true] {
            for opacity in [0.35,0.79,0.99] {
                let b=Brush {
                    size:10., pressure_size:false, hardness:1., spacing:0.1,
                    ratio:0.4, follow_initial:true, opacity,
                    contact:Contact::Legacy,..Default::default()
                }.at_contact(tool,high);
                let mut sheet=Grid::blank(8);
                let before=if tool==Tool::Brush {[0;4]}else{INK};
                sheet.pixels.fill(before);
                let mut pen=Stroke::new(b,tool,INK,17);
                pen.push(sample(22.,14.,1000),&mut sheet);
                let hit=sheet.at(22,14);
                assert_ne!(hit,before);
                for i in 1..=9 {
                    pen.start_segment();
                    pen.push(sample(8.,14.,i*10000),&mut sheet);
                    pen.push(sample(51.,14.,i*10000+4000),&mut sheet);
                    assert_eq!(sheet.at(22,14),hit,"{tool:?} {high} {opacity} pass {i}");
                }
                pen.finish_at(sample(54.,14.,100000),&mut sheet);
                assert_eq!(sheet.at(22,14),hit);
            }
        }
    }
}

#[test]
fn interrupted_random_texture_advances_by_painted_length_only() {
    for high in [false,true] {
        let mut b=Brush {
            size:7., spacing:0.4, hardness:0.83, pressure_size:false,
            size_jitter:0.18, angle_jitter:0.42, scatter:0.13, scatter_both:false,
            flow:0.51, opacity:0.79, follow_direction:true,
            texture:Texture::new(3,2,vec![231,61123,2473,33001,59293,47883]),
            texture_strength:0.32, paper:Some(Paper::default()),
            sequence:Some(TipSequence {
                tips:vec![Texture::new(1,1,vec![49801]).unwrap(),Texture::new(1,1,vec![64321]).unwrap()],
                mode:SequenceMode::Bounce, repeat:1,
            }),
            contact:Contact::Legacy,..Default::default()
        };
        b.controls.paper_motion=Some(PaperMotion {mapping:PaperMapping::Warp,..Default::default()});
        let b=b.at_contact(Tool::Brush,high);
        let mut plane=Grid::blank(5);
        let mut stroke=Stroke::new(b.clone(),Tool::Brush,INK,223);
        let mut preview=PreviewSampler::new(b.clone(),Tool::Brush,INK,223,plane.size());
        let mut linear=PreviewSampler::new(b,Tool::Brush,INK,223,plane.size());
        let (mut a,mut p,mut reference)=(Vec::new(),Vec::new(),Vec::new());
        for q in [sample(8.,9.,1000),sample(28.,9.,7000)] {
            stroke.push_into(q,&mut plane,&mut a);
            preview.push_into(q,&mut p);
            linear.push_into(q,&mut reference);
        }
        let n=a.len();
        let first=plane.pixels[..17*W].to_vec();
        stroke.start_segment();
        preview.start_segment();
        let down=sample(28.,32.,90000);
        stroke.push_into(down,&mut plane,&mut a);
        preview.push_into(down,&mut p);
        assert_eq!(a.len(),n);
        let end=sample(69.,32.,94000);
        stroke.finish_at_into(end,&mut plane,&mut a);
        preview.finish_at_into(end,&mut p);
        linear.finish_at_into(sample(69.,9.,11000),&mut reference);
        assert_eq!(a,p);
        assert_eq!(a.len(),reference.len());
        assert!(a.len()>n && a[n].break_before);
        for (i,(dab,mut straight)) in a.iter().zip(reference).enumerate() {
            if i>=n {
                assert!((dab.y-straight.y-23.).abs()<0.00001);
                straight.y=dab.y;
                straight.break_before=i==n;
            }
            assert_eq!(*dab,straight,"particle {i}");
        }
        assert_eq!(&plane.pixels[..17*W],first.as_slice());
        assert!(first.iter().any(|c|c[3]>0));
        assert!(plane.pixels[26*W..].iter().any(|c|c[3]>0));
        assert!(plane.pixels[17*W..25*W].iter().all(|c|c[3]==0));
    }
}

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
