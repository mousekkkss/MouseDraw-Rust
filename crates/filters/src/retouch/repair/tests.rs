use super::*;

fn plane(w:u32,h:u32,color:Color)->Document{
    let mut doc=Document::new(w,h,Depth::Sixteen).unwrap();
    for y in 0..h{
        let mut x=0;
        while x<w{
            let r=doc.active_mut().pixels.row_mut(x,y,w);
            r.fill(color);x+=r.len()as u32;
        }
    }
    doc
}
fn erase(doc:&mut Document,rect:[u32;4])->Selection{
    let [l,t,r,b]=rect;let width=doc.width;
    for y in t..b{for x in l..r{doc.active_mut().pixels.row_mut(x,y,width)[0]=[61907,37112,11998,65535];}}
    Selection::rectangle(doc.dimensions(),[l,t],[r,b])
}
#[test]
fn every_automatic_method_recovers_a_constant_background_across_page_boundaries(){
    let color=[12261,6321,40121,65535];let mut doc=plane(260,48,color);
    let mask=erase(&mut doc,[117,7,158,21]);let ctx=Context::standalone();
    for method in [Method::Content,Method::Nearby,Method::Texture,Method::Guided]{
        let o=Repair{method,rotation:4,scale:true,mirror:true,map:Map{source:[0.,20.],..Map::default()},..Default::default()};
        let result=solve(&doc,o,&mask,None,None,32<<20,&ctx).unwrap();
        assert_eq!(result.filled,41*14);assert_eq!(result.dirty.len(),2);assert!(result.patches>1);
        assert_eq!(result.pixels.pixel(123,11),color);assert_eq!(result.pixels.pixel(139,19),color);
        assert!(Arc::ptr_eq(result.pixels.tile([2,0]).unwrap(),doc.active_layer().pixels.tile([2,0]).unwrap()));
    }
}
#[test]
fn sampling_mask_excludes_pixels_and_a_new_layer_only_contains_the_target(){
    let mut doc=plane(93,42,[603,2509,995,65535]);let color=[197,4555,2048,65535];
    let mask=erase(&mut doc,[11,10,22,21]);
    doc.active_mut().pixels.row_mut(53,25,93)[0]=color;
    let valid=Selection::rectangle(doc.dimensions(),[53,25],[54,26]);
    let o=Repair{output:Output::New,color:0,..Default::default()};
    let result=solve(&doc,o,&mask,Some(&valid),None,32<<20,&Context::standalone()).unwrap();
    assert_eq!(result.donors,1);assert_eq!(result.pixels.pixel(19,13),color);
    assert_eq!(result.pixels.pixel(53,25),CLEAR);
    assert_ne!(doc.active_layer().pixels.pixel(19,13),color);
    let empty=Selection::new(doc.dimensions(),0);
    assert!(solve(&doc,o,&mask,Some(&empty),None,32<<20,&Context::standalone()).is_err());
}
#[test]
fn sampled_healing_matches_boundary_tone_and_preserves_fine_detail(){
    let mut doc=plane(48,28,[12279,6541,7089,65535]);
    let mask=erase(&mut doc,[11,11,20,17]);
    let mut sample=plane(48,28,[16279,10541,11089,65535]);
    sample.active_mut().pixels.row_mut(13,13,48)[0]=[16280,10543,11092,65535];
    let source=Reference::from_doc(&sample,sample.active,false,Range::Current,false).unwrap();
    let o=Repair{method:Method::Manual,color:10,..Default::default()};
    let healed=solve(&doc,o,&mask,None,Some(source.clone()),32<<20,&Context::standalone()).unwrap();
    assert_eq!(healed.pixels.pixel(13,13),[12280,6543,7092,65535]);
    let patched=solve(&doc,Repair{replace:true,..o},&mask,None,Some(source),32<<20,&Context::standalone()).unwrap();
    assert_eq!(patched.pixels.pixel(13,13),[16280,10543,11092,65535]);
}
#[test]
fn correct_a_single_nearest_pupil_without_changing_the_white_reflection_or_alpha(){
    let mut d=plane(30,19,[9612,20111,7652,65535]);
    let red=[59017,2391,3187,54231];
    for (cx,cy) in [(14,9),(22,11)]{
        for x in cx-2..=cx+2{for y in cy-2..=cy+2{d.active_mut().pixels.row_mut(x,y,30)[0]=red;}}
    }
    d.active_mut().pixels.row_mut(14,9,30)[0]=[65535;4];
    let target=Selection::new(d.dimensions(),65535);
    let o=Repair{method:Method::Eye,range:Range::Current,..Default::default()};
    let result=solve(&d,o,&target,None,None,32<<20,&Context::standalone()).unwrap();
    assert_eq!(result.pixels.pixel(14,9),[65535;4]);assert_eq!(result.pixels.pixel(22,11),red);
    let pupil=result.pixels.pixel(15,9);assert!(pupil[0]<2391);assert_eq!(pupil[3],red[3]);
}
#[test]
fn spot_session_preview_never_commits_the_tint_and_selection_is_applied_once(){
    let background=[7013,5997,5949,65535];
    let mut d=plane(51,27,background);erase(&mut d,[24,12,25,13]);
    let mut mask=Selection::new(d.dimensions(),0);mask.row_mut(24,12)[0]=32768;
    d.selection=Some(mask);
    let brush=Brush{size:9.,pressure_size:false,hardness:1.,..Default::default()};
    let ctx=Context::standalone();
    let mut session=Session::new(d.clone(),Recipe::new(Kind::Spot,brush),None,32<<20).unwrap();
    let p=InkPoint::new(24.5,12.5,1.,504);
    session.advance(&[p],None,&ctx).unwrap();
    let preview=session.preview().active_layer().pixels.pixel(24,12);
    let expected=interpolate(d.active_layer().pixels.pixel(24,12),background,32768);
    session.advance(&[],Some(p),&ctx).unwrap();let result=session.finish().unwrap();
    assert_ne!(preview,expected);assert_eq!(result.active_layer().pixels.pixel(24,12),expected);
    assert_eq!(result.active_layer().pixels.pixel(25,12),background);
}
#[test]
fn a_whole_image_selection_with_no_donors_is_rejected_before_any_write(){
    let doc=plane(88,20,[3281,4010,9911,65535]);let original=doc.active_layer().pixels.clone();
    let mask=Selection::new(doc.dimensions(),65535);let ctx=Context::standalone();
    for bytes in [256,32<<20]{assert!(solve(&doc,Repair::default(),&mask,None,None,bytes,&ctx).is_err())}
    assert!(original.same(&doc.active_layer().pixels));
}
