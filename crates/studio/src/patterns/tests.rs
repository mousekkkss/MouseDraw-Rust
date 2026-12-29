use super::*;

const BUDGET:usize=64<<20;
const INK:Color=[4097,65529,32807,50129];
const HIDDEN:Color=[1234,17,422,0];
fn paper(w:u32,h:u32)->Document{
    let mut doc=Document::new(w,h,canvas::Depth::Sixteen).unwrap();
    doc.paper=None;doc
}
fn sample()->Pattern{
    let mut pixels=Tiles::default();
    pixels.row_mut(0,0,3).copy_from_slice(&[INK,HIDDEN,[13,57,99,65535]]);
    Pattern{width:3,height:1,pixels,name:"合成纹样".into()}
}
fn capture(doc:&Document,def:Definition)->Result<Pattern,String>{
    capture::extract(doc,def,"样本".into(),u32::MAX,BUDGET,&Worker::standalone())
}

#[test]
fn procedural_presets_are_shared_and_immutable(){
    let originals=builtins();
    assert!(Arc::ptr_eq(&originals,&builtins()));
    assert_eq!(originals.len(),15);
    for (p,(name,_,w,h))in originals.iter().zip(stock::NAMES){
        assert_eq!(p.name,name);assert_eq!([p.width,p.height],[w,h]);
        assert!(p.pixels.iter().any(|(_,page)|page.pixels().iter().any(|p|p[3]!=0)));
        assert_eq!(capture::icon(p).size,[80,80]);
    }
    let before=originals[0].pixels.pixel(0,0);
    let mut copy=originals[0].clone();copy.pixels.row_mut(0,0,64)[0]=INK;
    assert_eq!(builtins()[0].pixels.pixel(0,0),before);
}

#[test]
fn wrapped_carve_crosses_partial_source_and_destination_pages(){
    let w=2*EDGE+17;let h=EDGE+4;
    let mut doc=paper(w,h);
    let mut def=Definition::new([w,h],None);
    def.visible=false;
    def.bounds([EDGE-3,EDGE-2,EDGE+11,5],[w,h]);def.offset=[-5,3];
    for y in 0..5{for x in 0..EDGE+11{
        doc.active_mut().pixels.row_mut(x+EDGE-3,y+EDGE-2,w)[0]=[x as u16,19,y as u16,65531];
    }}
    let out=capture(&doc,def).unwrap();
    assert_eq!([out.width,out.height],def.size());
    for y in 0..5{for x in 0..out.width{
        let expected=[x as u16,19,y as u16,65531];
        assert_eq!(out.pixels.pixel((x+out.width-5)%out.width,(y+3)%5),expected);
    }}
    assert_eq!(doc.active_layer().pixels.pixel(EDGE-3,EDGE-2),[0,19,0,65531]);
}

#[test]
fn selected_bounds_and_feather_keep_straight_rgb_and_low_bits(){
    let mut doc=paper(7,4);
    doc.active_mut().pixels.row_mut(2,1,7)[..3].copy_from_slice(&[INK,INK,INK]);
    let mut mask=canvas::Selection::new(doc.dimensions(),0);
    mask.row_mut(2,1)[..3].copy_from_slice(&[1027,0,65535]);
    doc.selection=Some(mask);
    let range=capture::selected(&doc);
    assert_eq!(range,Some([2,1,3,1]));
    let mut def=Definition::new(doc.dimensions(),range);def.visible=false;
    let pattern=capture(&doc,def).unwrap();
    assert_eq!(pattern.pixels.pixel(0,0),[INK[0],INK[1],INK[2],canvas::mul(INK[3],1027)]);
    assert_eq!(pattern.pixels.pixel(1,0),[INK[0],INK[1],INK[2],0]);
    assert_eq!(pattern.pixels.pixel(2,0),INK);
    def.selection=false;
    assert_eq!(capture(&doc,def).unwrap().pixels.pixel(1,0),INK);
}

#[test]
fn visible_composite_excludes_paper_and_rejects_blank_source(){
    let mut doc=paper(12,9);let def=Definition::new(doc.dimensions(),None);
    doc.active_mut().pixels.row_mut(3,2,12)[0]=INK;
    let tile=capture(&doc,def).unwrap();
    assert_eq!(tile.pixels.pixel(3,2),INK);
    assert_eq!(tile.pixels.pixel(0,0),canvas::CLEAR);
    doc.active_mut().visible=false;
    assert!(capture(&doc,def).is_err());
    assert!(capture::extract(&doc,def,"预览".into(),512,512,&Worker::standalone()).is_err());
}

#[test]
fn seam_blend_respects_premultiplication_and_corner_symmetry(){
    let mut doc=paper(7,5);
    let mut def=Definition::new(doc.dimensions(),None);def.visible=false;def.edge=1;
    for y in 0..5{for x in 0..7{
        doc.active_mut().pixels.row_mut(x,y,7)[0]=if x==6{HIDDEN}else{INK};
    }}
    let out=capture(&doc,def).unwrap();
    for y in 0..5{
        let p=out.pixels.pixel(0,y);
        assert_eq!(p,out.pixels.pixel(6,y));assert_eq!(p,[INK[0],INK[1],INK[2],25065]);
    }
    assert_eq!(out.pixels.pixel(1,2),INK);
    assert_eq!(doc.active_layer().pixels.pixel(6,1),HIDDEN);
}

#[test]
fn library_round_trip_and_stale_checkpoint_rejection(){
    let work=Worker::standalone();
    let dir=tempfile::tempdir().unwrap();
    let mut book=Store::default();
    let id=book.add(vec![sample(),sample()],"分组").unwrap();
    book.index.favorites.extend([1,id]);book.index.selected=id;book.index.list=true;
    let (mut active,_)=book.save(dir.path(),BUDGET,false,&work).unwrap();
    let stale=active.clone();
    active.rename(id,"新名字").unwrap();
    active.change_group("分组",Some("新分组")).unwrap();
    active.order(id,id+1,true).unwrap();
    let (mut current,_)=active.save(dir.path(),BUDGET,false,&work).unwrap();
    assert!(stale.save(dir.path(),BUDGET,false,&work).is_err());
    let check=Store::load(dir.path(),BUDGET,&work).unwrap();
    assert_eq!(check.index.rows[1].id,id);
    assert_eq!(check.index.rows[1].folder,"新分组");assert!(check.index.list);
    let p=check.get(id).unwrap();
    assert_eq!(p.name,"新名字");
    assert_eq!(p.pixels.pixel(0,0),INK);assert_eq!(p.pixels.pixel(1,0),HIDDEN);
    current.delete(&BTreeSet::from([id]));
    current.change_group("新分组",None).unwrap();
    current.save(dir.path(),BUDGET,true,&work).unwrap();
    let check=Store::load(dir.path(),BUDGET,&work).unwrap();
    assert_eq!(check.index.selected,1);assert_eq!(check.index.favorites,BTreeSet::from([1]));
    assert_eq!(check.tiles.len(),1);assert!(check.get(id).is_none());
    assert_eq!(check.index.rows[0].folder,HOME);
}

#[test]
fn invalid_library_and_group_changes_preserve_existing_entries(){
    let work=Worker::standalone();let dir=tempfile::tempdir().unwrap();
    let mut book=Store::default();let id=book.add(vec![sample()],"一组").unwrap();
    book.group("二组").unwrap();assert!(book.change_group("一组",Some("二组")).is_err());
    assert!(book.change_group(HOME,None).is_err());
    assert!(book.rename(id,"  ").is_err());
    let (mut stable,_)=book.save(dir.path(),BUDGET,false,&work).unwrap();
    stable.index.rows[0].width=0;
    assert!(stable.save(dir.path(),BUDGET,false,&work).is_err());
    assert_eq!(Store::load(dir.path(),BUDGET,&work).unwrap().get(id).unwrap().width,3);
    assert!(store::valid([16_384,16_384]).is_err());
    assert!(store::valid([4096,4096]).is_ok());
}

#[test]
fn photoshop_pack_round_trip_preserves_hidden_values_and_multiple_patterns(){
    let work=Worker::standalone();let dir=tempfile::tempdir().unwrap();
    let path=dir.path().join("合成纹样.pat");let samples=[sample(),sample()];
    files::save(path.clone(),Format::Photoshop,&samples,BUDGET,&work).unwrap();
    assert!(files::save(path.clone(),Format::Photoshop,&samples,BUDGET,&work).is_err());
    let pack=files::load(vec![path],BUDGET,&work).unwrap();
    assert_eq!(pack.folder,"合成纹样");assert_eq!(pack.entries.len(),2);
    for p in &pack.entries{assert_eq!(p.pixels.pixel(0,0),INK);assert_eq!(p.pixels.pixel(1,0),HIDDEN);}
}

#[test]
fn gimp_pat_uses_eight_bit_rgba_and_rejects_truncated_payloads(){
    let work=Worker::standalone();let mut raw=Vec::new();
    files::write_gimp(&mut raw,&sample(),&work).unwrap();
    let p=files::parse(&raw,"测试".into(),BUDGET,&work).unwrap().entries.remove(0);
    assert_eq!(p.pixels.pixel(0,0),canvas::rgba16(canvas::rgba8(INK)));
    assert_eq!(p.pixels.pixel(1,0),canvas::rgba16(canvas::rgba8(HIDDEN)));
    raw.pop();
    assert!(files::parse(&raw,"测试".into(),BUDGET,&work).is_err());
    assert!(files::parse(b"8BPT","测试".into(),BUDGET,&work).is_err());
}

#[test]
fn png_export_uses_a_single_sixteen_bit_tile(){
    let work=Worker::standalone();let dir=tempfile::tempdir().unwrap();
    let path=dir.path().join("单图.png");
    assert!(files::save(path.clone(),Format::Png,&[sample(),sample()],BUDGET,&work).is_err());
    files::save(path.clone(),Format::Png,&[sample()],BUDGET,&work).unwrap();
    let p=files::load(vec![path],BUDGET,&work).unwrap().entries.remove(0);
    assert_eq!(p.pixels.pixel(0,0),INK);
    assert_eq!(p.pixels.pixel(2,0),[13,57,99,65535]);
}
#[test]
fn thumbnail_interpolation_preserves_red_without_a_hidden_green_fringe(){
    let mut p=sample();
    p.pixels.row_mut(0,0,3).copy_from_slice(&[[65535,0,0,65535],[0,65535,0,0],[65535,0,0,65535]]);
    let img=capture::icon(&p);
    assert!(img.pixels.iter().any(|p|p.a()>0&&p.a()<255));
    assert!(img.pixels.iter().all(|p|p.g()==0&&p.b()==0&&(p.a()==0||p.r()>0)));
}
