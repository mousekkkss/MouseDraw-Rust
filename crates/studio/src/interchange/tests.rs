use super::*;
#[cfg(target_os = "linux")]
mod export_memory;

#[test]
fn dialogs_fit_tablet_desktop_and_phone_and_do_not_touch_the_document(){
    for (w,h,pad) in [(1280.,800.,false),(840.,1280.,true),(390.,750.,true)]{
        let mut d=Desk::new(PathBuf::new(),pad,None);
        let revision=d.editor.revision();
        let ctx=d.context.clone();
        for id in ["export","exportWeb","exportLayers","batchExport","exportSettings","exchange"]{
            d.delivery(id);
            assert!(d.interchange.modal());
            let output=ctx.run(egui::RawInput{
                screen_rect:Some(Rect::from_min_size(Pos2::ZERO,vec2(w,h))),..Default::default()
            },|ctx|d.interchange_ui(ctx));
            assert!(!output.shapes.is_empty());
            assert!(d.interchange_back());
            assert!(!d.interchange.modal());
        }
        assert_eq!(d.editor.revision(),revision);
        assert!(!d.interchange.busy());
    }
}

#[test]
fn picker_responses_belong_only_to_their_request_and_revision(){
    let mut d=Desk::new(PathBuf::new(),false,None);
    assert!(!d.interchange_save(None));
    assert!(!d.interchange_open(None));
    d.delivery("quick");
    assert!(matches!(d.requests.pop(),Some(Request::SaveAs{name}) if name.ends_with(".png")));
    assert!(d.interchange_save(None));
    assert!(!d.interchange.busy());
    d.delivery("layerPngCanvas");
    assert!(d.interchange.selected.is_some());
    d.editor.add_layer().unwrap();
    assert!(d.interchange_save(Some(PathBuf::from("inaccessible"))));
    assert_eq!(d.interchange.problem.as_deref(),Some(CHANGED));
    assert!(d.interchange_back());
    d.delivery("place");
    assert!(d.interchange_open(None));
    assert!(!d.interchange.modal());
}

#[test]
fn local_defaults_and_batch_state_are_independent(){
    let d=Desk::new(PathBuf::new(),false,None);
    let mut p=Preferences::default();
    p.settings.format=Format::WebP;
    p.settings.quality=62;
    let f=panel::Form::new(&d,"exportWeb",&p);
    assert!(f.proof.pair);
    assert_eq!(f.recipe.settings.quality,80);
    assert_eq!(f.format(),Format::Jpeg);
    assert_eq!(p.settings.format,Format::WebP);
    let l=panel::Form::new(&d,"exportLayers",&p);
    assert_eq!(l.recipe.mode,Mode::Layers);
    assert!(!l.recipe.layers.is_empty());
    assert_eq!(l.plan(d.editor.doc()).unwrap().total(),l.recipe.layers.len());
}

#[test]
fn region_export_binds_rectangles_to_the_form_and_checks_dimensions(){
    let mut d=Desk::new(PathBuf::new(),false,None);
    d.export_regions(vec![("one".into(),[-4,1,18,32]),("two".into(),[128,0,45,72])]);
    let f=d.interchange.form.as_ref().unwrap();
    let plan=f.plan(d.editor.doc()).unwrap();
    assert_eq!(plan.total(),2);
    assert_eq!(plan.item(d.editor.doc(),1,&Work::standalone()).unwrap().size,[45,72]);
    assert!(d.interchange_back());
    d.export_regions(vec![("bad".into(),[0,0,0,1])]);
    assert!(d.interchange.problem.is_some());
}

#[test]
fn icc_defaults_are_read_once_and_explicit_user_choices_have_priority(){
    let mut d=Desk::new(PathBuf::new(),false,None);
    d.editor.edit("设置颜色配置",|doc|{
        doc.metadata.insert(mousedraw_filters::icc::SETTINGS.into(),r#"{"embed":true,"intent":1}"#.into());
        Ok(())
    }).unwrap();
    d.delivery("exportSettings");
    assert!(d.interchange.defaults.as_ref().unwrap().settings.embed);
    d.interchange_back();
    d.delivery("export");
    let f=d.interchange.form.as_mut().unwrap();
    assert!(f.recipe.settings.embed);
    f.recipe.settings.embed=false;
    assert!(!f.plan(d.editor.doc()).unwrap().item(d.editor.doc(),0,&Work::standalone()).unwrap().settings.embed);
    d.interchange_back();
    d.interchange.prefs.pin_embed=true;
    d.interchange.prefs.settings.embed=false;
    d.delivery("export");
    assert!(!d.interchange.form.as_ref().unwrap().recipe.settings.embed);
}
