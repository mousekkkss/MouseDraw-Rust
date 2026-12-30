use super::*;
use std::path::PathBuf;

fn example()->ImportPreview{
    let guide=include_str!(concat!(env!("CARGO_MANIFEST_DIR"),"/../../docs/preferences.md"));
    let raw=guide.split_once("```json").unwrap().1.split_once("```").unwrap().0;
    preview_import(raw.trim().as_bytes()).unwrap()
}

#[test]
fn brush_trial_toggle_is_independent_of_the_cursor_and_pressure_calibration() {
    let tmp = tempfile::tempdir().unwrap();
    let view = preview_import(br#"{"md:brushFlash":false}"#).unwrap();
    let mut d = Desk::new(tmp.path().to_owned(), true, None);
    assert!(d.shell.options.brush_flash);
    d.shell.options.brush_outline = Some(true);
    d.controls.exponent = 0.75;
    d.apply_preferences_import(&view, &vec![true; view.groups.len()]).unwrap();
    assert!(!d.shell.options.brush_flash);
    d.save_preferences(true);
    drop(d);
    let d = Desk::new(tmp.path().to_owned(), true, None);
    assert!(!d.shell.options.brush_flash);
    assert_eq!(d.shell.options.brush_outline, Some(true));
    assert_eq!(d.controls.exponent, 0.75);
    assert!(preview_import(br#"{"brushFlash":"false"}"#).is_err());
}

#[test]
fn tablet_layer_width_migrates_and_persists_independently_of_sketch_visibility(){
    let tmp=tempfile::tempdir().unwrap();
    let view=preview_import(br#"{"md:padLayerStrip":true}"#).unwrap();
    let mut d=Desk::new(tmp.path().to_path_buf(),false,None);
    assert!(!d.shell.options.pad_layer_strip);
    d.apply_preferences_import(&view,&vec![true;view.groups.len()]).unwrap();
    assert!(d.shell.options.pad_layer_strip);
    d.shell.layer_strip=false;
    d.save_preferences(true);
    drop(d);
    let next=Desk::new(tmp.path().to_path_buf(),false,None);
    assert!(next.shell.options.pad_layer_strip && !next.shell.layer_strip);
}

#[test]
fn documented_input_is_previewed_and_only_selected_groups_commit(){
    let tmp=tempfile::tempdir().unwrap();
    let view=example();
    assert_eq!(view.groups.len(),6);
    let mut d=Desk::new(tmp.path().to_path_buf(),false,None);
    let original_root=d.projects.root.clone();
    let history=d.editor.revision();
    d.color=[8,4,1];
    d.brushes[0].size=35.;
    d.projects.delay_ms=750;
    d.controls.tap_undo=true;
    let prior=d.controls.peak;
    let mut enabled=[false;6];
    assert!(d.apply_preferences_import(&view,&enabled).is_err());
    enabled[0]=true;enabled[3]=true;enabled[5]=true;
    assert!(d.apply_preferences_import(&view,&enabled[..5]).is_err());
    assert_eq!(d.color,[8,4,1]);
    assert_eq!(d.shell.options.layout,Mode::Desktop);
    d.apply_preferences_import(&view,&enabled).unwrap();
    assert_eq!(d.shell.options.layout,Mode::Tablet);
    assert_eq!(d.shell.options.theme,Theme::Light);
    assert!(d.slider_right());
    assert!(!d.controls.left_handed);
    assert_eq!(d.shell.options.floating,Some([1.,0.5]));
    assert!(d.shell.options.pinned);
    assert!(!d.shell.layer_strip);
    assert_eq!(d.color,[34,102,170]);
    assert_eq!(d.background,[250,243,214]);
    assert!(d.finger_paint);
    assert_eq!(d.projects.delay_ms,750);
    assert_eq!(d.controls.peak,prior);
    assert!(d.controls.tap_undo);
    assert_eq!(d.projects.presets[0].1,2970);
    assert_eq!(d.projects.root,original_root);
    assert_eq!(d.brushes[0].size,35.);
    assert_eq!(d.editor.revision(),history);
    d.apply_preferences_import(&view,&enabled.map(|v|!v)).unwrap();
    assert_eq!(d.projects.delay_ms,850);
    assert_eq!(d.controls.barrel,Barrel::Erase);
    assert_eq!(d.controls.peak,0.9);
    assert!(!d.controls.tap_undo);
    assert!(!d.prediction);
    assert_eq!(d.shell.options.brush_outline,Some(true));
    d.save_preferences(true);
    drop(d);
    let next=Desk::new(tmp.path().to_path_buf(),false,None);
    assert!(next.slider_right() && !next.controls.left_handed);
    assert_eq!(next.projects.delay_ms,850);
    assert_eq!(next.projects.presets[0].3,300);
    assert_eq!(next.color,[34,102,170]);
    assert!(!next.shell.layer_strip);
    assert_eq!(next.controls.barrel,Barrel::Erase);
    assert_eq!(next.brushes[0].size,35.);
}

#[test]
fn reject_unknown_nested_duplicate_and_out_of_range_values_without_echoing_input(){
    for s in [
        r#"{}"#,r#"[]"#,r#"{"layout":null}"#,r#"{"layout":"pad","md:layout":"float"}"#,
        r#"{"layout":"float","layout":"desktop"}"#,r#"{"theme":"system"}"#,
        r#"{"theme":"pearl","libraryLook":"dark"}"#,r#"{"quickPick":7}"#,
        r#"{"penCalibration":{"floor":0.1,"peak":0.12,"exponent":1,"side":"erase"}}"#,
        r#"{"tools":{"penOnly":true,"penOnly":false}}"#,r#"{"tools":[null,null,true]}"#,
        r#"{"tools":{"penOnly":true,"brush":{"title":"private-entry"}}}"#,
        r#"{"tools":{"penOnly":true,"token":"private-entry"}}"#,
        r#"{"token":"private-entry","autosave":650}"#,
        r#"{"project":{"root":"private-entry"}}"#,
        r#"{"tools":{"fg":"private-entry"}}"#,r##"{"tools":{"bg":"#00xxff"}}"##,
        r#"{"autosave":3001}"#,r#"{"autosave":249}"#,
        r#"{"canvasPresets":[["../private-entry",12,34,150]]}"#,
        r#"{"canvasPresets":[["https://private-entry.invalid",12,34,150]]}"#,
        r#"{"canvasPresets":[["ONE",12,34,150],["one",12,34,150]]}"#,
        r#"{"canvasPresets":[["Canvas",8193,8192,300]]}"#,
        r#"{"canvasPresets":[]}"#,r#"{"floatPos":{"x":1.1,"y":0}}"#,
        r#"{"drawingPerformance":{"leftHand":true},"sliderSide":"left"}"#,
    ]{
        let Err(e)=preview_import(s.as_bytes())else{panic!("accepted invalid settings")};
        assert!(!e.contains("private-entry"));
    }
    assert!(preview_import(&vec![b' ';IMPORT_LIMIT+1]).is_err());
}

#[test]
fn aliases_bom_and_range_endpoints_preserve_unlisted_controls(){
    let input=b"\xef\xbb\xbf{\"tapFocus\":false,\"md:autosave\":250,\"md:penCalibration\":{\"floor\":0.2,\"peak\":0.3,\"exponent\":3,\"side\":\"recent\"}}";
    let p=preview_import(input).unwrap();
    let mut d=Desk::new(PathBuf::new(),true,None);
    d.controls.tap_undo=false;
    d.controls.tap_focus=true;
    d.controls.pressure_enabled=false;
    d.apply_preferences_import(&p,&[true;3]).unwrap();
    assert!(!d.controls.tap_undo);
    assert!(!d.controls.tap_focus);
    assert!(!d.controls.pressure_enabled);
    assert_eq!(d.controls.exponent,3.);
    assert_eq!(d.controls.barrel,Barrel::Recent);
    assert_eq!(d.projects.delay_ms,250);
}
