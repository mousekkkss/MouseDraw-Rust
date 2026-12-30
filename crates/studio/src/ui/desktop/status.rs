//! The footer shares commands with the menus, including their commit guards.
use super::*;
use egui::{CursorIcon, FontId, Id};

fn id(name: &str) -> Id {
    Id::new(("desktop-status", name))
}

fn measure(ui: &Ui, text: &str) -> f32 {
    ui.painter().layout_no_wrap(text.into(), FontId::proportional(12.), color(ui).sub)
        .size().x.ceil() + 10.
}

fn hit(ui: &Ui, name: &str, r: Rect, text: &str, ink: C, tip: &str, enabled: bool) -> bool {
    if !r.is_positive() { return false; }
    let sense = if enabled { Sense::click() } else { Sense::hover() };
    let response = ui.interact(r, id(name), sense);
    if enabled && response.hovered() {
        ui.painter().rect_filled(r, 4., color(ui).hover);
        ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
    }
    center(ui, r, text, 12., ink);
    response.on_hover_text(tip).clicked() && enabled
}

impl Desk {
    pub(in crate::ui) fn status_fields(&mut self, ui: &Ui, r: Rect) {
        if r.width() < 1. { return; }
        let c = color(ui);
        let critical = if ui.visuals().dark_mode { C::from_rgb(255, 136, 143) }
            else { C::from_rgb(177, 39, 52) };
        let y = r.center().y - 12.;
        let doc = self.editor.doc();
        let dimensions = format!("{} × {} px", doc.width, doc.height);
        let width = measure(ui, &dimensions);
        let dpi = format!("{:.0} DPI", doc.dpi);
        let bits = if doc.depth == Depth::Eight { "RGB / 8 位" } else { "RGB / 16 位" };
        let project = &self.projects.current;
        let state = project.status(self.editor.unsaved());
        let busy = project.io.writing();
        let error = project.io.failed.as_deref();
        let title = match error {
            Some(err) => format!("{err} · 单击重试保存"),
            None if busy => "正在保存工程".into(),
            None => "保存工程  Ctrl+S".into(),
        };
        // Keep the exit from a special editing mode reachable even on a narrow
        // desktop. Long user supplied channel names never displace the controls.
        let mode = if self.selections.quick_active() {
            Some((204, "快速蒙版".into(), "确认快速蒙版并返回".to_owned()))
        } else if let Some(name) = self.channel_status() {
            Some((361, format!("{name} · 返回 RGB"), format!("{name} · 返回 RGB  Ctrl+2")))
        } else if doc.edit_mask {
            Some((130, "蒙版".into(), "返回图层像素".to_owned()))
        } else { None };
        let mut command = None;
        let mut x = r.left();
        let mut end = r.right();
        let save = measure(ui, state).max(62.);
        if let Some((code, text, tip)) = mode {
            let max = (r.width() - save - 6.).max(0.);
            let width = measure(ui, &text);
            let short = match code { 361 => "返回 RGB", 204 => "快速蒙版", _ => "蒙版" };
            let name = if width > max.min(184.) { short } else { &text };
            let w = measure(ui, name).min(max);
            if w >= 26. {
                end -= w;
                if hit(ui, "mode", cell(end, y, w, 24.), name, critical, &tip, self.command_available(code)) {
                    command = Some(code);
                }
                end -= 6.;
            }
        }
        let field = |x, w| cell(x, y, w, 24.);
        if end - x >= save + width + 9. {
            if hit(ui, "size", field(x, width), &dimensions, c.sub,
                "图像大小  Ctrl+Alt+I", self.command_available(60)) {
                command = Some(60);
            }
            x += width + 4.;
            rule(ui, x, r, 13.);
            x += 5.;
        }
        if ui.ctx().screen_rect().width() >= 920. {
            let sizes = [measure(ui, &dpi), measure(ui, bits)];
            if end - x >= save + sizes.iter().sum::<f32>() + 18. {
                for (text, w) in [dpi.as_str(), bits].into_iter().zip(sizes) {
                    center(ui, field(x, w), text, 12., c.sub);
                    x += w + 4.;
                    rule(ui, x, r, 13.);
                    x += 5.;
                }
            }
        }
        let w = save.min(end - x);
        let ink = if error.is_some() { critical } else { c.sub };
        if hit(ui, "save", field(x, w), state, ink, &title, !busy && self.command_available(6)) {
            command = Some(6);
        }
        x += w + 9.;
        if !self.message.is_empty() && end - x > 32. {
            let info = field(x, end - x);
            label(ui, info, &self.message, 12., c.accent);
            ui.interact(info, id("message"), Sense::hover()).on_hover_text(&self.message);
        }
        if let Some(code) = command {
            self.run_command(code);
        }
    }
}
