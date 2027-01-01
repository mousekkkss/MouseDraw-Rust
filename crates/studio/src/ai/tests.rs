use super::*;
fn session(d:&Desk)->Book{
    let doc=d.editor.doc();
    Book::new(d.projects.current.key,d.editor.revision(),doc,Project::read(doc).unwrap())
}
fn desk()->Desk{
    let mut d=Desk::new(Default::default(),false,None);
    d.size=[1408,832];d.gallery.open=false;
    for i in 0..3{let _=d.run(Duration::from_millis(i*16));}
    d
}
fn image(w:u32,h:u32,tone:f32)->Bytes{
    let mut out=Plane{area:[0,0,w as i32,h as i32],..Default::default()};
    let unit=|x:f32|(x.clamp(0.,1.)*65535.).round()as u16;
    for y in 0..h{
        let fy=y as f32/h as f32;
        let mut x=0;
        while x<w{
            for color in out.pixels.row_mut(x,y,w){
                let fx=x as f32/w as f32;
                let wave=(fx*14.+tone*1.2).sin()*0.08;
                let distance=((fx-0.64)*1.5).hypot(fy-0.36);
                let mut c=if distance<0.102{[1.,0.97,0.73]}
                    else{[0.27+fy*1.13,0.34+fy*0.61,0.59+fy*0.27]};
                if fy>0.58+wave{c=[0.55,0.48,0.69];}
                if fy>0.70+wave*0.57+(fx*8.).sin()*0.07{c=[0.28,0.39,0.57];}
                if fy>0.82+0.04*(fx*21.).cos(){c=[0.12,0.20,0.37];}
                *color=[unit(c[0]+0.09*tone),unit(c[1]+0.08*tone),unit(c[2]-0.12*tone),65535];
                x+=1;
            }
        }
    }
    out.png(Depth::Sixteen,32*MIB,&Work::standalone()).unwrap()
}
fn test_board()->Board{
    let mut board=Board::new([576,384]);
    board.source_size=Some(board.size);
    board.source=Some(image(576,384,0.));
    let mut frame=Frame::new([48,36,480,312]);
    frame.name="远山与落日".into();frame.color="#c32c4d".into();
    frame.prompt="mountain ridge, dusk".into();
    frame.feather=28;frame.overlap=32;
    for t in [0.6,1.]{
        let mut c=Candidate::new(image(544,376,t),[16,4,544,376]);
        c.params=json!({"seed":"184","steps":28,"prompt":"evening mountains"});
        frame.push(c).unwrap();
    }
    board.boxes.push(frame);
    board
}
impl Desk{
    pub(crate) fn ai_example(&mut self,index:u8){
        let mut b=session(self);
        let mut r=Room{open:true,last_key:b.key,..Room::default()};
        b.params.prompt="misty mountains, evening sun".into();
        b.params.seed="31415".into();
        b.params.mode=Mode::Image;
        b.params.strength=0.26;b.params.noise=0.02;
        if matches!(index,2..=6|9){
            b.set_board(test_board(),self.now);
            b.saved=b.serial;
            b.board_params.prompt="soft backlight".into();
            r.board_mode(true);
        }
        match index{
            1=>r.subpage=3,
            2=>{},
            3=>{r.scene.compare();r.page=Page::Quality;}
            4=>{r.mixer.begin(self,&b,false,None).unwrap();}
            5=>{r.mixer.begin(self,&b,true,None).unwrap();}
            6=>r.page=Page::Export,
            7=>{b.params.rat=Some(Default::default());},
            8=>{r.services.dialog=true;},
            9=>{r.drawer=true;},
            10=>{r.jobs.enqueue(self,&b,&r.services,false,false,&[],None).unwrap();r.page=Page::Queue;}
            _=>{}
        }
        r.book=Some(Box::new(b));self.ai.room=Some(Box::new(r));
    }
    pub(crate) fn ai_ready(&self)->Result<bool>{
        let r=self.ai.room.as_deref().ok_or("missing workbench")?;
        if !r.error.is_empty(){return Err(r.error.clone());}
        if !r.scene.error.is_empty(){return Err(r.scene.error.clone());}
        Ok(!r.full||r.mixer.open()&&r.mixer.present()||!r.mixer.open()&&r.scene.present())
    }
}
#[test]
fn pressure_evicts_reloadable_boards_without_erasing_local_undo_or_redo(){
    let mut d=Desk::new(Default::default(),false,None);
    let revision=d.editor.revision();
    let mut b=session(&d);
    b.add(false,vec![Frame::new([3,4,61,52])],0.).unwrap();
    b.add(false,vec![Frame::new([8,9,71,72])],0.1).unwrap();
    b.step(false,0.2);
    b.saved=b.serial; // The current state was saved, not either checkpoint.
    let mut parked=session(&d);
    parked.key=b.key+1;
    parked.add(false,vec![Frame::new([1,2,48,49])],0.).unwrap();
    parked.step(false,0.1);
    parked.saved=parked.serial;
    let key=parked.key;
    let mut idle=session(&d);
    idle.key=key+1;
    let mut r=Room{last_key:b.key,book:Some(Box::new(b)),..Room::default()};
    r.parked.insert(key,Box::new(parked));
    r.parked.insert(idle.key,Box::new(idle));
    r.scene.error="transient preview".into();
    d.ai.room=Some(Box::new(r));

    d.event(Event::MemoryBudget{available_mib:42,total_mib:6144,low:true});
    let r=d.ai.room.as_deref_mut().unwrap();
    assert!(r.scene.error.is_empty());
    assert_eq!(r.parked.len(),1);
    let parked=r.parked.get_mut(&key).unwrap();
    assert!(!parked.can_step(false)&&parked.can_step(true));
    parked.step(true,0.3);
    assert_eq!(parked.frame(false).unwrap().area,[1,2,48,49]);
    let b=r.book.as_mut().unwrap();
    assert!(b.clean()&&b.can_step(false)&&b.can_step(true));
    b.step(true,0.4);
    assert_eq!(b.frame(false).unwrap().area,[8,9,71,72]);
    r.open=true;
    d.event(Event::MemoryPressure);
    let r=d.ai.room.as_deref_mut().unwrap();
    assert!(!r.parked[&key].clean());
    let b=r.book.as_mut().unwrap();
    b.step(false,0.5);
    assert_eq!(b.frame(false).unwrap().area,[3,4,61,52]);
    b.step(false,0.6);
    assert!(b.frames(false).is_empty()&&b.can_step(true));
    assert_eq!(d.editor.revision(),revision);
}

#[test]
fn pressure_can_drop_a_hidden_clean_book_only_after_the_drag_finishes(){
    let mut d=Desk::new(Default::default(),true,None);
    let mut b=session(&d);
    b.moving=true;
    d.ai.room=Some(Box::new(Room{book:Some(Box::new(b)),..Room::default()}));
    d.event(Event::MemoryPressure);
    d.ai.room.as_mut().unwrap().book.as_mut().unwrap().moving=false;
    d.event(Event::MemoryPressure);
    assert!(d.ai.room.as_ref().unwrap().book.is_none());
}

#[test]
fn regions_capture_until_release_without_drawing_or_clearing_history_on_cancel(){
    let d=desk();
    let mut b=session(&d);
    let mut tool=regions::Tools::default();
    let mut stage=stage::SceneView::default();
    tool.edit=true;
    let before=d.editor.revision();
    let a=d.view.screen(pos2(220.,231.));
    let z=d.view.screen(pos2(630.,449.));
    let event=|phase,at:Pos2|Pointer{phase,x:at.x,y:at.y,source:Source::Pen,id:2,pressure:0.7,buttons:1,tilt_x:0.,tilt_y:0.,azimuth:0.,time_us:21};
    for (phase,at)in [(Phase::Down,a),(Phase::Move,z),(Phase::Cancel,z)]{
        assert!(tool.pointer(&d,&mut b,false,&mut stage,event(phase,at),at));
    }
    assert!(b.clean()&&b.frames(false).is_empty()&&!b.can_step(false));
    for (phase,at)in [(Phase::Down,z),(Phase::Move,a),(Phase::Up,a)]{
        assert!(tool.pointer(&d,&mut b,false,&mut stage,event(phase,at),at));
    }
    assert_eq!(b.frame(false).unwrap().area,[220,231,410,218]);
    b.step(false,0.5);assert!(b.frames(false).is_empty());
    b.step(true,0.8);assert_eq!(b.frame(false).unwrap().area,[220,231,410,218]);
    assert_eq!(d.editor.revision(),before);
}
#[test]
fn immutable_draft_never_uses_a_credential_or_submits_on_enqueue_or_reopen(){
    let d=desk();
    let mut b=session(&d);
    b.params.prompt="stone bridge".into();b.params.seed="8".into();
    let mut r=Room::default();
    r.jobs.enqueue(&d,&b,&r.services,false,false,&[],None).unwrap();
    b.params.prompt="new".into();
    let q=r.jobs.rows.front().unwrap();
    assert_eq!(q.plan.params.prompt,"stone bridge");assert_eq!(q.plan.seed,8);
    assert!(r.jobs.inspect(&d,&r.services,0).is_err());
    assert!(r.jobs.confirm(&d,&r.services).is_err());
    r.hide();
    assert!(!r.jobs.running()&&!r.jobs.busy());assert_eq!(r.jobs.rows.len(),1);
}
#[test]
fn independent_mixed_result_survives_board_save_without_overwriting_later_strokes(){
    let mut d=desk();
    let mut b=session(&d);
    let board=test_board();
    b.set_board(board,0.);
    b.remember();b.frame_mut(true).unwrap().feather=47;b.touch(0.1);
    let before=d.editor.revision();
    b.save(&d).unwrap();
    d.editor.edit("ink after capture",|doc|{
        doc.layers[0].pixels.row_mut(5,4,6)[0]=[257,514,771,65535];Ok(())
    }).unwrap();
    let limit=std::time::Instant::now()+Duration::from_secs(15);
    while !b.clean(){
        assert!(std::time::Instant::now()<limit);
        assert!(b.tick(&mut d,true).unwrap());
        std::thread::sleep(Duration::from_millis(4));
    }
    assert!(d.editor.revision()>before);
    let saved=Project::read(d.editor.doc()).unwrap().board.unwrap();
    assert_eq!(saved.boxes[0].candidates.len(),2);
    assert_eq!(saved.boxes[0].feather,47);
    assert_eq!(d.editor.doc().layers[0].pixels.pixel(5,4),[257,514,771,65535]);
    b.step(false,0.4);assert_eq!(b.frame(true).unwrap().feather,28);
}

fn wait_for_review(d:&Desk,r:&mut Room){
    let timeout=std::time::Instant::now()+Duration::from_secs(12);
    while r.jobs.preparing(){
        r.jobs.tick(d,&mut r.services).unwrap();
        assert!(std::time::Instant::now()<timeout);
        std::thread::sleep(Duration::from_millis(2));
    }
    assert!(!r.jobs.running()&&r.jobs.review.is_some());
}
#[test]
fn reviewing_a_draft_is_local_and_rejects_stale_service_or_balance(){
    let d=desk();let mut r=Room::default();let mut b=session(&d);
    // A simulated provider flag is sufficient for local review. There is no
    // device vault, token, network endpoint or running transport in this test.
    r.services.present=true;
    b.params.prompt="desert".into();b.params.seed="184".into();
    r.jobs.enqueue(&d,&b,&r.services,false,false,&[],None).unwrap();
    r.jobs.inspect(&d,&r.services,0).unwrap();wait_for_review(&d,&mut r);
    let review=r.jobs.review.as_ref().unwrap();
    assert!(review.source_preview.is_none()&&review.input.mask.is_none());
    assert_eq!(review.row.plan.seed,184);
    r.jobs.dismiss();
    assert_eq!(r.jobs.rows.len(),1);
    assert!(!r.jobs.busy());
    r.jobs.inspect(&d,&r.services,0).unwrap();wait_for_review(&d,&mut r);
    r.services.version+=1;
    assert!(r.jobs.confirm(&d,&r.services).is_err());
    r.jobs.dismiss();
    assert_eq!(r.jobs.rows.len(),1);
    r.services.account=Some(generation::novel::Account{balance:0,opus:false,v5:false});
    r.jobs.inspect(&d,&r.services,0).unwrap();wait_for_review(&d,&mut r);
    assert!(!r.jobs.review.as_ref().unwrap().enough);
    assert!(r.jobs.confirm(&d,&r.services).is_err());
    r.jobs.dismiss();
    assert_eq!(r.jobs.rows.len(),1);assert!(!r.jobs.running());
}
#[test]
fn tab_switch_does_not_carry_an_overwrite_or_a_save_into_the_new_project(){
    let mut d=desk();let b=session(&d);let mut r=Room{open:true,last_key:b.key,..Default::default()};
    r.files.overwrite=Some((Board::new([250,210]),"local".into()));
    r.book=Some(Box::new(b));r.save_after=true;r.pending_reload=true;
    r.check_quit=true;r.closing=Some(true);r.restore=true;
    let key=d.projects.current.key;
    d.projects.current.key=key.wrapping_add(3);
    r.background(&mut d).unwrap();
    assert!(!r.open&&!r.blocked()&&!r.save_after&&!r.pending_reload&&r.closing.is_none());
    assert!(r.book.is_none()&&r.files.overwrite.is_none());
    r.files.overwrite=Some((Board::new([220,190]),"hidden".into()));
    d.ai.room=Some(Box::new(r));
    assert!(!d.ai.modal()&&!d.ai_back());
}
#[test]
fn completion_during_a_new_edit_only_retries_placement_and_keeps_ink_visible(){
    let mut d=desk();let mut b=session(&d);let mut r=Room::default();
    b.params.prompt="blue lake".into();b.params.seed="51".into();
    r.jobs.enqueue(&d,&b,&r.services,false,false,&[],None).unwrap();
    let row=r.jobs.rows.pop_front().unwrap();
    let drawing=d.editor.doc().active;
    let n=d.editor.doc().layers.len();
    r.jobs.product=Some(jobs::Product{
        target:row.target,plan:row.plan,images:vec![image(67,34,0.)],
        coverage:None,elapsed:2,entries:vec![],issue:String::new(),
    });
    r.jobs.begin_layer(&d,false,false).unwrap();
    d.editor.edit("second edit",|doc|{
        doc.layer_mut(drawing).unwrap().pixels.row_mut(16,24,17)[0]=[257,514,771,65535];Ok(())
    }).unwrap();
    let limit=std::time::Instant::now()+Duration::from_secs(15);
    while !r.jobs.finish_layer(&mut d).unwrap(){
        assert!(std::time::Instant::now()<limit&&!r.jobs.running());
        std::thread::sleep(Duration::from_millis(4));
    }
    let doc=d.editor.doc();
    assert_eq!(doc.layers.len(),n+1);
    assert_eq!(doc.active,drawing);
    assert_eq!(doc.active_layer().pixels.pixel(16,24),[257,514,771,65535]);
    assert!(!doc.layers.last().unwrap().visible);
    assert!(r.jobs.product.is_none()&&!r.jobs.busy());
}
