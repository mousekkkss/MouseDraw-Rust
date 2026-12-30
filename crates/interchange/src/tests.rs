use super::*;
const CAP:usize=32<<20;

#[test]
fn native_import_restores_missing_vector_coverage_before_any_flatten_or_paste(){
    use mousedraw_canvas::vector_mask;
    use mousedraw_paths::{Kind,Mask,Paths,Point,Primitive,Work};
    let ctx=Context::standalone();
    let mut d=Document::new(40,28,Depth::Sixteen).unwrap();
    d.paper=None;
    let inside=[1,129,523,65_535];
    let outside=[65_535,123,2587,65_535];
    d.active_mut().pixels.row_mut(17,12,40)[0]=inside;
    d.active_mut().pixels.row_mut(4,9,40)[0]=outside;
    let path=Primitive::new(Kind::Rect,Point::new(10.,3.),Point::new(30.,24.)).build("clip").unwrap();
    let mask=Mask::new(Paths::single(path));
    mousedraw_paths::set_mask(&mut d,1,Some(&mask),Work::new(&ctx,CAP)).unwrap();
    // A previously placed MDS 1 copy can contain the editable path but
    // lack both the native cache and its default coverage.
    vector_mask::set(&mut d,1,None).unwrap();
    let bytes=mousedraw_mds::encode_embedded(&d,CAP,&ctx).unwrap();
    let mut loaded=from_bytes(&bytes,CAP,&ctx).unwrap().doc;
    assert_eq!(loaded.active_layer().pixels.pixel(4,9),outside);
    assert!(direct(&loaded,false).is_none());
    let flat=flatten(&loaded,false,CAP,&ctx).unwrap();
    assert_eq!(flat.pixel(4,9)[3],0);
    assert_eq!(flat.pixel(17,12),inside);
    let cache=loaded.planes[&vector_mask::key(1)].clone();
    guard_native(&mut loaded,CAP,&ctx).unwrap();
    assert!(cache.same(&loaded.planes[&vector_mask::key(1)]));
    let bytes=mousedraw_mds::encode_embedded(&loaded,CAP,&ctx).unwrap();
    let again=from_bytes(&bytes,CAP,&ctx).unwrap().doc;
    assert_eq!(vector_mask::weight(&again,again.active_layer(),4,9),0);
    assert_eq!(again.active_layer().pixels.pixel(4,9),outside);
}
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

#[test]
fn damaged_group_coverage_is_reversible_without_showing_concealed_children(){
    let ctx=Context::standalone();
    let mut d=Document::new(32,8,Depth::Sixteen).unwrap();
    d.paper=None;
    d.active_mut().parent=Some(9);
    let ink=[11,2199,54003,65535];
    d.active_mut().pixels.row_mut(7,1,32)[0]=ink;
    let mut group=Layer::empty(9,"Masked");
    group.group=true;group.passthrough=true;
    group.mask=Some(Tiles::default());
    group.mask_enabled=true;group.mask_default=0;
    d.layers.push(group);
    let bytes=saved_ora(&d);
    let good=from_bytes(&bytes,CAP,&ctx).unwrap().doc;
    assert!(good.layers[1].group&&good.layers[1].visible&&good.layers[1].mask.is_some());
    assert_eq!(mousedraw_canvas::sample(&good,7,1,false)[3],0);
    let broken=alter_ora(&bytes,|name,data|if name=="data/9-mask.png"{data.clear()});
    let imported=from_bytes(&broken,CAP,&ctx).unwrap();
    assert!(imported.warnings.iter().any(|s|s.contains("隐藏该组")));
    let mut restored=imported.doc;
    assert_eq!(restored.assets[ORIGINAL_KEY].as_ref(),broken.as_slice());
    assert!(!restored.layers[1].visible);
    assert!(restored.layers[0].visible);
    assert_eq!(restored.layers[0].pixels.pixel(7,1),ink);
    assert_eq!(mousedraw_canvas::sample(&restored,7,1,false)[3],0);
    restored.layers[1].visible=true;
    assert_eq!(mousedraw_canvas::sample(&restored,7,1,false),ink);
}

#[test]
fn altered_mask_controls_never_restore_hidden_source_over_the_visible_png(){
    let ctx=Context::standalone();
    let mut d=Document::new(5,9,Depth::Sixteen).unwrap();
    d.paper=None;
    let l=d.active_mut();
    l.pixels.row_mut(3,2,5)[0]=[16,39,22222,65535];
    l.mask=Some(Tiles::default());l.mask_default=0;l.mask_enabled=true;l.mask_density=65535;
    let bytes=saved_ora(&d);
    for (key,before,after) in [("disabled","0","1"),("density","65535","0"),
        ("default","0","65535"),("codec","xor16","other")]{
        let changed=alter_ora(&bytes,|name,data|if name=="stack.xml"{
            let original=std::str::from_utf8(data).unwrap();
            let xml=original.replace(&format!("md:mask-{key}=\"{before}\""),&format!("md:mask-{key}=\"{after}\""));
            assert_ne!(xml,original);
            *data=xml.into_bytes();
        });
        let imported=from_bytes(&changed,CAP,&ctx).unwrap();
        assert!(!imported.warnings.is_empty());
        assert_eq!(imported.doc.active_layer().pixels.pixel(3,2)[3],0);
        assert!(imported.doc.active_layer().mask.is_none());
        assert_eq!(imported.doc.assets[ORIGINAL_KEY].as_ref(),changed.as_slice());
    }
    // Existing documents with individual hashes still reopen losslessly.
    let prior=alter_ora(&bytes,|name,data|if name=="stack.xml"{
        let mut xml=std::str::from_utf8(data).unwrap().to_owned();
        let tag=" md:coverage-hash=\"";
        let i=xml.find(tag).unwrap();
        xml.replace_range(i..i+tag.len()+65,"");
        *data=xml.into_bytes();
    });
    let decoded=from_bytes(&prior,CAP,&ctx).unwrap();
    assert!(decoded.warnings.is_empty());
    assert_eq!(decoded.doc.active_layer().pixels.pixel(3,2)[3],65535);
    assert_eq!(decoded.doc.active_layer().mask_weight(3,2),0);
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
fn direct_requires_unstyled_pixels_and_flatten_keeps_neighbour_effects(){
    let ctx=Context::standalone();
    let mut d=Document::new(264,140,Depth::Sixteen).unwrap();
    d.paper=None;
    d.active_mut().pixels.row_mut(127,127,264)[0]=[34,30402,46745,65535];
    assert!(direct(&d,false).is_some());
    d.active_mut().metadata.insert("mds1.row".into(),r##"{"style":{"items":[{"kind":"stroke","size":5,"color":"#bc1980"}]}}"##.into());
    assert!(mousedraw_canvas::style::present(&d));
    assert!(direct(&d,false).is_none());
    let painted=flatten(&d,false,CAP,&ctx).unwrap();
    for [x,y] in [[127,127],[128,127],[127,128],[128,128]]{
        let expected=mousedraw_canvas::sample(&d,x,y,false);
        assert_ne!(expected[3],0);
        assert_eq!(painted.pixel(x,y),expected);
    }
    d.active_mut().fill_opacity=0;
    let edge=flatten(&d,false,CAP,&ctx).unwrap();
    assert!(edge.pixel(128,127)[3]>0);
    assert_eq!(edge.pixel(128,127),mousedraw_canvas::sample(&d,128,127,false));
    assert!(flatten(&d,false,tiles::BYTES,&ctx).is_err());
    d.active_mut().visible=false;
    assert!(flatten(&d,false,CAP,&ctx).unwrap().is_empty());
}
#[test]
fn direct_skips_an_empty_overlay_only_when_its_appearance_is_inactive(){
    let mut d=Document::new(11,7,Depth::Sixteen).unwrap();
    d.paper=None;
    d.active_mut().pixels.row_mut(5,3,11)[0]=[1111,2222,3333,65535];
    let mut top=Layer::empty(2,"Effect");
    top.metadata.insert("mds1.row".into(),r#"{"style":{"items":[{"kind":"outerGlow"}]}}"#.into());
    d.layers.push(top);
    assert!(direct(&d,true).is_none());
    d.layers[1].visible=false;
    assert!(direct(&d,true).is_some());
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
    l.set_mask_feather(2.25).unwrap();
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
    assert_eq!(l.mask_feather(),2.25);
    assert_eq!(l.mask.as_ref().unwrap().pixel(130,6)[3],1792);
    for x in [0,2,128,130,258]{
        assert_eq!(l.mask_weight(x,6),d.active_layer().mask_weight(x,6));
        assert_eq!(mousedraw_canvas::sample(out,x,6,false),mousedraw_canvas::sample(&d,x,6,false));
    }
}
#[test]
fn ora_bakes_the_styled_edge_but_restores_its_unpainted_source_separately(){
    use mousedraw_canvas::style;
    use mousedraw_style::{Kind,Style};
    let ctx=Context::standalone();
    let mut d=Document::new(145,28,Depth::Sixteen).unwrap();
    d.paper=None;
    let l=d.active_mut();l.fill_opacity=0;
    l.pixels.row_mut(127,15,145)[0]=[37,62441,12055,65535];
    let mut settings=Style::default();settings.add(Kind::Stroke).unwrap();
    settings.items[0].set_color(false,[11549,123,65531]);settings.items[0].size=4.;
    style::write(l,&settings).unwrap();
    let expected=mousedraw_canvas::sample(&d,128,15,false);
    assert_ne!(expected[3],0);
    let bytes=saved_ora(&d);
    let restored=from_bytes(&bytes,CAP,&ctx).unwrap();
    assert!(restored.warnings.is_empty(),"{:?}",restored.warnings);
    let l=restored.doc.active_layer();
    assert_eq!(l.fill_opacity,0);
    assert_eq!(style::read(l).unwrap(),Some(settings));
    assert_eq!(l.pixels.pixel(128,15),[0;4]);
    assert_eq!(l.pixels.pixel(127,15),[37,62441,12055,65535]);
    assert_eq!(mousedraw_canvas::sample(&restored.doc,128,15,false),expected);
    // An ordinary reader sees only the standard paint layer and opacity.
    let standard=alter_ora(&bytes,|name,data|if name=="stack.xml"{
        *data=String::from_utf8_lossy(data).replace("urn:mousedraw:openraster:1","urn:unrecognized").into_bytes();
    });
    let visible=from_bytes(&standard,CAP,&ctx).unwrap().doc;
    assert_eq!(visible.active_layer().pixels.pixel(128,15),expected);
    assert_eq!(visible.active_layer().fill_opacity,65535);
    let damaged=alter_ora(&bytes,|name,data|if name=="data/1-appearance.json"{data.push(0);});
    let fallback=from_bytes(&damaged,CAP,&ctx).unwrap();
    assert!(!fallback.warnings.is_empty());
    assert!(style::read(fallback.doc.active_layer()).unwrap().is_none());
    assert_eq!(mousedraw_canvas::sample(&fallback.doc,128,15,false),expected);
}
#[test]
fn ora_preserves_pattern_recipes_and_rejects_an_unbound_texture(){
    use mousedraw_fill as fill;
    let ctx=Context::standalone();let mut w=fill::Work::new(&ctx,CAP);
    let mut d=Document::new(9,11,Depth::Sixteen).unwrap();d.paper=None;
    let mut tile=Tiles::default();
    let samples=[[1000,0,15666,0],[13,345,43210,50001]];
    tile.row_mut(0,0,2).copy_from_slice(&samples);
    let mut m=fill::Spec::swatch(fill::Swatch::new("Tile".into(),[2,1]));
    if let Some(fill::Material::Pattern(p))=&mut m.fill{p.mode=fill::Repeat::Flip;}
    m.scale_angle(2.375,71.);
    fill::embed(&mut d,&mut m,&tile,&mut w).unwrap();
    d.active_mut().pixels=fill::draw(d.dimensions(),d.depth,&m,Some(&tile),&mut w).unwrap();
    fill::save(d.active_mut(),&m).unwrap();
    let bytes=saved_ora(&d);
    let restored=from_bytes(&bytes,CAP,&ctx).unwrap();
    assert!(restored.warnings.is_empty(),"{:?}",restored.warnings);
    let spec=fill::open(restored.doc.active_layer()).unwrap();
    assert_eq!(spec,fill::open(d.active_layer()).unwrap());
    let original=fill::pattern_tile(&restored.doc,&spec,&mut w).unwrap().unwrap();
    assert_eq!(original.pixel(0,0),samples[0]);
    let broken=alter_ora(&bytes,|name,data|if name=="data/1-pattern.json"{data.clear()});
    let preview=from_bytes(&broken,CAP,&ctx).unwrap();
    assert!(!preview.warnings.is_empty());
    assert!(fill::open(preview.doc.active_layer()).is_err());
    assert!(!preview.doc.assets.keys().any(|k|k.starts_with("mds1.asset.")));
    assert_eq!(preview.doc.active_layer().pixels.pixel(7,6),d.active_layer().pixels.pixel(7,6));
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
