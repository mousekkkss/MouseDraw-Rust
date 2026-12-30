use super::*;
const CAP:usize=32<<20;
const HIDDEN:Color=[7031,411,539,0];
const PAINT:Color=[291,1522,33001,41037];

fn png_bytes(size:Coord,points:&[(u32,u32,Color)])->Vec<u8>{
    let mut bytes=vec![];
    let [w,h]=size;
    let mut pixels=vec![0;w as usize*h as usize*8];
    for &(x,y,rgba) in points{
        let at=((y*w+x)*8)as usize;
        for (data,value) in pixels[at..at+8].chunks_exact_mut(2).zip(rgba){
            data.copy_from_slice(&value.to_be_bytes());
        }
    }
    let mut encoder=png::Encoder::new(&mut bytes,w,h);
    encoder.set_color(png::ColorType::Rgba);
    encoder.set_depth(png::BitDepth::Sixteen);
    let mut writer=encoder.write_header().unwrap();
    writer.write_image_data(&pixels).unwrap();
    writer.finish().unwrap();
    bytes
}

fn zip(parts:&[(&str,&[u8])])->Vec<u8>{
    let mut zip=ZipWriter::new(Cursor::new(vec![]));
    for &(name,raw) in parts{
        start(&mut zip,name).unwrap();
        zip.write_all(raw).unwrap();
    }
    zip.finish().unwrap().into_inner()
}

fn offset(x:i32)->Vec<u8>{
    let tree=format!(r#"<image w="2" h="1"><stack><stack x="{x}" y="-1"><layer name="Edge" x="1" y="0" src="data/l.png"/></stack></stack></image>"#);
    let data=png_bytes([131,3],&[(0,0,HIDDEN),(0,1,PAINT),(1,1,HIDDEN),(2,1,PAINT),(130,1,HIDDEN),(3,2,PAINT)]);
    zip(&[("mimetype",MIME),("stack.xml",tree.as_bytes()),("data/l.png",&data)])
}

fn samples(d:&Document,role:&str)->BTreeMap<[i32;2],Color>{
    let layer=d.active_layer();
    let field=&layer.metadata[&format!("{EDGE_PREFIX}{role}")];
    let id:String=serde_json::from_str(field).unwrap();
    let bytes=&d.assets[&format!("{EDGE_PREFIX}{id}")];
    assert_eq!(&digest(bytes),&id);
    let mut out=BTreeMap::new();
    strips::visit(bytes,d.dimensions(),|span|{
        for i in 0..span.width(){
            let value=span.color(i).unwrap();
            if value!=[0;4]{assert!(out.insert([span.x+i as i32,span.y],value).is_none());}
        }
        Ok(())
    }).unwrap();
    out
}

#[test]
fn a_nested_negative_png_retains_all_four_sides_only_once_and_without_an_extra_original(){
    let ctx=Context::standalone();
    let data=offset(-2);
    let imported=from_bytes(&data,CAP,&ctx).unwrap();
    assert!(imported.warnings.is_empty());
    let d=imported.doc;
    assert_eq!(d.depth,Depth::Sixteen);
    assert_eq!(d.active_layer().pixels.pixel(0,0),HIDDEN);
    assert_eq!(d.active_layer().pixels.pixel(1,0),PAINT);
    assert_eq!(d.assets.len(),1);
    assert_eq!(samples(&d,"pixels"),BTreeMap::from([
        ([-1,-1],HIDDEN),([-1,0],PAINT),([129,0],HIDDEN),([2,1],PAINT),
    ]));
    assert!(from_bytes(&data,256<<10,&ctx).is_err());
    assert!(from_bytes(&offset(i32::MAX),CAP,&ctx).is_err());
}

#[test]
fn a_distant_external_layer_uses_only_its_nonempty_spans(){
    let ctx=Context::standalone();
    let d=from_bytes(&offset(1_000_000),CAP,&ctx).unwrap().doc;
    assert!(d.active_layer().pixels.is_empty());
    let outside=samples(&d,"pixels");
    assert_eq!(outside.len(),6);
    assert_eq!(outside[&[1_000_001,-1]],HIDDEN);
    assert_eq!(outside[&[1_000_003,0]],PAINT);
    assert!(d.assets.values().next().unwrap().len()<4096);
}

fn save(d:&Document)->(Vec<u8>,Vec<String>){
    let mut out=Cursor::new(Vec::new());
    let warnings=write_ora(&mut out,d,CAP,&Context::standalone()).unwrap();
    (out.into_inner(),warnings)
}
fn view(file:&[u8])->BTreeMap<String,Vec<u8>>{
    let mut zip=ZipArchive::new(Cursor::new(file)).unwrap();
    let mut files=BTreeMap::new();
    for i in 0..zip.len(){
        let mut entry=zip.by_index(i).unwrap();
        let mut raw=vec![];
        entry.read_to_end(&mut raw).unwrap();
        files.insert(entry.name().to_string(),raw);
    }
    files
}
fn edit(file:&[u8],name:&str,change:impl FnOnce(&mut Vec<u8>))->Vec<u8>{
    let mut files=view(file);
    change(files.get_mut(name).unwrap());
    let refs=files.iter().map(|(k,v)|(k.as_str(),v.as_slice())).collect::<Vec<_>>();
    zip(&refs)
}

#[test]
fn a_nearby_layer_or_a_completely_detached_one_uses_only_standard_png_coordinates(){
    let ctx=Context::standalone();
    for x in [-2,1_000_000]{
        let src=from_bytes(&offset(x),CAP,&ctx).unwrap().doc;
        let (encoded,notes)=save(&src);
        assert!(notes.is_empty(),"{notes:?}");
        let members=view(&encoded);
        assert!(!members.keys().any(|k|k.ends_with(".mce")));
        let xml=std::str::from_utf8(&members["stack.xml"]).unwrap();
        let tree=roxmltree::Document::parse(xml).unwrap();
        let row=tree.descendants().find(|n|n.has_tag_name("layer")).unwrap();
        assert_eq!(row.attribute("x").unwrap().parse::<i32>().unwrap(),x+1);
        assert_eq!(row.attribute("y"),Some("-1"));
        let png=&members[row.attribute("src").unwrap()];
        assert_eq!(&png[16..24],[0,0,0,131,0,0,0,3]);
        let restored=from_bytes(&encoded,CAP,&ctx).unwrap();
        assert!(restored.warnings.is_empty(),"{:?}",restored.warnings);
        assert_eq!(samples(&restored.doc,"pixels"),samples(&src,"pixels"));
        for x in 0..2{
            assert_eq!(src.active_layer().pixels.pixel(x,0),restored.doc.active_layer().pixels.pixel(x,0));
        }
    }
}

#[test]
fn a_wide_gap_keeps_a_small_standard_image_and_rejects_an_external_replacement(){
    let ctx=Context::standalone();
    let mut d=from_bytes(&offset(1_000_000),CAP,&ctx).unwrap().doc;
    d.active_mut().pixels.row_mut(0,0,2)[0]=PAINT;
    let (file,notes)=save(&d);
    assert!(!notes.is_empty());
    assert!(file.len()<32<<10);
    let files=view(&file);
    assert!(files.contains_key("data/2-outer-pixels.mce"));
    assert_eq!(&files["data/2.png"][16..24],[0,0,0,2,0,0,0,1]);
    let loaded=from_bytes(&file,CAP,&ctx).unwrap();
    assert!(loaded.warnings.is_empty(),"{:?}",loaded.warnings);
    assert_eq!(samples(&loaded.doc,"pixels"),samples(&d,"pixels"));
    assert_eq!(loaded.doc.active_layer().pixels.pixel(0,0),PAINT);
    let revised=edit(&file,"data/2.png",|pixels|*pixels=png_bytes([2,1],&[(0,0,HIDDEN)]));
    let fallback=from_bytes(&revised,CAP,&ctx).unwrap();
    assert!(!fallback.warnings.is_empty());
    assert_eq!(fallback.doc.active_layer().pixels.pixel(0,0),HIDDEN);
    assert!(!fallback.doc.assets.keys().any(|n|n.starts_with(EDGE_PREFIX)));
}

#[test]
fn a_mask_and_its_exterior_are_accepted_together_or_fall_back_to_the_safe_visible_layer(){
    let ctx=Context::standalone();
    let mut d=from_bytes(&offset(-2),CAP,&ctx).unwrap().doc;
    let mut mask=Vec::new();
    strips::append(&mut mask,[2,1],-1,0,&[[0,0,0,12345]]).unwrap();
    let id=digest(&mask);
    d.assets.insert(format!("{EDGE_PREFIX}{id}"),mask.into());
    let active=d.active_mut();
    active.mask=Some(Tiles::default());active.mask_default=0;
    active.metadata.insert(format!("{EDGE_PREFIX}mask"),format!("\"{id}\"").into());
    let (file,notes)=save(&d);
    assert!(!notes.is_empty());
    let restored=from_bytes(&file,CAP,&ctx).unwrap();
    assert!(restored.warnings.is_empty(),"{:?}",restored.warnings);
    assert_eq!(restored.doc.active_layer().pixels.pixel(1,0),PAINT);
    assert_eq!(restored.doc.active_layer().mask_weight(1,0),0);
    for role in ["mask","pixels"]{assert_eq!(samples(&restored.doc,role),samples(&d,role));}
    for key in ["data/2-outer-mask.mce","data/2-outer-pixels.mce","data/2-mask.png","data/2-raw.png"]{
        let damaged=edit(&file,key,|block|*block.last_mut().unwrap()^=37);
        let fallback=from_bytes(&damaged,CAP,&ctx).unwrap();
        assert!(!fallback.warnings.is_empty());
        assert_eq!(fallback.doc.assets[ORIGINAL_KEY].as_ref(),damaged.as_slice());
        assert!(!fallback.doc.assets.keys().any(|n|n.starts_with(EDGE_PREFIX)));
        assert!(fallback.doc.active_layer().mask.is_none());
        assert_eq!(fallback.doc.active_layer().pixels.pixel(1,0)[3],0);
    }
}
