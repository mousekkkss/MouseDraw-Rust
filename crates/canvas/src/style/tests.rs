use super::*;
use crate::{Depth,Editor,Selection,flatten_tile,sample,sample_span};
use mousedraw_style::{Kind,Step};
fn appearance(kind:Kind)->Style{
    let mut s=Style::default();s.add(kind).unwrap();s
}
fn doc()->Document{
    let mut d=Document::new(296,64,Depth::Sixteen).unwrap();
    d.paper=None;
    for y in 16..48{d.active_mut().pixels.row_mut(119,y,296)[..9].fill([109,9321,41111,65535]);}
    d
}
#[test]
fn clearing_a_style_retains_legacy_fields_and_exact_source_words(){
    let mut d=doc();let raw=d.active_layer().pixels.clone();
    d.active_mut().metadata.insert(OLD_ROW.into(),r#"{"unrelated":{"a":87}}"#.into());
    let mut s=appearance(Kind::ColorOverlay);s.items[0].set_color(false,[5,7,13]);
    write(d.active_mut(),&s).unwrap();
    assert!(present(&d));assert_eq!(read(d.active_layer()).unwrap(),Some(s));
    assert_eq!(sample(&d,124,21,false),[5,7,13,65535]);
    set(d.active_mut(),None).unwrap();
    assert!(!present(&d));assert_eq!(sample(&d,124,21,false),[109,9321,41111,65535]);
    assert!(d.active_layer().pixels.same(&raw));
    assert_eq!(&*d.active_layer().metadata[OLD_ROW],r#"{"unrelated":{"a":87}}"#);
}
#[test]
fn fill_zero_does_not_hide_stroke_and_undo_restores_neighbors(){
    let mut e=Editor::new(doc());
    e.edit("描边",|d|{
        let l=d.active_mut();l.fill_opacity=0;write(l,&appearance(Kind::Stroke))
    }).unwrap();
    let d=e.doc();
    assert_eq!(sample(d,127,21,false),CLEAR);
    assert_eq!(sample(d,128,21,false),[65535;4]);
    let mut row=[CLEAR;8];sample_span(d,126,21,false,&mut row);
    let tile=flatten_tile(d,[1,0],false);
    assert_eq!(&row[2..],&tile[21*SIDE..21*SIDE+6]);
    assert!(e.undo());assert_eq!(sample(e.doc(),128,21,false),CLEAR);
    assert_ne!(sample(e.doc(),127,21,false),CLEAR);
    assert!(e.redo());assert_eq!(sample(e.doc(),128,21,false),[65535;4]);
}
#[test]
fn after_masks_clip_exterior_independently_and_cow_invalidates_cached_rows(){
    let mut d=doc();
    let mut m=Selection::new(d.dimensions(),65535);
    m.row_mut(128,29)[0]=13011;m.install_mask(d.active_mut());
    let mut v=Selection::new(d.dimensions(),65535);
    v.row_mut(128,29)[0]=50123;
    crate::vector_mask::set(&mut d,1,Some(&v)).unwrap();
    let mut s=appearance(Kind::Stroke);
    write(d.active_mut(),&s).unwrap();
    assert_eq!(sample(&d,128,29,false)[3],65535);
    s.mask_hides_effects=true;s.vector_hides_effects=true;
    write(d.active_mut(),&s).unwrap();
    let before=d.clone();
    assert_eq!(sample(&d,128,29,false)[3],mul(13011,50123));
    d.active_mut().mask.as_mut().unwrap().row_mut(128,29,296)[0][3]=40003;
    assert_eq!(sample(&d,128,29,false)[3],mul(40003,50123));
    d.active_mut().pixels=Tiles::default();
    assert_eq!(sample(&d,128,29,false),CLEAR);
    assert_eq!(sample(&before,128,29,false)[3],mul(13011,50123));
}
#[test]
fn styled_folder_and_clipping_stack_keep_original_edge_coverage(){
    let mut d=doc();d.active_mut().parent=Some(3);
    d.active_mut().pixels.row_mut(124,22,296)[0][3]=30173;
    let mut top=Layer::empty(2,"颜色");top.parent=Some(3);top.clip=true;
    top.pixels.row_mut(124,22,296)[0]=[8,11,991,65535];
    let mut group=Layer::empty(3,"组");group.group=true;group.passthrough=true;
    write(&mut group,&appearance(Kind::Stroke)).unwrap();
    d.layers.extend([top,group]);
    // Partial alpha on an isolated point is also an antialiased edge of
    // the stroke, so check clipping separately from the exterior.
    assert_eq!(sample(&d,128,29,false),[65535;4]);
    let mut style=Style::default();style.channels=[true,true,false];
    write(&mut d.layers[2],&style).unwrap();
    assert_eq!(sample(&d,124,22,false),[8,11,0,30173]);
}
#[test]
fn shallow_and_deep_knockout_in_a_pass_folder_have_different_targets(){
    let mut d=doc();
    let mut inner=Layer::empty(2,"组内底色");inner.parent=Some(4);
    inner.pixels.row_mut(123,25,296)[0]=[2,3,4,65535];
    let mut cut=Layer::empty(3,"挖空");cut.parent=Some(4);cut.fill_opacity=0;
    cut.pixels.row_mut(123,25,296)[0]=[202,303,404,65535];
    let mut style=Style{knockout:Knockout::Shallow,..Style::default()};
    write(&mut cut,&style).unwrap();
    let mut group=Layer::empty(4,"组");group.group=true;group.passthrough=true;d.layers.extend([inner,cut,group]);
    assert_eq!(sample(&d,123,25,false),[109,9321,41111,65535]);
    style.knockout=Knockout::Deep;write(&mut d.layers[2],&style).unwrap();
    assert_eq!(sample(&d,123,25,false),CLEAR);
    d.layers[3].passthrough=false;
    assert_eq!(sample(&d,123,25,false),CLEAR);
}
#[test]
fn invalid_legacy_effect_cannot_damage_a_paint_layer(){
    let mut d=doc();
    d.active_mut().metadata.insert(OLD_ROW.into(),r#"{"style":{"items":[{"kind":"unknown"}]}}"#.into());
    assert!(read(d.active_layer()).is_err());assert!(!present(&d));
    assert_eq!(sample(&d,122,41,false),[109,9321,41111,65535]);
    let mut p=Step::new(Kind::Stroke);p.size=1e8;
    assert!(write(d.active_mut(),&Style{items:vec![p],..Style::default()}).is_err());
    assert!(read(d.active_layer()).is_err());
}
