use super::*;
use mousedraw_canvas::{sample,Editor};

fn sheet()->Document{
    let mut d=Document::new(259,260,Depth::Sixteen).unwrap();
    let p=[293,17825,35409,48711];
    for x in 122..135{d.active_mut().pixels.row_mut(x,128,259)[0]=p;}
    d
}
#[test]
fn partial_selection_preserves_low_bits_and_cut_coverage_at_a_tile_seam(){
    let ctx=Context::standalone();
    let mut budget=Work::new(&ctx,4<<20);
    let mut d=sheet();
    let original=d.active_layer().pixels.pixel(127,128);
    let mut s=Selection::rectangle(d.dimensions(),[126,128],[131,130]);
    s.row_mut(127,128)[0]=14258;
    d.selection=Some(s);
    let clip=copy(&d,false,&mut budget).unwrap();
    assert_eq!(clip.pixels.pixel(127,128)[3],mul(14258,original[3]));
    assert_eq!(clip.pixels.pixel(128,128),original);
    assert_eq!(clip.pixels.pixel(125,128),CLEAR);
    fill(&mut d,Pass::clear(false),&mut budget).unwrap();
    let part=d.active_layer().pixels.pixel(127,128);
    assert_eq!(part[..3],original[..3]);
    assert_eq!(part[3],mul(!14258,original[3]));
    assert_eq!(d.active_layer().pixels.pixel(128,128),CLEAR);
    assert_eq!(d.active_layer().pixels.pixel(122,128),original);
    paste(&mut d,&clip,Paste::Outside,&mut budget).unwrap();
    let mask=d.active_layer().mask.as_ref().unwrap();
    assert_eq!(d.active_layer().mask_default,FULL);
    assert_eq!(mask.pixel(127,128)[3],!14258);
    assert_eq!(d.active_layer().pixels.pixel(128,128),original);
    assert!(d.selection.is_none());
}
#[test]
fn alpha_lock_preserves_coverage_and_never_allocates_empty_regions(){
    let mut d=sheet();
    let ctx=Context::standalone();
    d.active_mut().alpha_lock=true;
    let mut budget=Work::new(&ctx,2<<20);
    let prior=d.active_layer().pixels.pixel(125,128);
    fill(&mut d,Pass::solid([7777,19,50129,FULL]),&mut budget).unwrap();
    assert_eq!(d.active_layer().pixels.pixel(125,128),[7777,19,50129,prior[3]]);
    assert_eq!(d.stored_tiles(),2);
    assert!(fill(&mut d,Pass::clear(false),&mut budget).is_err());
}
#[test]
fn canvas_sized_copy_is_a_snapshot_until_written(){
    let mut d=sheet();
    let ctx=Context::standalone();
    let mut budget=Work::new(&ctx,2<<20);
    let clip=copy(&d,false,&mut budget).unwrap();
    assert!(clip.pixels.same(&d.active_layer().pixels));
    paste(&mut d,&clip,Paste::Place,&mut budget).unwrap();
    assert!(clip.pixels.same(&d.active_layer().pixels));
    d.active_mut().pixels.row_mut(130,128,259)[0]=[5;4];
    assert_ne!(clip.pixels.pixel(130,128),[5;4]);
    let mut small=Document::new(130,130,Depth::Eight).unwrap();
    paste(&mut small,&clip,Paste::Place,&mut budget).unwrap();
    assert_eq!(small.active_layer().pixels.pixel(130,128),CLEAR);
    assert_eq!(small.active_layer().pixels.pixel(129,128),quantize(clip.pixels.pixel(129,128),Depth::Eight));
}
#[test]
fn budget_failure_never_publishes_partial_pages_and_opaque_fill_shares_tiles(){
    let ctx=Context::standalone();
    let mut d=Document::new(8192,8192,Depth::Sixteen).unwrap();
    let pass=Pass::solid([257,1407,2,FULL]);
    assert!(fill(&mut d,pass,&mut Work::new(&ctx,256)).is_err());
    assert_eq!(d.stored_tiles(),0);
    fill(&mut d,pass,&mut Work::new(&ctx,1024*1024)).unwrap();
    let p=&d.active_layer().pixels;
    assert_eq!(p.len(),4096);
    assert!(Arc::ptr_eq(p.tile([0,0]).unwrap(),p.tile([63,63]).unwrap()));
    d.active_mut().pixels.row_mut(1,1,8192)[0]=CLEAR;
    assert_eq!(d.active_layer().pixels.pixel(8191,8191),[257,1407,2,FULL]);
}
#[test]
fn mask_edits_preserve_rgb_and_respect_white_base(){
    let ctx=Context::standalone();
    let mut d=sheet();
    let original=d.active_layer().pixels.clone();
    let mut work=Work::new(&ctx,4<<20);
    Selection::new(d.dimensions(),FULL).install_mask(d.active_mut());
    d.edit_mask=true;
    d.selection=Some(Selection::rectangle(d.dimensions(),[127,128],[128,129]));
    fill(&mut d,Pass::solid([0,0,0,FULL]),&mut work).unwrap();
    assert!(d.active_layer().pixels.same(&original));
    let m=d.active_layer().mask.as_ref().unwrap();
    assert_eq!(m.pixel(127,128)[3],0);
    assert_eq!(m.pixel(126,128)[3],FULL);
    assert_eq!(sample(&d,127,128,false)[3],0);
    assert!(sample(&d,126,128,false)[3]>0);
}
#[test]
fn stamp_and_merge_preserve_hidden_layers_then_flatten_includes_virtual_paper(){
    let ctx=Context::standalone();
    let mut d=sheet();
    let mut l=Layer::empty(2,"透明色");
    l.pixels.row_mut(127,128,259)[0]=[8,16,60001,30000];
    d.layers.push(l);
    let mut hidden=Layer::empty(3,"保留");
    hidden.visible=false;
    d.layers.push(hidden);
    let expected=sample(&d,127,128,false);
    let mut work=Work::new(&ctx,16<<20);
    let stamp=combine(&mut d,Merge::StampVisible,&[],&mut work).unwrap();
    assert_eq!(d.layer(stamp).unwrap().pixels.pixel(127,128),expected);
    d.layers.pop();d.active=1;
    combine(&mut d,Merge::Visible,&[],&mut work).unwrap();
    assert_eq!(d.layers.len(),2);
    assert!(!d.layer(3).unwrap().visible);
    assert_eq!(sample(&d,127,128,false),expected);
    let paper=sample(&d,128,128,true);
    combine(&mut d,Merge::Flatten,&[],&mut work).unwrap();
    assert_eq!(d.layers.len(),1);
    assert_eq!(d.active_layer().pixels.pixel(128,128),paper);
    assert_eq!(d.active_layer().pixels.pixel(250,250),[FULL;4]);
    assert!(d.paper.is_none());
}
#[test]
fn clipped_merge_rejects_locks_then_roundtrips_in_one_edit(){
    let ctx=Context::standalone();
    let mut work=Work::new(&ctx,16<<20);
    let mut d=sheet();
    let mut l=Layer::empty(2,"上层");
    l.clip=true;l.locked=true;
    l.pixels.row_mut(127,128,259)[0]=[0,1,123,456];
    d.layers.push(l);
    assert!(combine(&mut d,Merge::Clipping,&[],&mut work).is_err());
    d.active=2;d.active_mut().locked=false;
    let expected=sample(&d,127,128,false);
    let mut e=Editor::new(d);
    e.edit("合并剪贴",|d|combine(d,Merge::Clipping,&[],&mut work).map(drop)).unwrap();
    assert_eq!(e.doc().layers.len(),1);
    assert_eq!(sample(e.doc(),127,128,false),expected);
    assert!(e.undo());
    assert_eq!(e.doc().layers.len(),2);
    assert!(e.doc().active_layer().clip);
}

#[test]
fn selection_copy_and_fill_keep_packed_undo_tiles_cold() {
    let mut d = sheet();
    let original = d.active_layer().pixels.clone();
    for (key, tile) in original.iter() {
        d.active_mut().pixels.set(key, Some(Arc::new(tile.compact_rows().unwrap())));
    }
    let prior = d.active_layer().pixels.clone();
    let ctx = Context::standalone();
    let mut w = Work::new(&ctx, 8 << 20);
    d.selection = Some(Selection::rectangle(d.dimensions(), [125,127], [132,130]));
    let saved = copy(&d, false, &mut w).unwrap();
    fill(&mut d, Pass::clear(false), &mut w).unwrap();
    assert_eq!(saved.pixels.pixel(128,128), original.pixel(128,128));
    for (key, page) in prior.iter() {
        assert!(page.same_pixels(original.tile(key).unwrap()));
        assert!(page.contiguous_pixels().is_none());
    }
    assert_eq!(d.active_layer().pixels.pixel(128,128), CLEAR);
    assert_eq!(d.active_layer().pixels.pixel(134,128), original.pixel(134,128));
}
