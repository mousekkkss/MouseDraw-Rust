use super::*;
use crate::{Event, Phase, Pointer, Source};
use egui::{CentralPanel, TextEdit, pos2};
use std::path::PathBuf;

#[derive(Default)]
struct Page {
    fields: [String;2],
    areas: Vec<Rect>,
    taps: [u32;2],
    lost: [bool;2],
    offset: f32,
}

impl Page {
    fn show(&mut self, desk: &mut Desk, focus: Option<usize>) {
        let mut raw = desk.take_frame_input();
        raw.screen_rect = Some(Rect::from_min_size(Pos2::ZERO, vec2(520.,320.)));
        let delay = desk.ime.delay_blur(&raw);
        let ctx = desk.context.clone();
        let mut editor = None;
        let _ = ctx.run(raw, |ctx| {
            desk.ime.begin(ctx,delay);
            self.areas.clear();
            CentralPanel::default().show(ctx,|ui| {
                ui.add_space(self.offset);
                for i in 0..2 {
                    let id = Id::new(("session",i));
                    if focus == Some(i) { ui.memory_mut(|m| m.request_focus(id)); }
                    let edit = if i == 0 {TextEdit::singleline(&mut self.fields[i])}
                        else {TextEdit::multiline(&mut self.fields[i]).desired_rows(2)};
                    let response = ui.add(edit.id(id).desired_width(180.));
                    self.areas.push(response.rect);
                    self.lost[i] = response.lost_focus();
                }
                for i in 0..2 {
                    let response = ui.add_sized([160.,40.],egui::Button::new(format!("control {i}")));
                    if focus == Some(2+i) {response.request_focus();}
                    self.areas.push(response.rect);
                    if response.clicked() { self.taps[i] += 1; }
                }
            });
            desk.ime.draw(ctx);
            editor = editor_target(ctx);
        });
        desk.sync_editor(editor);
    }
}

fn setup(android:bool) -> (Desk,Page) {
    let mut desk = Desk::new(PathBuf::new(),android,None);
    desk.ppp = 1.;
    desk.close = true; // All of this synthetic dialog is UI, including its gaps.
    let mut page = Page::default();
    page.show(&mut desk,None);
    (desk,page)
}

fn ime(d:&mut Desk, action:ImeEvent) {
    d.event(Event::Ui(Ui::Ime(action)));
}

fn tap(d:&mut Desk, area:Rect, source:Source, release:Phase) {
    let pos = area.center() * d.ppp;
    for (time,phase) in [Phase::Down,release].into_iter().enumerate() {
        d.event(Event::Pointer(Pointer {
            id:1, phase, source, x:pos.x,y:pos.y,time_us:100+time as u64,
            buttons:1, pressure:0.8,tilt_x:0.,tilt_y:0.,azimuth:0.,
        }));
    }
}

#[test]
fn clipped_android_editor_cannot_reopen_itself_when_the_keyboard_retracts() {
    let (mut d, mut page) = setup(true);
    page.show(&mut d, Some(0));
    let token = d.ime.session;
    assert!(d.ime.accepts(token));
    d.requests.clear();
    // A field outside the clip rect produces no IME output even when
    // egui still owns focus. Simulate a window too short to reveal it.
    for offset in [410., 0., 410., 0.] {
        page.offset = offset;
        page.show(&mut d, None);
        assert!(!d.ime.active());
        assert!(!d.ime.accepts(token));
    }
    assert!(matches!(d.requests.as_slice(), [Request::Keyboard { session: 0, .. }]));
    tap(&mut d, page.areas[0], Source::Finger, Phase::Up);
    page.show(&mut d, None);
    assert!(d.ime.active());
    assert_ne!(token, d.ime.session);
}

#[test]
fn protected_row_stays_masked_and_focused_across_a_short_scroll_view() {
    let mut d = Desk::new(PathBuf::new(), true, None);
    d.ppp = 1.;
    let ctx = d.context.clone();
    let mut value = zeroize::Zeroizing::default();
    let mut frame = |d: &mut Desk, height: f32, focus: bool| {
        let mut raw = d.take_frame_input();
        raw.screen_rect = Some(Rect::from_min_size(Pos2::ZERO, vec2(560., height)));
        let mut target = None;
        let _ = ctx.run(raw, |ctx| {
            d.ime.begin(ctx, false);
            CentralPanel::default().show(ctx, |ui| {
                scroll_form().show(ui, |ui| {
                    ui.add_space(210.);
                    if focus {
                        let id = ui.make_persistent_id(("protected-input", "test-pair"));
                        ui.memory_mut(|m| m.request_focus(id));
                    }
                    d.ime.secret(ui, "test-pair", &mut value, "pair", 70);
                    ui.add_space(40.);
                });
            });
            target = editor_target(ctx);
        });
        d.sync_editor(target);
    };
    frame(&mut d, 360., true);
    let token = d.ime.session;
    assert!(d.ime.accepts(token));
    assert!(d.requests.iter().any(|r| matches!(r, Request::Keyboard { sensitive: true, .. })));
    d.requests.clear();
    ime(&mut d, ImeEvent::Preedit("synthetic".into()));
    for height in [145., 145., 360., 360.] {
        frame(&mut d, height, false);
        assert!(d.ime.accepts(token), "protected editor lost at height {height}");
        assert_eq!(d.ime.draft, "•");
        assert_eq!(d.ime.protected.active, d.ime.field);
        assert!(d.ime.area.unwrap().top() < height);
    }
    assert!(d.requests.iter().all(|r| matches!(r, Request::EditorLine { session, .. } if *session == token)));
    ime(&mut d, ImeEvent::Commit("1234".into()));
    frame(&mut d, 360., false);
    assert!(value.as_str() == "1234");
}

#[test]
fn keyboard_resize_keeps_the_moving_editor_and_its_composition() {
    let (mut d, mut page) = setup(true);
    page.show(&mut d, Some(0));
    let initial = d.ime.session;
    assert!(d.ime.accepts(initial));
    d.requests.clear();
    ime(&mut d, ImeEvent::Preedit("pin".into()));
    for offset in [120., 10., 75., 0.] {
        let old = page.areas[0];
        page.offset = offset;
        page.show(&mut d, None);
        assert!(!old.intersects(page.areas[0]));
        assert!(d.ime.accepts(initial));
        assert_eq!(d.ime.draft, "pin");
        assert!(d.requests.iter().any(|r| matches!(r, Request::EditorLine { session, height, .. }
            if *session == initial && *height > 0)));
        assert!(!d.requests.iter().any(|r| matches!(r, Request::Keyboard { .. })));
        d.requests.clear();
    }
    ime(&mut d, ImeEvent::Commit("拼".into()));
    page.show(&mut d, None);
    assert_eq!(page.fields[0], "拼");
}

#[test]
fn new_project_autofocus_is_desktop_only_and_tablet_tap_survives_insets() {
    for android in [true, false] {
        let mut d = Desk::new(PathBuf::new(), android, None);
        d.size = [960, 1280];
        d.ppp = 1.;
        d.new_project_dialog();
        let mut tick = 0;
        let mut frame = |d: &mut Desk| {
            tick += 16;
            let _ = d.run(std::time::Duration::from_millis(tick));
        };
        for _ in 0..4 { frame(&mut d); }
        let title = Id::new("new-project-title");
        if !android {
            assert_eq!(d.ime.field, Some(title));
            continue;
        }
        assert!(!d.ime.active());
        assert!(!d.requests.iter().any(|r| matches!(r, Request::Keyboard { .. })));
        let area = d.context.read_response(title).unwrap().rect;
        tap(&mut d, area, Source::Finger, Phase::Up);
        frame(&mut d);
        frame(&mut d);
        assert_eq!(d.ime.field, Some(title));
        let initial = d.ime.session;
        ime(&mut d, ImeEvent::Preedit("gong".into()));
        for height in [1024, 800, 720, 720, 800] {
            d.size[1] = height;
            frame(&mut d);
            assert!(d.ime.accepts(initial));
            assert_eq!(d.ime.draft, "gong");
        }
        assert_eq!(d.requests.iter().filter(|r| matches!(r, Request::Keyboard { .. })).count(), 1);
        d.event(Event::Back);
        d.size[1] = 1280;
        for _ in 0..3 { frame(&mut d); }
        assert!(d.projects.new_dialog.is_some());
        assert!(!d.ime.active());
        assert_eq!(d.requests.iter().filter(|r| matches!(r, Request::Keyboard { .. })).count(), 2);
    }
}

#[test]
fn preedit_never_mutates_text_and_final_candidate_replaces_the_selection_once() {
    let (mut d, mut page) = setup(true);
    page.fields[0] = "selected".into();
    page.show(&mut d,Some(0));
    assert!(d.ime.active());
    for pressed in [true,false] {
        d.event(Event::Ui(Ui::Key {
            key:Key::A, physical_key:None,pressed,repeat:false,
            modifiers:egui::Modifiers {ctrl:true,command:true,..Default::default()},
        }));
    }
    page.show(&mut d,None);
    ime(&mut d,ImeEvent::Enabled);
    for draft in ["z","zh","zhong"] {
        ime(&mut d,ImeEvent::Preedit(draft.to_owned()));
        page.show(&mut d,None);
        assert_eq!(page.fields[0],"selected");
    }
    ime(&mut d,ImeEvent::Preedit(String::new()));
    ime(&mut d,ImeEvent::Commit("中".into()));
    ime(&mut d,ImeEvent::Disabled);
    page.show(&mut d,None);
    assert_eq!(page.fields[0],"中");
    ime(&mut d,ImeEvent::Preedit("wen".into()));
    ime(&mut d,ImeEvent::Disabled);
    page.show(&mut d,None);
    assert_eq!(page.fields[0],"中");
}

#[test]
fn commit_before_tapping_a_new_field_lands_in_the_previous_field() {
    let (mut d,mut page) = setup(true);
    page.show(&mut d,Some(0));
    let first = d.ime.session;
    assert!(d.ime.accepts(first));
    ime(&mut d,ImeEvent::Commit("甲".into()));
    tap(&mut d,page.areas[1],Source::Finger,Phase::Up);
    assert!(!d.ime.accepts(first));
    page.show(&mut d,None);
    assert_eq!(page.fields[0],"甲");
    assert_eq!(page.fields[1],"");
    page.show(&mut d,None);
    assert!(d.ime.active());
    assert!(!d.ime.accepts(first));
    ime(&mut d,ImeEvent::Commit("乙".into()));
    page.show(&mut d,None);
    assert_eq!(page.fields[1],"乙");
}

#[test]
fn back_releases_editor_without_dismissing_the_dialog_or_committing_pinyin() {
    let (mut d,mut page) = setup(true);
    page.show(&mut d,Some(0));
    ime(&mut d,ImeEvent::Preedit("pin".into()));
    d.event(Event::Back);
    assert!(d.close);
    page.show(&mut d,None);
    assert!(!d.ime.active());
    assert_eq!(page.fields[0],"");
    assert!(page.lost[0]);
    assert!(d.requests.iter().any(|r|matches!(r,Request::Keyboard{session:0,..})));
}

#[test]
fn newlines_respect_one_and_multiple_lines_and_real_cursor_coordinates() {
    let (mut d,mut page) = setup(false);
    page.show(&mut d,Some(1));
    assert!(d.requests.iter().any(|r|matches!(r,Request::Keyboard{session,caret,..}
        if *session>0 && caret[2]>=1 && caret[3]>1)));
    ime(&mut d,ImeEvent::Commit("\r\n".into()));
    page.show(&mut d,None);
    assert_eq!(page.fields[1],"\n");
    page.show(&mut d,Some(0));
    ime(&mut d,ImeEvent::Commit("\n".into()));
    page.show(&mut d,None);
    assert!(!d.ime.active());
    assert_eq!(page.fields[0],"");
    assert_eq!(caret_rect(Rect::from_min_size(pos2(15.,28.),vec2(0.,17.)),2.), [30,56,1,34]);
}

#[test]
fn real_focus_and_graphics_recreation_never_reuse_the_old_editor_token() {
    let (mut d,mut page) = setup(true);
    page.show(&mut d,Some(2));
    assert!(!d.ime.active());
    page.show(&mut d,Some(1));
    let token = d.ime.session;
    assert!(d.ime.accepts(token));
    d.event(Event::Focus(false));
    assert!(!d.ime.accepts(token));
    d.reset_graphics();
    d.event(Event::Focus(true));
    page.show(&mut d,None);
    assert!(d.ime.active());
    assert!(!d.ime.accepts(token));
    d.event(Event::Pause);
    assert!(!d.ime.active());
    d.event(Event::Resume);
    page.show(&mut d,None);
    assert!(d.ime.active());
}

#[test]
fn cancelled_or_interrupted_ui_contacts_never_click_a_button() {
    let (mut d,mut page) = setup(true);
    for source in [Source::Pen, Source::Finger, Source::Mouse] {
        tap(&mut d,page.areas[2],source,Phase::Cancel);
        page.show(&mut d,None);
        assert_eq!(page.taps,[0,0]);
        let pos = page.areas[2].center();
        d.event(Event::Pointer(Pointer {
            id:2,phase:Phase::Down,source,x:pos.x,y:pos.y,time_us:201,
            buttons:1,pressure:0.6,tilt_x:0.,tilt_y:0.,azimuth:0.,
        }));
        page.show(&mut d,None);
        d.event(Event::Interrupted);
        page.show(&mut d,None);
        assert_eq!(page.taps,[0,0]);
    }
}

#[test]
fn a_tool_switch_releases_the_editor_and_shortcuts_resume() {
    let (mut d,mut page) = setup(false);
    d.close = false;
    page.show(&mut d,Some(0));
    assert!(d.ime.active());
    assert!(!d.shortcut_key("KeyE", true, false, egui::Modifiers::default()));
    assert_eq!(d.tool,mousedraw_canvas::Tool::Brush);
    d.select_tool(mousedraw_canvas::Tool::Smudge);
    page.show(&mut d,None);
    assert!(!d.ime.active());
    assert!(page.lost[0]);
    assert!(d.shortcut_key("KeyE", true, false, egui::Modifiers::default()));
    assert_eq!(d.tool,mousedraw_canvas::Tool::Eraser);
}

#[test]
fn same_field_retap_reopens_a_hidden_keyboard_and_retires_an_old_candidate() {
    let (mut d,mut page) = setup(true);
    page.show(&mut d,Some(1));
    let token = d.ime.session;
    d.requests.clear();
    d.editor_press(page.areas[1].center());
    page.show(&mut d,None);
    assert!(d.requests.iter().any(|r|matches!(r,Request::Keyboard{session,..} if *session == token)));
    ime(&mut d,ImeEvent::Preedit("zao".into()));
    d.editor_press(page.areas[1].center());
    assert!(!d.ime.accepts(token));
    page.show(&mut d,None);
    assert!(d.ime.active() && !d.ime.accepts(token));
    assert_eq!(page.fields[1],"");
}

#[test]
fn scoped_editor_actions_cannot_mutate_a_new_field_or_trigger_tools() {
    let mut app = App::new(PathBuf::new(),true,None);
    let mut page = Page::default();
    page.show(&mut app.desk,Some(0));
    let old = app.desk.ime.session;
    page.show(&mut app.desk,Some(1));
    let current = app.desk.ime.session;
    assert!(app.accepts_editor(current));
    assert!(!app.accepts_editor(old));
    app.editor_strokes(old, Key::Enter, egui::Modifiers::default(), 1);
    app.editor_strokes(current, Key::Enter, egui::Modifiers::default(), 257);
    assert!(app.desk.raw.events.is_empty());
    app.editor_strokes(current, Key::Enter, egui::Modifiers::default(), 2);
    assert_eq!(app.desk.raw.events.len(),4);
    page.show(&mut app.desk,None);
    assert_eq!(page.fields[1],"\n\n");
    assert_eq!(app.desk.tool,mousedraw_canvas::Tool::Brush);
}

#[test]
fn two_controls_tapped_before_a_frame_are_hit_tested_separately() {
    for (mobile,source) in [(true,Source::Finger),(false,Source::Mouse)] {
        let (mut d,mut page) = setup(mobile);
        tap(&mut d,page.areas[2],source,Phase::Up);
        tap(&mut d,page.areas[3],source,Phase::Up);
        page.show(&mut d,None);
        assert_eq!(page.taps,[1,0]);
        page.show(&mut d,None);
        assert_eq!(page.taps,[1,1]);
        assert!(d.raw.events.is_empty());
    }
}

fn masked_frame(d:&mut Desk, field:&mut zeroize::Zeroizing<String>, focus:bool) {
    let ctx = d.context.clone();
    let mut raw = d.take_frame_input();
    raw.screen_rect = Some(Rect::from_min_size(Pos2::ZERO,vec2(460.,220.)));
    let delay = d.ime.delay_blur(&raw);
    let mut editor = None;
    let out = ctx.run(raw,|ctx| {
        d.ime.begin(ctx,delay);
        CentralPanel::default().show(ctx,|ui| {
            if focus {
                let id = ui.make_persistent_id(("protected-input","synthetic"));
                ui.memory_mut(|m| m.request_focus(id));
            }
            d.ime.secret(ui,"synthetic",field,"masked",32);
        });
        d.ime.draw(ctx);
        editor = editor_target(ctx);
    });
    assert!(!out.platform_output.commands.iter()
        .any(|command| matches!(command,egui::OutputCommand::CopyText(_))));
    d.sync_editor(editor);
}

#[test]
fn protected_inputs_send_only_masks_to_egui_and_skip_surface_restoration() {
    let mut d = Desk::new(PathBuf::new(),true,None);
    let mut value = zeroize::Zeroizing::default();
    masked_frame(&mut d,&mut value,true);
    assert!(d.ime.active());
    assert!(d.ime.focused_id(&d.context).is_none());
    assert!(d.requests.iter().any(|r| matches!(r,Request::Keyboard{sensitive:true,..})));
    ime(&mut d,ImeEvent::Preedit("fictional".into()));
    assert_eq!(d.ime.draft, "•");
    masked_frame(&mut d,&mut value,false);
    assert!(value.is_empty());
    ime(&mut d,ImeEvent::Commit("甲乙".into()));
    d.event(Event::Paste("X".into()));
    d.event(Event::Ui(Ui::Text("Y".into())));
    assert_eq!(d.raw.events.len(),3);
    assert!(d.raw.events.iter().all(|ev|matches!(ev,Ui::Text(t) if t.chars().all(|c|c=='•'))));
    masked_frame(&mut d,&mut value,false);
    assert!(value.as_str()=="甲乙XY");
    d.event(Event::Ui(Ui::Key {
        key:Key::A, physical_key:None,pressed:true,repeat:false,
        modifiers:egui::Modifiers {ctrl:true,command:true,..Default::default()},
    }));
    d.event(Event::Ui(Ui::Copy));
    masked_frame(&mut d,&mut value,false);
    assert!(value.as_str()=="甲乙XY");
    d.reset_graphics();
    masked_frame(&mut d,&mut value,false);
    assert!(!d.ime.active());
}

#[test]
fn protected_input_rejects_multiline_paste_and_oversized_replacement() {
    let mut d = Desk::new(PathBuf::new(),false,None);
    let mut value = zeroize::Zeroizing::new(String::from("synthetic"));
    masked_frame(&mut d,&mut value,true);
    d.event(Event::Paste("line\nbreak".into()));
    d.event(Event::Ui(Ui::Paste("x".repeat(33))));
    assert!(d.raw.events.is_empty());
    masked_frame(&mut d,&mut value,false);
    assert!(value.as_str()=="synthetic");
    d.event(Event::Focus(false));
    assert!(d.ime.focused_id(&d.context).is_none());
}
