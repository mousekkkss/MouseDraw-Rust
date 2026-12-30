use super::*;

impl Desk{
    pub(crate) fn creative_text_example(&mut self,kind:u8){
        self.creative_example(0);
        let [w,h]=self.editor.doc().dimensions().map(|q|q as f32);
        self.add_text([w*0.23,h*0.28]);
        let Some(mut f)=self.typography.dialog.take()else{return};
        f.spec.value="MouseDraw".into();
        f.spec.character=Character{size:148.,color:"#494d52".into(),..Default::default()};
        f.spec.box_width=w*0.58;
        f.creative.popup=match kind{1=>Some(Page::Style),3=>Some(Page::Input),_=>None};
        if kind==2{f.creative.bubble=Some(Instant::now()+Duration::from_secs(10));}
        f.focus=false;
        f.record("");
        f.preview.example(self,&f.spec,f.serial,&self.typography.library);
        self.typography.dialog=Some(f);
    }
}

#[test]
fn tablet_text_bar_preserves_safe_area_and_popup_placement(){
    let screen=Rect::from_min_size(Pos2::ZERO,vec2(760.,475.));
    let r=geometry(screen);
    assert!((r.left()-165.).abs()<1.);
    assert!((r.top()-351.).abs()<1.);
    assert!((r.bottom()-444.).abs()<1.);
    for size in [vec2(389.,700.),vec2(760.,475.),vec2(1280.,800.),vec2(425.,239.)]{
        let screen=Rect::from_min_size(pos2(9.,30.),size);
        let dock=geometry(screen);
        assert!(screen.contains_rect(dock));
        let popup=|page|{
            let r=overlay(screen,dock,page);
            assert!(screen.contains_rect(r));
            assert!(r.bottom()<dock.top()&&r.height()>1.);
        };
        for (p,_) in PAGES{popup(p);}
        popup(Page::Input);
    }
}
#[test]
fn closing_input_or_format_settings_does_not_discard_the_draft(){
    let mut d=Desk::new(Default::default(),true,None);
    d.creative_example(0);
    d.add_text([190.,208.]);
    let rev=d.editor.revision();
    let f=d.typography.dialog.as_mut().unwrap();
    f.spec.value="ab字".into();
    f.creative.popup=Some(Page::Style);
    assert!(d.typography_back());
    let f=d.typography.dialog.as_ref().unwrap();
    assert_eq!(f.spec.value,"ab字");
    assert!(f.creative.popup.is_none());
    assert!(!f.creative.raster);
    assert!(d.typography_back());
    assert!(d.typography.dialog.is_none());
    assert_eq!(d.editor.revision(),rev);
}
#[test]
fn raw_pointer_cancellation_restores_size_runs_and_pose_without_adding_history(){
    let mut d=Desk::new(Default::default(),true,None);
    d.creative_example(0);
    d.add_text([185.,173.]);
    let f=d.typography.dialog.as_mut().unwrap();
    f.spec.value="文字ABC".into();
    f.selection=Range::new(0,2);
    f.spec.set_character(f.selection,CharacterPatch{size:Some(63.),..Default::default()});
    f.record("typing");
    let original=f.spec.clone();
    let cursor=f.cursor;
    let pen=Pointer{id:5,source:Source::Pen,phase:Phase::Down,x:144.,y:311.,pressure:0.85,buttons:1,
        tilt_x:0.,tilt_y:0.,azimuth:0.,time_us:7};
    f.creative.observe(pen);
    f.creative.sizing=true;
    f.spec.set_character(f.selection,CharacterPatch{size:Some(113.),..Default::default()});
    f.spec.x+=77.;
    f.spec.box_width=911.;
    f.creative.observe(Pointer{id:6,phase:Phase::Cancel,..pen});
    assert!(!f.creative.cancelled);
    f.creative.observe(Pointer{phase:Phase::Cancel,..pen});
    assert!(f.creative.cancelled&&f.cancel_compact_gesture());
    assert!(f.spec==original);
    assert_eq!(cursor,f.cursor);
    assert!(!f.creative.dragging());
}

#[test]
fn compact_popover_and_canvas_taps_do_not_consume_each_other(){
    let mut d=Desk::new(Default::default(),true,None);
    d.creative_example(0);
    let screen=Rect::from_min_size(Pos2::ZERO,vec2(760.,475.));
    d.view.layout(screen);
    d.add_text([400.,290.]);
    let f=d.typography.dialog.as_mut().unwrap();
    f.spec.value="MouseDraw".into();
    f.record("");
    f.creative.popup=None;
    let original=(f.spec.x,f.spec.y);
    let ctx=d.context.clone();
    let dock=geometry(screen);
    let mut step=|touch:Option<(Pos2,bool)>|{
        let mut raw=egui::RawInput{screen_rect:Some(screen),..Default::default()};
        if let Some((pos,pressed))=touch{
            raw.events.push(egui::Event::PointerMoved(pos));
            raw.events.push(egui::Event::PointerButton{pos,pressed,button:egui::PointerButton::Primary,modifiers:Default::default()});
        }
        let _=ctx.run(raw,|ctx|d.typography_ui(ctx));
        let f=d.typography.dialog.as_ref().unwrap();
        (f.creative.popup,f.spec.x,f.spec.y)
    };
    step(None);step(None);
    let style=dock.center()+vec2(0.,dock.height()*0.24);
    step(Some((style,true)));
    let (page,x,y)=step(Some((style,false)));
    assert!(page==Some(Page::Style));
    assert_eq!((x,y),original);
    let outside=screen.left_top()+vec2(42.,92.);
    step(Some((outside,true)));
    let (page,x,y)=step(Some((outside,false)));
    assert!(page.is_none());
    assert_eq!((x,y),original);
}
