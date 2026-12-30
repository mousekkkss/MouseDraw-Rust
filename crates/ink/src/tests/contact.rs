//! Numerical references for synthetic 16-bit deposits and fractional clocks.
use super::*;

fn at(x:f32,p:f32,us:u64)->InkPoint { InkPoint::new(x,20.5,p,us) }
fn pen()->Brush {
    Brush {size:20.,pressure_size:false,hardness:1.,spacing:0.125,
        contact:Contact::Fine,..Brush::default()}
}

#[test]
fn authored_contact_mode_resolves_once_and_old_json_stays_standard() {
    let old:Brush=serde_json::from_str(r#"{"size":51,"flow":0.25}"#).unwrap();
    assert_eq!(old.contact,Contact::Standard);
    assert!(old.paper.is_none() && !old.flat_deposit && !old.dynamic_ceiling());
    let import=Brush {contact:Contact::Legacy,flat_deposit:true,..old};
    for (high,expected) in [(false,Contact::Standard),(true,Contact::Fine)] {
        let active=import.clone().for_precision(high);
        assert_eq!(active.contact,expected);
        assert_eq!(active.clone().for_precision(!high),active);
        let bytes=serde_json::to_vec(&active).unwrap();
        assert_eq!(serde_json::from_slice::<Brush>(&bytes).unwrap(),active);
    }
    assert_eq!(import.contact,Contact::Legacy);
}

#[test]
fn one_tenth_percent_flow_rounds_after_each_accumulation_even_at_16_bit_alpha() {
    let b=Brush {flow:0.001,airbrush_hz:200.,..pen()};
    for scalar in [false,true] {
        let mut grid=Grid::blank(4);
        let mut stroke=Stroke::new(b.clone(),Tool::Brush,INK,7);
        if scalar {stroke=stroke.scalar_reference();}
        let mut count=0;
        for (n,expected) in [(1,66),(2,131),(3,196),(8,521),(16,1041),(32,2065),
                                         (64,4065),(128,7876),(256,14806)] {
            while count<n {
                let dabs=stroke.push(at(20.5,1.,1+count*5000),&mut grid);
                assert_eq!(dabs.len(),1);
                count+=1;
            }
            // alpha[n] = round(alpha[n-1] + (65535-alpha[n-1])/1000).
            assert_eq!(grid.at(20,20),[INK[0],INK[1],INK[2],expected]);
        }
        stroke.finish_at(at(20.5,1.,1_275_001),&mut grid);
        assert_eq!(grid.at(20,20)[3],14806);
    }
}

#[test]
fn soft_round_knee_and_head_depth_are_analytic_at_large_sizes() {
    let mut grid=Grid::blank(9);
    let b=Brush {size:100.,hardness:0.5,..pen()};
    let mut stroke=Stroke::new(b.clone(),Tool::Brush,INK,1);
    stroke.push(at(10.5,1.,0),&mut grid);
    // Radius 50, inner 25. Distances 31,37,50 are 24%,48%,100% of the ramp.
    for (x,a) in [(35,65535),(41,193*257),(47,131*257),(60,0)] {
        assert_eq!(grid.at(x,20)[3],a,"x {x}");
    }
    let mut depth=Grid::blank(W);
    let mut stroke=Stroke::new(Brush {head_depth:0.5,..b},Tool::Brush,INK,1);
    stroke.push(at(10.5,1.,0),&mut depth);
    assert_eq!(depth.at(41,20)[3],131*257);
    assert_eq!(depth.at(47,20)[3],7*257);
    assert_eq!(depth.at(48,20)[3],0);
}

#[test]
fn flat_flow_is_a_local_maximum_through_a_return_pass_and_true_release() {
    let b=Brush {flat_deposit:true,flow:0.5,pressure_opacity:true,..pen()};
    for tool in [Tool::Brush,Tool::Eraser] {
        let mut grid=Grid::blank(5);
        if tool==Tool::Eraser {grid.pixels.fill(INK);}
        let mut stroke=Stroke::new(b.clone(),tool,INK,12);
        let mut trace=PreviewSampler::new(b.clone(),tool,INK,12,grid.size());
        for (i,(x,p,alpha)) in [(30.5,0.25,8192),(33.,0.75,24576),(35.5,0.1,24576),
                                      (33.,0.25,24576),(30.5,1.,32768)].into_iter().enumerate() {
            let sample=at(x,p,1+i as u64*978);
            let dabs=stroke.push(sample,&mut grid);
            let mut live=vec![];
            trace.push_into(sample,&mut live);
            assert_eq!(dabs,live);
            assert_eq!(dabs.len(),1);
            assert_eq!(dabs[0].flow,1.);
            assert_eq!(dabs[0].ceiling,p*0.5);
            let expected=if tool==Tool::Brush {alpha} else {65535-alpha};
            assert_eq!(grid.at(32,20)[3],expected);
        }
        let before=grid.pixels.clone();
        stroke.finish_at(at(30.5,0.,5000),&mut grid);
        assert_eq!(before,grid.pixels);
    }
    let mut grid=Grid::blank(4);
    let mut zero=Stroke::new(b,Tool::Brush,INK,1);
    assert!(zero.push(at(12.5,0.,1),&mut grid).is_empty());
    assert_eq!(grid.writes,0);
}

#[test]
fn a_translucent_head_accumulates_but_sheet_material_limits_repeated_contacts() {
    let mut paper=Brush {texture:Texture::new(1,1,vec![0]),texture_strength:1.,
        paper:Some(Paper{depth:0.75,stretch:1.}),..pen()};
    let mut mask=paper.clone();
    mask.paper=None;
    mask.texture_strength=0.5;
    let mut pattern=Grid::blank(7);
    let mut accumulated=Grid::blank(2);
    let mut s=Stroke::new(paper.clone(),Tool::Brush,INK,1);
    let mut m=Stroke::new(mask,Tool::Brush,INK,1);
    for (i,expected) in [32768,49152,57344].into_iter().enumerate() {
        let p=at(20.5+i as f32*2.5,1.,1+i as u64*1100);
        s.push(p,&mut pattern);
        m.push(p,&mut accumulated);
        // Full sensor input yields 0.08 + 0.56 * 0.75 = 0.50 protection.
        assert_eq!(pattern.at(22,20)[3],32768);
        assert_eq!(accumulated.at(22,20)[3],expected);
    }
    paper.paper=None;
    paper.texture=None;
    paper.tip=Texture::colored(1,1,vec![[1,12345,65431,1]]);
    let mut tip=Grid::blank(5);
    let mut stamp=Stroke::new(paper,Tool::Brush,INK,3);
    stamp.push(at(22.5,1.,1),&mut tip);
    assert_eq!(tip.at(22,20),[1,12345,65431,1]);
    stamp.finish_at(at(25.,1.,998),&mut tip);
    assert_eq!(tip.at(22,20),[1,12345,65431,2]);
}

#[test]
fn rotated_low_flow_color_stamp_retraces_a_tile_seam_at_both_depths() {
    use std::f32::consts::FRAC_PI_2;

    // The 5x3 image is oriented vertically. Its three alpha rows become
    // columns of 1/4, 1/2 and 3/4, and the two rows of the rotated repeat
    // texture supply 1/2 at x=31 and 3/4 at x=32. All samples are centred.
    let tip = Texture::colored(5, 3, [49151, 32768, 16384].into_iter().flat_map(|a| {
        (0..5).map(move |x| [1001 + 3 * x, 20000 + 189 * x, 40000 + 57 * x, a])
    }).collect()).unwrap();
    let sheet = Texture::new(4, 2, vec![32768,32768,32768,32768,49151,49151,49151,49151]).unwrap();
    let source = Brush {
        size: 5.,
        angle: FRAC_PI_2,
        tip: Some(tip),
        texture: Some(sheet),
        texture_strength: 1.,
        texture_angle: FRAC_PI_2,
        flow: 1. / 128.,
        opacity: 0.75,
        // Stay on the near side of 1px at the exact boundary in binary32.
        spacing: 0.2_f32.next_down(),
        contact: Contact::Legacy,
        sampling: Sampling::Legacy,
        ..pen()
    };
    for high in [false, true] {
        let b = source.clone().for_precision(high);
        let mut reference = None;
        for (span, scalar) in [(32, false), (3, false), (7, true)] {
            let mut grid = Grid::blank(span);
            let mut pen = Stroke::new(b.clone(), Tool::Brush, INK, 31);
            if scalar {
                pen = pen.scalar_reference();
            }
            let mut preview = PreviewSampler::new(b.clone(), Tool::Brush, INK, 31, grid.size());
            let (mut shown, mut saved) = (Vec::new(), Vec::new());
            for (p, alpha) in [(at(31.5, 1., 1), [96, 216]), (at(32.5, 1., 500), [144, 359])] {
                preview.push_into(p, &mut shown);
                pen.push_into(p, &mut grid, &mut saved);
                assert_eq!(shown, saved);
                assert_eq!([grid.at(31, 20)[3], grid.at(32, 20)[3]], alpha);
            }
            let end = at(31.5, 1., 1001);
            preview.finish_at_into(end, &mut shown);
            pen.finish_at_into(end, &mut grid, &mut saved);
            assert_eq!(shown, saved);
            assert_eq!(saved.len(), 3);
            // Before 75% opacity the centre columns accumulate
            // 128 -> 192 -> 320 and 288 -> 479 -> 765, respectively.
            for (x, alpha) in [(30, 144), (31, 240), (32, 574), (33, 144)] {
                assert_eq!(grid.at(x, 20), [1007, 20378, 40114, alpha]);
            }
            assert_eq!(grid.at(31, 19), [1004, 20189, 40057, 240]);
            assert_eq!(grid.at(31, 21), [1010, 20567, 40171, 240]);
            assert_eq!(grid.at(29, 20), [0; 4]);
            assert_eq!(grid.at(34, 20), [0; 4]);
            if let Some(pixels) = &reference {
                assert_eq!(pixels, &grid.pixels);
            } else {
                reference = Some(grid.pixels);
            }
        }
    }
}

#[test]
fn fractional_millisecond_timing_updates_speed_even_between_two_marks() {
    let mut b=Brush {spacing:0.125,speed_limit:2.,speed_damping:0.5,..pen()};
    b.dynamics.velocity_flow=Curve(vec![[0.,1.],[1.,0.]]);
    let mut grid=Grid::blank(4);
    let mut s=Stroke::new(b.clone(),Tool::Brush,INK,12);
    let mut preview=PreviewSampler::new(b,Tool::Brush,INK,12,grid.size());
    let mut shown=vec![];
    let mut saved=vec![];
    for sample in [at(10.5,1.,1),at(11.,1.,501),at(11.5,1.,1001),at(13.,1.,1751)] {
        preview.push_into(sample,&mut shown);
        s.push_into(sample,&mut grid,&mut saved);
    }
    let up=at(15.5,1.,3001);
    preview.finish_at_into(up,&mut shown);
    s.finish_at_into(up,&mut grid,&mut saved);
    assert_eq!(shown,saved);
    // Speeds 0.25, 0.375, 0.6875 and 0.84375, with the first
    // two sensor updates arriving before the next stamp.
    assert_eq!(saved.len(),3);
    for (d,v) in saved.iter().zip([1.,0.3125,0.15625]) {
        assert!((d.flow-v).abs()<2e-6);
    }
}
