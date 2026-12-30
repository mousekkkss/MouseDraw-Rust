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
