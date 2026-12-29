use super::*;

fn example()->(tempfile::TempDir,Shelf){
    let dir=tempfile::tempdir().unwrap();
    let mut shelf=Shelf::new(dir.path());
    let report=shelf.library.scan(&materials::Context::standalone()).unwrap();
    shelf.cards=report.cards;
    shelf.book=report.book;
    shelf.loaded=true;
    shelf.open=true;
    shelf.reindex();
    shelf.rebuild();
    (dir,shelf)
}
fn point(id:u64,phase:Phase)->Pointer{
    Pointer{id,phase,source:Source::Finger,x:0.,y:0.,pressure:1.,tilt_x:0.,tilt_y:0.,azimuth:0.,time_us:250_000*id,buttons:0}
}
#[test]
fn filters_never_keep_hidden_items_in_a_batch(){
    let (_tmp,mut shelf)=example();
    let first=shelf.cards[0].id().to_owned();
    let second=shelf.cards[1].id().to_owned();
    shelf.many=true;
    shelf.checked.extend([first.clone(),second.clone()]);
    shelf.star();
    shelf.rebuild();
    assert!(shelf.cards[0].favorite && shelf.cards[1].favorite);
    shelf.mark(&[first],|m|m.hidden=true);
    shelf.rebuild();
    assert_eq!(shelf.selected_ids(),[second]);
    shelf.scope(Scope::Hidden);
    shelf.rebuild();
    assert_eq!(shelf.results.list,[0]);
    shelf.hide_selected();
    shelf.rebuild();
    assert!(shelf.results.list.is_empty());
}
#[test]
fn pinning_has_a_budget_and_never_duplicates_sources(){
    let (_tmp,mut shelf)=example();
    let ids:Vec<_>=shelf.cards.iter().map(|c|c.id().to_owned()).collect();
    shelf.pin(&ids[..2]).unwrap();
    shelf.pin(&ids[..1]).unwrap();
    assert_eq!(shelf.prefs.refs.len(),2);
    assert!(shelf.pin(&ids[..13]).is_err());
    assert_eq!(shelf.prefs.refs.len(),2);
    let state=serde_json::to_string(&shelf.prefs).unwrap();
    assert!(!state.contains("sha256") && !state.contains("pixels"));
    let layout:Preferences=serde_json::from_str(&state).unwrap();
    assert!(layout.refs.iter().all(Reference::valid));
}
#[test]
fn two_finger_reference_gesture_keeps_preview_anchor(){
    let (_tmp,mut shelf)=example();
    let r=Rect::from_min_size(pos2(20.,30.),vec2(320.,200.));
    let raw=vec2(200.,140.);
    let a=pos2(130.,90.);
    let b=pos2(165.,86.);
    let c=pos2(195.,92.);
    let expected=shelf.zoom.uv(r,raw,a).unwrap();
    shelf.viewports.push((Target::Panel,r));
    assert!(!shelf.finger(point(9,Phase::Down),pos2(530.,370.)));
    assert!(shelf.finger(point(1,Phase::Down),a));
    assert!(shelf.finger(point(2,Phase::Down),b));
    assert!(shelf.finger(point(2,Phase::Move),c));
    let actual=shelf.zoom.uv(r,raw,a).unwrap();
    assert!(actual.distance(expected)<1e-4);
    assert!(shelf.zoom.factor>1.5);
    shelf.cancel_gesture();
    assert!(!shelf.finger(point(1,Phase::Move),a));
}
#[test]
fn back_closes_the_active_level_first(){
    let (_tmp,mut shelf)=example();
    shelf.loupe=true;
    shelf.edit_selected();
    assert!(shelf.back() && shelf.loupe);
    assert!(shelf.back() && shelf.open);
    shelf.previous_width=1200.;
    assert!(shelf.back() && !shelf.modal());
    assert!(!shelf.back());
}
#[test]
fn compact_and_desktop_layouts_build_without_an_android_or_gpu_surface(){
    let (_tmp,mut shelf)=example();
    let ctx=Context::default();
    let mut fonts=egui::FontDefinitions::default();
    fonts.font_data.insert("lucide".into(),egui::FontData::from_static(lucide_icons::LUCIDE_FONT_BYTES).into());
    fonts.families.insert(egui::FontFamily::Name("lucide".into()),vec!["lucide".into()]);
    ctx.set_fonts(fonts);
    for size in [vec2(1340.,850.),vec2(810.,520.),vec2(380.,690.)] {
        shelf.previous_width=0.;
        for _ in 0..2 {
            let frame=egui::RawInput {
                screen_rect:Some(Rect::from_min_size(Pos2::ZERO,size)),..Default::default()
            };
            let output=ctx.run(frame,|ctx|shelf.browser(ctx));
            assert!(!output.shapes.is_empty());
        }
        assert_eq!(shelf.side,size.x>1154.);
        assert_eq!(shelf.detail,size.x>970.);
    }
}
