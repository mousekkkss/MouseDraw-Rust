use super::*;

#[test]
fn all_type_panels_render_at_tablet_phone_and_desktop_sizes_without_mutating_history(){
    for (w,h,mobile) in [(1280.,800.,false),(844.,390.,true),(390.,754.,true)]{
        let mut d=Desk::new(PathBuf::new(),mobile,None);
        let ctx=d.context.clone();
        let rev=d.editor.revision();
        d.add_text([12.,29.]);
        assert!(d.typography.modal());
        for index in 0..6{
            let dialog=d.typography.dialog.as_mut().unwrap();
            dialog.tab=index;
            dialog.spec.value="ABC 12\nTypography".into();
            dialog.spec.warp.style=text::Envelope::Flag;
            let frame=ctx.run(egui::RawInput{
                screen_rect:Some(Rect::from_min_size(Pos2::ZERO,vec2(w,h))),..Default::default()
            },|ctx|d.typography_ui(ctx));
            assert!(d.typography.modal());
            assert!(!frame.shapes.is_empty());
        }
        assert!(d.typography_back());
        assert!(!d.typography.modal());assert!(!d.typography.busy());
        assert_eq!(rev,d.editor.revision());
    }
}

#[test]
fn format_keys_update_only_the_selected_clusters_and_local_undo_is_independent(){
    let mut d=Desk::new(PathBuf::new(),false,None);
    let rev=d.editor.revision();
    d.add_text([80.,108.]);
    let f=d.typography.dialog.as_mut().unwrap();
    f.spec.value="e\u{301}AB".into();f.select(Range::new(0,2));f.record("typing");
    assert!(d.typography_key(Key::B,Modifiers::CTRL));
    let f=d.typography.dialog.as_ref().unwrap();
    assert!(f.spec.character_at(0).weight);
    assert!(!f.spec.character_at(2).weight);
    assert!(d.typography_key(Key::Z,Modifiers::CTRL));
    let f=d.typography.dialog.as_ref().unwrap();
    assert!(!f.spec.character_at(0).weight);
    assert_eq!(f.spec.value,"e\u{301}AB");
    assert!(d.typography_key(Key::Y,Modifiers::CTRL));
    assert!(d.typography_key(Key::C,Modifiers::CTRL|Modifiers::SHIFT));
    let f=d.typography.dialog.as_ref().unwrap();
    assert_eq!(f.spec.paragraph_at(0).align,text::Align::Center);
    assert_eq!(rev,d.editor.revision());
    assert!(!d.typography_open(None));assert!(!d.typography_save(None));
    assert!(d.typography_back());
}
#[test]
fn fallback_typefaces_render_without_any_installed_font_file(){
    let d=Desk::new(PathBuf::new(),false,None);
    let spec=Spec{value:"ABC 123".into(),x:18.,y:12.,..Default::default()};
    let bundle=d.typography.library.bundle(&d,&spec);
    let ctx=Work::standalone();
    let view=Viewport::full([342,117],Depth::Sixteen);
    let result=bundle.use_faces(48*MIB,&ctx,|faces,budget|text::render(&spec,faces,view,budget,&ctx)).unwrap();
    assert!(!result.pixels.is_empty());assert_eq!(result.metrics.missing,0);
}
