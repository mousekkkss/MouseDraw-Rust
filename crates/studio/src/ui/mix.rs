//! Quick smudge transport settings for the desktop and tablet tool strips.
//! The light sketch colour disc retains its dedicated full editor shortcut.
use super::*;
use mousedraw_canvas::Brush;

fn key(name: &str) -> egui::Id {
    egui::Id::new(("smudge-mixture", name))
}

fn tool(ui: &mut Ui, bounds: Rect, name: &str, icon: Icon, active: bool) -> egui::Response {
    let c = color(ui);
    let hit = ui.interact(bounds, key(name), Sense::click());
    let ink = if active {
        ui.painter().rect_filled(bounds, 5., c.selected);
        c.accent
    } else if hit.hovered() {
        ui.painter().rect_filled(bounds, 5., c.hover);
        c.text
    } else { c.sub };
    glyph(ui, bounds, icon, if bounds.height() > 36. { 21. } else { 17. }, ink);
    hit.on_hover_text(name)
}

pub(super) fn button(ui: &mut Ui, bounds: Rect, brush: &mut Brush) -> bool {
    #[cfg(test)]
    ui.data_mut(|d| d.insert_temp(egui::Id::new(("menu-test", "涂抹混合")), (0_u64, bounds)));
    let popup_id = ui.make_persistent_id("quick-smudge");
    let active = ui.memory(|m| m.is_popup_open(popup_id));
    let trigger = tool(ui, bounds, "涂抹混合", Icon::SlidersHorizontal, active);
    popup(ui, "quick-smudge", &trigger, |ui| {
        let width = (ui.ctx().screen_rect().width() - 38.).clamp(220., 302.);
        ui.set_width(width);
        let touch = bounds.height() > 36.;
        let side = if touch { 42. } else { 32. };
        let (_, row) = ui.allocate_space(vec2(width, side));
        let close = cell(row.right() - side, row.top(), side, side);
        let reset = close.translate(vec2(-side - 4., 0.));
        let c = color(ui);
        label(ui, cell(row.left() + 6., row.top(), width - side * 2. - 12., side),
            "涂抹混合", 14., c.text);
        if tool(ui, reset, "重置混合", Icon::RotateCcw, false).clicked() {
            brush.smudge_blur = 0.;
            brush.drag = 0.5;
            brush.set_smudge_flow(1.);
            brush.sample_lower = false;
        }
        if tool(ui, close, "关闭混合", Icon::X, false).clicked() {
            ui.memory_mut(|m| m.close_popup());
        }
        ui.separator();
        rows(ui, brush, width, side);
    });
    trigger.clicked()
}

pub(super) fn rows(ui: &mut Ui, brush: &mut Brush, width: f32, side: f32) {
    let mut flow = brush.smudge_flow();
    for (title, value) in [
        ("模糊", &mut brush.smudge_blur),
        ("拉色", &mut brush.drag),
        ("流动", &mut flow),
    ] {
        let (_, row) = ui.allocate_space(vec2(width, side.max(36.)));
        let area = row.shrink2(vec2(6., 0.));
        control(ui, area, title, value, (0., 1.), "%", false);
    }
    if flow != brush.smudge_flow() {
        brush.set_smudge_flow(flow);
    }
    let c = color(ui);
    let (_, row) = ui.allocate_space(vec2(width, side));
    let check = ui.interact(row, key("采样可见下层"), Sense::click());
    if check.clicked() { brush.sample_lower = !brush.sample_lower; }
    if check.hovered() { ui.painter().rect_filled(row, 4., c.hover); }
    let box_rect = cell(row.left() + 7., row.center().y - 8., 16., 16.);
    ui.painter().rect(box_rect, 3.,
        if brush.sample_lower { c.accent } else { c.field },
        Stroke::new(1., c.edge), StrokeKind::Inside);
    if brush.sample_lower { glyph(ui, box_rect, Icon::Check, 13., c.sheet); }
    label(ui, cell(row.left() + 31., row.top(), width - 36., side),
        "采样可见下层", 13., c.text);
}
