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
