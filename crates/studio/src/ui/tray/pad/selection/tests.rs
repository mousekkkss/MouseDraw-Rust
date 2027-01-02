use super::*;

fn show(d: &mut Desk, body: Rect, category: usize) {
    let ctx = d.context.clone();
    for _ in 0..3 {
        let _ = ctx.run(Default::default(), |ctx| {
            egui::CentralPanel::default().show(ctx, |ui| {
                let mut panel = section(ui, "selection-panel-test", body);
                d.selection_body(&mut panel, category);
            });
        });
    }
}

#[test]
fn tool_grid_uses_three_columns_and_the_original_commands() {
    let mut d = Desk::new(Default::default(), true, None);
    let before = d.editor.revision();
    let body = cell(20.,20.,292.,460.);
    show(&mut d,body,0);
    let mut last = None::<Rect>;
    for (i,(code,_)) in TOOLS.into_iter().enumerate() {
        let slot = strip::SELECT.iter().position(|&v|v==code).unwrap();
        let hit = d.context.read_response(Id::new(("touch-grid","创建选区",slot))).unwrap();
        let r = hit.interact_rect;
        assert!(body.contains_rect(r) && r.width()>63. && r.height()>60.);
        if let Some(prev) = last {
            if i%3 == 0 {
                assert!(r.center().y > prev.bottom() && r.left() < prev.left());
            } else {
                assert!(r.center().x > prev.right() && (r.top()-prev.top()).abs()<1.);
            }
        }
        last=Some(r);
    }
    assert_eq!(d.editor.revision(),before);
}

#[test]
fn selection_source_and_footer_stay_visible_above_and_below_each_page() {
    let mut d = Desk::new(Default::default(), true, None);
    for (width,height) in [(190.,135.),(292.,460.)] {
        let body = cell(20.,20.,width,height);
        for (category,first) in [0u16,271,171,184,196,415].into_iter().enumerate() {
            show(&mut d,body,category);
            let hit = |id| d.context.read_response(id).unwrap().interact_rect;
            let source=hit(Id::new(("pad-selection-source",1usize)));
            let content=hit(if first==0 {Id::new(("touch-grid","创建选区",0usize))}
                else {Id::new(("pad-action",first))});
            assert!(source.is_positive() && content.is_positive() && body.contains_rect(source));
            assert!(content.top() >= source.bottom());
            for (code,_) in FOOTER {
                let button=hit(Id::new(("pad-action",code)));
                assert!(button.is_positive() && body.contains_rect(button));
                assert!(button.top() >= content.bottom());
            }
        }
    }
}
