use super::*;
use crate::geometry::{Basis,Kernel,Layout,resize};
fn source()->Document{
    let mut d=Document::new(260,139,Depth::Sixteen).unwrap();
    d.active_mut().pixels.row_mut(2,7,260)[0]=[40,4500,223,17491];
    d.active_mut().pixels.row_mut(145,12,260)[0]=[8,6,1,65535];
    d
}
#[test]
fn legacy_board_keeps_unknown_attributes_and_old_layer_names(){
    let mut d=source();
    d.active_mut().metadata.insert("mds1.row".into(),r#"{"id":"old-row"}"#.into());
    d.metadata.insert(ROOT.into(),json!({"extra":{"artboards":[
        {"id":"b","name":"图","layerIds":["old-row"],"x":8,"y":2,"w":100,"h":53,"bleed":10,"hidden":true,"background":"#AabbCC","foreign":[1,3]}
    ],"showArtboards":false,"slices":{"visible":true,"items":[],"future":44}},"unknown":{"v":3}}).to_string().into());
    let mut b=Book::read(&d,Kind::Boards).unwrap();
    assert!(!b.visible&&b.items[0].hidden);
    assert_eq!(b.items[0].layers.as_ref().unwrap()[0],layer_key(d.active_layer()));
    assert_eq!(b.items[0].export_area(),[-2,-8,120,73]);
    assert_eq!(b.items[0].background,Some([170,187,204]));
    b.items[0].name="第二稿".into();b.save(&mut d).unwrap();
    let mut s=Book::read(&d,Kind::Slices).unwrap();
    let mut item=Item::new(Kind::Slices,0,[110,0,15,35]);item.quality=81;
    item.url="https://example.invalid".into();item.linked=Some(layer_key(d.active_layer()));
    s.push(item.clone()).unwrap();s.push(item).unwrap();s.save(&mut d).unwrap();
    let r=root(&d).unwrap();
    assert_eq!(r["extra"]["artboards"][0]["foreign"],json!([1,3]));
    assert_eq!(r["extra"]["slices"]["future"],44);
    assert_eq!(r["unknown"]["v"],3);
    let saved=Book::read(&d,Kind::Slices).unwrap();
    assert_eq!(saved.items[0].quality,81);assert_ne!(saved.items[0].id,saved.items[1].id);
    assert_eq!(saved.items[0].linked.as_deref(),Some("old-row"));
}
#[test]
fn resize_rotate_and_crop_remap_both_books_in_document_coordinates(){
    let mut d=source();
    for kind in [Kind::Boards,Kind::Slices]{
        let mut b=Book::empty(kind);b.push(Item::new(kind,0,[10,5,55,29])).unwrap();b.save(&mut d).unwrap();
    }
    let ctx=Context::standalone();let mut w=Work::new(&ctx,128<<20);
    resize(&mut d,[520,278],Kernel::Cubic,&mut w).unwrap();
    Layout::turn(d.dimensions(),Basis::Clockwise).apply(&mut d,&mut w).unwrap();
    for kind in [Kind::Boards,Kind::Slices]{
        assert_eq!(Book::read(&d,kind).unwrap().items[0].area,[210,20,58,110]);
    }
    Layout::canvas(d.dimensions(),[75,85],[-220,-10]).apply(&mut d,&mut w).unwrap();
    for kind in [Kind::Boards,Kind::Slices]{
        assert_eq!(Book::read(&d,kind).unwrap().items[0].area,[0,10,48,75]);
    }
}
#[test]
fn automatic_regions_cover_each_gap_once_even_when_manual_slices_overlap(){
    let mut v=Vec::new();
    for b in [[1,1,4,4],[2,3,5,3],[5,2,1,2],[4,4,1,1],[6,0,2,1]]{
        v.push(Item::new(Kind::Slices,v.len(),b));
    }
    let auto=gaps(&v,[11,8],64).unwrap();
    for y in 0..8{for x in 0..11{
        let covers=|[a,b,w,h]:BoxPx|x>=a&&x<a+w&&y>=b&&y<b+h;
        let filled=v.iter().any(|v|covers(v.area));
        assert_eq!(auto.iter().filter(|r|covers(**r)).count(),usize::from(!filled));
    }}
    assert!(gaps(&v,[11,8],1).is_err());
}
#[test]
fn divisions_respect_margins_and_full_integer_extent(){
    let q=Division{columns:3,rows:2,gap:3,margin:1,pixels:false};
    let cells=q.split([50,40,300,80],6).unwrap();
    assert_eq!(cells.len(),6);assert_eq!(union(cells.clone()),Some([51,41,298,78]));
    assert_eq!(cells[2][0]+cells[2][2],349);
    assert_eq!(cells[1][0]-cells[0][0]-cells[0][2],3);
    assert!(q.split([0,0,5,5],8).is_err());
    let q=Division{columns:4,rows:4,gap:0,margin:0,pixels:true};
    let cells=q.split([0,0,9,9],10).unwrap();
    assert_eq!(cells.last(),Some(&[8,8,1,1]));
    assert!(q.split([0,0,65000,65000],512).is_err());
}
#[test]
fn frame_reuses_source_and_discards_neither_mask_nor_original(){
    let mut d=source();let root=d.active;
    let old=d.active_layer().pixels.clone();
    let ctx=Context::standalone();let mut w=Work::new(&ctx,256<<20);
    let mut s=frame::Spec::new([1,1,248,119]);s.fit=frame::Fit::Keep;
    s.shape=frame::Shape::Ellipse;
    frame::install(&mut d,s,frame::Content::Layers(vec![root]),&[root],false,&mut w).unwrap();
    assert!(frame::existing(d.active_layer()));
    let before=mousedraw_smart::info(&d,d.active).unwrap();
    assert!(d.layer(root).unwrap().visible&&old.same(&d.layer(root).unwrap().pixels));
    assert_eq!(d.active_layer().pixels.pixel(2,7),old.pixel(2,7));
    let mask=d.active_layer().mask.as_ref().unwrap();
    assert_eq!(mask.pixel(1,1)[3],0);assert_eq!(mask.pixel(128,60)[3],FULL);
    assert!(mask.iter().any(|(_,t)|t.pixels().iter().any(|p|p[3]!=0&&p[3]!=FULL)));
    let mut spec=frame::Spec::read(d.active_layer(),d.dimensions()).unwrap();
    spec.area[0]+=3;
    frame::install(&mut d,spec,frame::Content::Existing,&[],true,&mut w).unwrap();
    let info=mousedraw_smart::info(&d,d.active).unwrap();assert_eq!(info.id,before.id);
    assert_eq!(d.active_layer().pixels.pixel(5,7),old.pixel(2,7));
    assert_eq!(d.layers.len(),2);d.validate().unwrap();
}
#[test]
fn failed_or_cancelled_frame_never_installs_a_partial_mask(){
    let mut d=source();let orig=d.active;
    let mut s=frame::Spec::new([0,0,128,128]);s.shape=frame::Shape::Selection;
    let ctx=Context::standalone();let mut w=Work::new(&ctx,1<<20);
    assert!(frame::install(&mut d,s.clone(),frame::Content::Empty,&[],false,&mut w).is_err());
    s.shape=frame::Shape::Rect;
    assert!(frame::install(&mut d,s,frame::Content::Empty,&[],false,&mut Work::new(&ctx,512)).is_err());
    assert_eq!(d.active,orig);assert!(d.active_layer().mask.is_none());assert!(d.assets.is_empty());
}
