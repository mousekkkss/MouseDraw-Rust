//! Immediate adjustments and a delayed header lift share the same six
//! controls. Only visual feedback uses wall time. Gesture ownership follows
//! the original packet timestamps even if rendering has fallen behind.
use super::*;
use std::time::Duration;

impl Desk {
    pub(super) fn sketch_lift_feedback(&self, ctx: &Context, bar: Rect, screen: Rect) {
        let moving = self.input.swatch.as_ref().is_some_and(|s| s.moving_header());
        let hint = self.input.brush_buttons.sketch_button_hint()
            .or_else(|| self.shell.adjust.sketch_dial_hint())
            .or_else(|| self.input.swatch.as_ref().and_then(|s| s.sketch_hint()));
        if !moving && hint.is_none() { return; }
        if let Some((started, _)) = hint {
            let wait = Duration::from_millis(400).saturating_sub(started.elapsed());
            if !wait.is_zero() {
                ctx.request_repaint_after(wait);
                return;
            }
        }
        let c = Chrome::from_visuals(&ctx.style().visuals);
        let p = ctx.layer_painter(egui::LayerId::new(egui::Order::Tooltip,
            egui::Id::new("sketch-toolbar-lift")));
        p.rect_stroke(bar.shrink(1.), 9., Stroke::new(1.5, c.accent), StrokeKind::Inside);
        if let Some((_, title)) = hint {
            let size = vec2(168., 34.);
            let y = if bar.bottom() + size.y + 9. <= screen.bottom() {
                bar.bottom() + 8.
            } else {
                bar.top() - size.y - 8.
            };
            let pos = position(None, pos2(bar.center().x - size.x * 0.5, y), screen, size);
            let r = Rect::from_min_size(pos, size);
            p.rect(r, 8., c.mist, Stroke::new(1., c.edge), StrokeKind::Inside);
            p.text(r.center(), egui::Align2::CENTER_CENTER, format!("{title} · 拖动工具栏"),
                egui::FontId::proportional(12.), c.text);
        }
    }
}
