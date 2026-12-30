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
