use super::*;
const CAP:usize=32<<20;
#[test]
fn image_import_preserves_full_precision_and_hidden_chroma(){
    let mut png=vec![];
    {
        let mut enc=png::Encoder::new(&mut png,2,1);
        enc.set_depth(png::BitDepth::Sixteen);
        enc.set_color(png::ColorType::Rgba);
        let mut write=enc.write_header().unwrap();
        write.write_image_data(&[0,1,0,2,0,3,0,0,0,7,0,9,0,13,254,24]).unwrap();
    }
    let ctx=Context::standalone();
    let d=from_bytes(&png,CAP,&ctx).unwrap().doc;
    assert_eq!(d.depth,Depth::Sixteen);
    assert_eq!(d.active,2);
    assert_eq!(d.assets[ORIGINAL_KEY].as_ref(),png.as_slice());
    let flat=flatten(&d,true,CAP,&ctx).unwrap();
    assert_eq!(flat.pixel(0,0),[1,2,3,0]);
    assert_eq!(flat.pixel(1,0),[7,9,13,65048]);
    assert!(from_bytes(&png,2048,&ctx).is_err());
}
#[test]
fn nested_ora_preserves_rgba16_and_live_mask(){
    let mut d=Document::new(136,4,Depth::Sixteen).unwrap();
    let mut g=Layer::empty(9,"文件夹");
    g.group=true;g.passthrough=true;g.expanded=false;
    let l=d.active_mut();
    l.name="A&B \"雾\"".into();
    l.pixels.row_mut(131,3,136)[0]=[117,2929,31000,55999];
    l.parent=Some(9);
    l.mask=Some(Tiles::default());
    l.mask.as_mut().unwrap().row_mut(131,3,136)[0][3]=4191;
    l.mask_density=321;
    d.layers.push(g);
    let ctx=Context::standalone();
    let mut file=Cursor::new(vec![]);
    write_ora(&mut file,&d,CAP,&ctx).unwrap();
    let k=from_bytes(file.get_ref(),CAP,&ctx).unwrap().doc;
    assert_eq!(k.dpi,d.dpi);
    assert_eq!(k.paper,d.paper);
    assert_eq!(k.depth,d.depth);
    assert_eq!(k.layers.len(),2);
    assert_eq!(k.active_layer().parent,Some(k.layers[1].id));
    assert_eq!(k.active_layer().name,d.active_layer().name);
    assert_eq!(k.active_layer().pixels.pixel(131,3),[117,2929,31000,55999]);
    assert_eq!(k.active_layer().mask.as_ref().unwrap().pixel(131,3)[3],4191);
    assert_eq!(k.active_layer().mask_density,321);
    assert!(k.layers[1].group&&!k.layers[1].expanded&&k.layers[1].passthrough);
    assert_eq!(mousedraw_canvas::sample(&k,131,3,true),mousedraw_canvas::sample(&d,131,3,true));
}
#[test]
fn svg_stays_self_contained_and_external_content_never_opens(){
    let ctx=Context::standalone();
    let svg=br##"<svg xmlns="http://www.w3.org/2000/svg" width="5" height="8"><path fill="#f00" d="M0 0H5V8H0Z"/></svg>"##;
    let d=from_bytes(svg,CAP,&ctx).unwrap().doc;
    assert_eq!(d.layers[0].pixels.pixel(1,1),[65535,0,0,65535]);
    let mut out=vec![];
    write_svg(&mut out,&d,CAP,&ctx).unwrap();
    assert_eq!(out,svg);
    for tag in ["<image href='file:///test'/>","<script/>","<use href='../reference.svg'/>","<foreignObject/>"]{
        let bad=format!("<svg width='2' height='2'>{tag}</svg>");
        assert!(from_bytes(bad.as_bytes(),CAP,&ctx).is_err());
    }
}
#[test]
fn zero_pixels_in_large_blank_documents_need_no_tile_copy(){
    let mut d=Document::new(16384,16384,Depth::Sixteen).unwrap();
    d.paper=None;
    let ctx=Context::standalone();
    assert!(flatten(&d,false,0,&ctx).unwrap().is_empty());
    d.paper=Some([65535;4]);
    assert!(flatten(&d,true,1,&ctx).is_err());
}

fn mask_doc(depth:Depth)->Document{
    use mousedraw_paths::{Curve,Mask,Paths,Point,Work,set_mask};
    let mut d=Document::new(260,16,depth).unwrap();
    d.paper=None;
    let l=d.active_mut();
    for x in [2,128,130,258]{
        l.pixels.row_mut(x,6,260)[0]=[771,514,1028,65535];
    }
    let border=Curve::polyline("frame",[Point::new(3.,2.),Point::new(230.,2.),
        Point::new(230.,14.),Point::new(3.,14.)],true);
    let mut mask=Mask::new(Paths::single(border));
    mask.linked=false;
    set_mask(&mut d,1,Some(&mask),Work::new(&Context::standalone(),CAP)).unwrap();
    d
}
fn saved_ora(d:&Document)->Vec<u8>{
    let mut target=Cursor::new(vec![]);
    write_ora(&mut target,d,CAP,&Context::standalone()).unwrap();
    target.into_inner()
}
fn alter_ora(bytes:&[u8],mut change:impl FnMut(&str,&mut Vec<u8>))->Vec<u8>{
    use zip::{ZipArchive,ZipWriter,write::SimpleFileOptions};
    let mut zip=ZipArchive::new(Cursor::new(bytes)).unwrap();
    let mut out=ZipWriter::new(Cursor::new(vec![]));
    for i in 0..zip.len(){
        let mut f=zip.by_index(i).unwrap();
        let mut raw=vec![];
        f.read_to_end(&mut raw).unwrap();
        change(f.name(),&mut raw);
        out.start_file(f.name(),SimpleFileOptions::default().compression_method(zip::CompressionMethod::Stored)).unwrap();
        out.write_all(&raw).unwrap();
    }
    out.finish().unwrap().into_inner()
}
#[test]
fn masked_single_layer_never_exposes_hidden_colors_in_placement_or_merged_read(){
    let ctx=Context::standalone();
    let d=mask_doc(Depth::Sixteen);
    assert!(direct(&d,false).is_none());
    let flattened=flatten(&d,false,CAP,&ctx).unwrap();
    assert_eq!(flattened.pixel(2,6)[3],0);
    assert_eq!(flattened.pixel(130,6),[771,514,1028,65535]);
    let bytes=saved_ora(&d);
    let merged=decode(&mut Cursor::new(&bytes),*b"PK\x03\x04\0\0\0\0",Mode::Merged,CAP,&ctx).unwrap().doc;
    assert_eq!(merged.layers.len(),1);
    assert_eq!(merged.active_layer().pixels.pixel(2,6)[3],0);
    assert_eq!(merged.active_layer().pixels.pixel(130,6),[771,514,1028,65535]);
    let mut hidden=d;
    let mut group=Layer::empty(2,"hidden");
    group.group=true;group.visible=false;
    hidden.layers.push(group);
    hidden.active_mut().parent=Some(2);
    hidden.active_mut().metadata.clear();hidden.planes.clear();
    assert!(direct(&hidden,false).is_none());
    assert_eq!(flatten(&hidden,false,CAP,&ctx).unwrap().pixel(130,6)[3],0);
}
#[test]
fn ora_preserves_black_mask_pages_vector_controls_and_editable_text(){
    use mousedraw_typography as text;
    let ctx=Context::standalone();
    let mut d=mask_doc(Depth::Eight);
    let t=text::Spec{value:"Sample 16".into(),x:4.,y:12.,..Default::default()};
    d.active_mut().metadata.insert(text::TEXT.into(),serde_json::to_string(&t).unwrap().into());
    let l=d.active_mut();
    l.mask_default=65535;
    l.mask_density=31007;
    l.mask_linked=false;
    let mut raw=Tiles::default();
    raw.row_mut(0,0,260)[0]=[0;4];
    raw.row_mut_with(130,6,260,[0,0,0,65535])[0][3]=1792;
    l.mask=Some(raw);
    let bytes=saved_ora(&d);
    let result=from_bytes(&bytes,CAP,&ctx).unwrap();
    assert!(result.warnings.is_empty(),"{:?}",result.warnings);
    let out=&result.doc;
    let l=out.active_layer();
    assert_eq!(out.depth,Depth::Eight);
    assert_eq!(text::read(l).unwrap(),t);
    assert_eq!(mousedraw_paths::layer_mask(l).unwrap(),mousedraw_paths::layer_mask(d.active_layer()).unwrap());
    assert_eq!(l.mask_density,31007);
    assert_eq!(l.mask.as_ref().unwrap().pixel(130,6)[3],1792);
    for x in [0,2,128,130,258]{
        assert_eq!(l.mask_weight(x,6),d.active_layer().mask_weight(x,6));
        assert_eq!(mousedraw_canvas::sample(out,x,6,false),mousedraw_canvas::sample(&d,x,6,false));
    }
}
#[test]
fn ora_modified_standard_or_damaged_optional_record_falls_back_to_visible_png(){
    let ctx=Context::standalone();
    let d=mask_doc(Depth::Sixteen);
    let bytes=saved_ora(&d);
    for bad in ["data/1-raw.png","data/1-vector.json"]{
        let file=alter_ora(&bytes,|name,data|if name==bad{data.clear();data.push(1);});
        let out=from_bytes(&file,CAP,&ctx).unwrap();
        assert!(!out.warnings.is_empty());
        assert_eq!(out.doc.assets[ORIGINAL_KEY].as_ref(),file.as_slice());
        assert_eq!(out.doc.active_layer().pixels.pixel(2,6)[3],0);
        assert_eq!(out.doc.active_layer().pixels.pixel(128,6)[3],65535);
        assert!(mousedraw_paths::layer_mask(out.doc.active_layer()).unwrap().is_none());
    }
    let file=alter_ora(&bytes,|name,data|if name=="data/1.png"{
        data.clear();
        let mut png=png::Encoder::new(data,260,16);
        png.set_color(png::ColorType::Rgba);
        png.set_depth(png::BitDepth::Eight);
        png.write_header().unwrap().write_image_data(&[21,7,18,255].repeat(260*16)).unwrap();
    });
    let out=from_bytes(&file,CAP,&ctx).unwrap();
    assert!(!out.warnings.is_empty());
    assert_eq!(out.doc.active_layer().pixels.pixel(2,6),[5397,1799,4626,65535]);
}
