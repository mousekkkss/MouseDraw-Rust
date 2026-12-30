use super::*;

fn png(w:u32,h:u32,pixels:&[u8])->Vec<u8>{
    let mut bytes=Vec::new();
    let mut encoder=png::Encoder::new(&mut bytes,w,h);
    encoder.set_color(png::ColorType::Rgba);
    encoder.set_depth(png::BitDepth::Sixteen);
    let mut png=encoder.write_header().unwrap();
    png.write_image_data(pixels).unwrap();
    png.finish().unwrap();
    bytes
}
fn archive(parts:&[(&str,&[u8])],method:zip::CompressionMethod)->Vec<u8>{
    let mut out=ZipWriter::new(Cursor::new(Vec::new()));
    start(&mut out,"mimetype").unwrap();
    out.write_all(MIME).unwrap();
    for &(name,part) in parts{
        out.start_file(name,SimpleFileOptions::default().compression_method(method)).unwrap();
        out.write_all(part).unwrap();
    }
    out.finish().unwrap().into_inner()
}
fn plain(w:u32,h:u32,image:&[u8],method:zip::CompressionMethod)->Vec<u8>{
    let xml=format!(r#"<image w="{w}" h="{h}"><stack><layer name="Ink" src="data/ink.png"/></stack></image>"#);
    archive(&[("stack.xml",xml.as_bytes()),("data/ink.png",image)],method)
}

#[test]
fn high_entropy_16_bit_rows_open_without_a_second_full_image_buffer(){
    let ctx=Context::standalone();
    let mut s=45739u32;
    let mut values=vec![0u8;4<<20];
    for part in values.chunks_exact_mut(4){
        s^=s<<13;s^=s>>17;s^=s<<5;
        part.copy_from_slice(&s.to_le_bytes());
    }
    values[..8].copy_from_slice(&[0x31,0x62,0,1,0,2,0,0]);
    let bytes=png(1024,512,&values);
    assert!(bytes.len()>3900<<10);
    let packed=plain(1024,512,&bytes,zip::CompressionMethod::Stored);
    let doc=from_bytes(&packed,8<<20,&ctx).unwrap().doc;
    assert_eq!(doc.depth,Depth::Sixteen);
    assert_eq!(doc.active_layer().pixels.pixel(0,0),[0x3162,1,2,0]);
    for y in 0..512{
        for x in [0,127,128,130,511,1023]{
            let off=(y*1024+x)as usize*8;
            let expected=std::array::from_fn(|i|u16::from_be_bytes([values[off+2*i],values[off+2*i+1]]));
            assert_eq!(doc.active_layer().pixels.pixel(x,y),expected);
        }
    }
    assert_eq!(from_bytes(&packed,4<<20,&ctx).err().as_deref(),Some(LIMIT));
}

#[test]
fn insufficient_memory_never_publishes_an_empty_preview_in_place_of_a_hidden_original(){
    let ctx=Context::standalone();
    let mut d=Document::new(1024,512,Depth::Sixteen).unwrap();
    d.paper=None;
    let layer=d.active_mut();
    layer.mask=Some(Tiles::default());layer.mask_default=0;layer.mask_enabled=true;
    for y in (0..512).step_by(128){
        for x in (0..1024).step_by(128){
            layer.pixels.row_mut(x,y,1024)[0]=[0,0,0,32157];
        }
    }
    let mut target=Cursor::new(Vec::new());
    write_ora(&mut target,&d,16<<20,&ctx).unwrap();
    let bytes=target.into_inner();
    assert_eq!(from_bytes(&bytes,4<<20,&ctx).err().as_deref(),Some(LIMIT));
    let out=from_bytes(&bytes,16<<20,&ctx).unwrap();
    assert_eq!(out.doc.active_layer().pixels.pixel(896,384),[0,0,0,32157]);
    assert_eq!(out.doc.active_layer().mask_weight(896,384),0);
}

#[test]
fn a_valid_png_still_requires_the_zip_checksum_and_its_declared_size(){
    let ctx=Context::standalone();
    let data=png(1,1,&[0,1,0,2,0,3,0,4]);
    for method in [zip::CompressionMethod::Stored,zip::CompressionMethod::Deflated]{
        let source=plain(1,1,&data,method);
        let d=from_bytes(&source,4<<20,&ctx).unwrap().doc;
        assert_eq!(d.active_layer().pixels.pixel(0,0),[1,2,3,4]);
        let entry=source.windows(4).rposition(|v|v==b"PK\x01\x02").unwrap();
        for offset in [16,24]{
            let mut bad=source.clone();
            bad[entry+offset]^=1;
            assert!(from_bytes(&bad,4<<20,&ctx).is_err());
        }
        let end=source.len()-22;
        for offset in [4,8,10,12,16,20]{
            let mut bad=source.clone();
            bad[end+offset]^=1;
            assert!(directory::check(&mut Cursor::new(&bad),4<<20,&ctx).is_err());
        }
    }
}

#[test]
fn missing_bindings_cannot_restore_unmasked_colour_over_a_modified_standard_image(){
    let ctx=Context::standalone();
    let image=png(1,1,&[0;8]);
    let source=png(1,1,&[255;8]);
    let mask=png(1,1,&[255;8]);
    for missing in ["visible","source"]{
        let check=if missing=="visible"{digest(&source)}else{digest(&image)};
        let field=if missing=="visible"{"source"}else{"visible"};
        let xml=format!(r#"<image w="1" h="1" xmlns:md="{NS}"><stack><layer src="data/view.png"
            md:source="data/original.png" md:{field}-hash="{check}"
            md:mask="data/mask.png" md:mask-hash="{}"/></stack></image>"#,digest(&mask));
        let bytes=archive(&[("stack.xml",xml.as_bytes()),("data/view.png",&image),
            ("data/original.png",&source),("data/mask.png",&mask)],zip::CompressionMethod::Deflated);
        let out=from_bytes(&bytes,8<<20,&ctx).unwrap();
        assert!(!out.warnings.is_empty());
        assert_eq!(out.doc.assets[ORIGINAL_KEY].as_ref(),bytes.as_slice());
        assert_eq!(out.doc.active_layer().pixels.pixel(0,0),[0;4]);
    }
}
