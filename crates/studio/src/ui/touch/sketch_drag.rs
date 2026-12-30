//! Immediate adjustments and a delayed header lift share the same six
//! controls. Only visual feedback uses wall time. Gesture ownership follows
//! the original packet timestamps even if rendering has fallen behind.
use super::*;
use std::time::Duration;

pub(super) struct SketchGeometry {
    pub(super) size: Vec2,
    pub(super) tiny: bool,
    pub(super) home: Rect,
    pub(super) menu: Rect,
    pub(super) quick: Rect,
    screen: Rect,
    obstacles: [Rect; 6],
}

impl SketchGeometry {
    pub(super) fn popup_bounds(&self) -> Rect {
        let [_, _, quick, rail, tabs, panel] = self.obstacles;
        let mut bounds = self.screen;
        // Prioritise the document margins, visible layer rail and detached
        // tools. Keep room for the short controls even in split screen.
        for (zone, minimum) in [(panel, 258.), (rail, 246.), (quick, 364.)] {
            if !zone.is_positive() || !bounds.intersects(zone) { continue; }
            if zone.center().x < self.screen.center().x {
                if bounds.right() - zone.right() >= minimum {
                    bounds.min.x = bounds.left().max(zone.right() + 2.);
                }
            } else if zone.left() - bounds.left() >= minimum {
                bounds.max.x = bounds.right().min(zone.left() - 2.);
            }
        }
        if tabs.is_positive() && bounds.bottom() - tabs.bottom() > 232. {
            bounds.min.y = tabs.bottom();
        }
        bounds
    }

    fn clear(&self, p: Pos2) -> bool {
        let bar = Rect::from_min_size(p, self.size).expand(1.);
        self.obstacles.iter().all(|zone| !bar.intersects(*zone))
    }

    pub(super) fn place(&self, desired: Pos2) -> Pos2 {
        let low = self.screen.min;
        let high = low + (self.screen.size() - self.size).max(Vec2::ZERO);
        let mut p = desired.clamp(low, high);
        if p.y < self.home.bottom() + 2. {
            let x0 = self.home.right() + 2.;
            let x1 = self.menu.left() - self.size.x - 2.;
            if x0 <= x1 { p.x = p.x.clamp(x0, x1); }
        }
        if self.clear(p) { return p; }

        // Only a collision needs a search. A nearest feasible point lies
        // on a screen/obstacle edge or directly above or beside the pointer.
        let mut xs = [0.; 15];
        let mut ys = [0.; 15];
        xs[..3].copy_from_slice(&[p.x, low.x, high.x]);
        ys[..3].copy_from_slice(&[p.y, low.y, high.y]);
        let mut n = 3;
        for zone in self.obstacles.iter().filter(|z| z.is_positive()) {
            xs[n] = zone.left() - self.size.x - 2.;
            xs[n + 1] = zone.right() + 2.;
            ys[n] = zone.top() - self.size.y - 2.;
            ys[n + 1] = zone.bottom() + 2.;
            n += 2;
        }
        let mut best = p;
        let mut score = f32::INFINITY;
        for &y in &ys[..n] {
            if y < low.y || y > high.y { continue; }
            for &x in &xs[..n] {
                if x < low.x || x > high.x { continue; }
                let q = pos2(x, y);
                let cost = (q - p).length_sq();
                if cost < score && self.clear(q) {
                    best = q;
                    score = cost;
                }
            }
        }
        if !score.is_finite() {
            // A transient side panel can occupy every possible floating
            // position. Keep the top buttons usable until it closes.
            let x0 = self.home.right() + 2.;
            let x1 = self.menu.left() - self.size.x - 2.;
            if x0 <= x1 { best = pos2(p.x.clamp(x0, x1), low.y); }
        }
        best
    }
}

impl Desk {
    pub(in crate::ui) fn sketch_menu_space(&self, s: Rect) -> Rect {
        self.sketch_geometry(s).popup_bounds()
    }

    pub(super) fn sketch_geometry(&self, s: Rect) -> SketchGeometry {
        let win = self.shell.window_width();
        let size = sketch_size(s, win);
        let available = s.width() - win;
        let tiny = available < 465.;
        let group = if tiny { 36. } else if available - size.x < 278. {
            (available - size.x - 64.).clamp(144., 168.)
        } else { 188. };
        let home = cell(s.left() + if tiny { 0. } else { 7. }, s.top() + 2.,
            if tiny { 36. } else { 48. }, 48.);
        let menu = cell(s.right() - win - group - if tiny { 1. } else { 5. }, s.top() + 2., group, 48.);
        let side = self.controls.left_handed;
        let wide = self.shell.tool_window;
        let qw = if wide { 208. } else { 28. };
        let quick = cell(if side { s.right() - qw } else { s.left() },
            s.top() + (s.height() * 0.64 - 17.).max(57.), qw, if wide { 46. } else { 85. });
        let rail = if self.shell.options.rail && self.shell.layer_strip && !self.panel
            && !self.shell.palette && !self.brush_open
        {
            let w = if s.width() < 580. { 54. } else { 69. };
            let h = (55. + (self.editor.doc().layers.len() + 1) as f32 * (w - 3.))
                .min((s.height() - 65.).max(42.));
            cell(if side { s.left() } else { s.right() - w }, s.top() + 54., w, h)
        } else { Rect::NOTHING };
        let tabs = if self.projects.tabs.is_empty() { Rect::NOTHING } else {
            let w = ((self.projects.tabs.len() + 1) as f32 * 158. + 99.)
                .min((s.width() - 150.).max(134.));
            cell(s.center().x - w * 0.5, s.top() + 61., w, 34.)
        };
        let actions = Rect::from_min_max(menu.min, pos2(s.right(), menu.bottom()));
        let panel = self.ai.dock_bounds().unwrap_or(Rect::NOTHING);
        SketchGeometry { size, screen: s, tiny, home, menu, quick,
            obstacles: [home, actions, quick, rail, tabs, panel] }
    }

    pub(crate) fn sketch_drop(&self, s: Rect, size: Vec2, mut pos: Pos2, done: bool) -> Pos2 {
        if pos.x <= s.left() + 12. { pos.x = s.left(); }
        if pos.y <= s.top() + 18. {
            pos.y = s.top();
        } else if pos.y + size.y >= s.bottom() - 12. {
            pos.y = s.bottom() - size.y;
        }
        // During motion, positioning runs once per frame instead of once
        // per input sample. Only a completed drop commits the clamped point.
        if done { self.sketch_geometry(s).place(pos) } else { pos }
    }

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

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    fn tablet() -> Desk {
        let mut d = Desk::new(Default::default(), true, None);
        d.gallery.open = false;
        d.choose_layout(Mode::Sketch);
        d.shell.layer_strip = true;
        d.shell.options.rail = true;
        d.panel = false;
        d.ppp = 2.;
        d
    }

    #[test]
    fn popup_space_reserves_project_tabs_and_an_open_side_panel() {
        let d = tablet();
        let s = cell(0., 0., 1280., 800.);
        let mut g = d.sketch_geometry(s);
        g.obstacles[4] = cell(360., 61., 550., 34.);
        for dock in [cell(0., 0., 350., 800.), cell(930., 0., 350., 800.)] {
            g.obstacles[5] = dock;
            let r = g.popup_bounds();
            assert!(!r.intersects(dock));
            assert!(r.top() >= 95. && r.width() >= 344. && s.contains_rect(r));
        }
    }

    #[test]
    fn header_stays_between_home_and_commands_at_the_menu_breakpoints() {
        let mut d = tablet();
        for width in [320, 384, 464, 465, 470, 480, 499, 512, 523, 524, 570, 720, 752, 768, 860, 1280] {
            d.size = [width * 2, 1500];
            for _ in 0..3 { let _ = d.run(Duration::from_secs_f64(d.now + 0.016)); }
            let screen = d.context.screen_rect();
            let geometry = d.sketch_geometry(screen);
            let bar = d.shell.hot.unwrap().toolbar;
            assert!(screen.contains_rect(bar), "width {width} {bar:?}");
            assert_eq!(bar.top(), screen.top());
            assert!(bar.left() > geometry.home.right() && bar.right() < geometry.menu.left(),
                "width {width} {bar:?} {:?}", geometry.menu);
            assert_eq!(geometry.tiny, width < 465);
            if !geometry.tiny { assert!(geometry.menu.width() >= 144.); }
            assert!(d.shell.options.header.is_none());
        }
    }

    #[test]
    fn snapping_keeps_both_handed_layouts_clear_and_temporary_panels_do_not_rewrite_position() {
        let mut d = tablet();
        let s = Rect::from_min_size(Pos2::ZERO, vec2(1280., 800.));
        let size = d.sketch_geometry(s).size;
        for side in [false, true] {
            d.controls.left_handed = side;
            d.shell.tool_window = true;
            let prefs = Some([if side { 0. } else { 1. }, 0.18]);
            d.shell.options.header = prefs;
            let mut layout = d.sketch_geometry(s);
            let at = position(prefs, s.min, s, size);
            assert!(!layout.clear(at));
            assert!(layout.clear(layout.place(at)));
            let quick = layout.quick.center() - size * 0.5;
            assert!(layout.clear(layout.place(quick)));
            layout.obstacles[4] = cell(360., 61., 550., 34.);
            layout.obstacles[5] = cell(980., 54., 300., 746.);
            for desired in [pos2(403., 65.), pos2(1090., 164.), pos2(2., 9.)] {
                assert!(layout.clear(layout.place(desired)));
            }
            d.shell.layer_strip = false;
            assert_eq!(d.sketch_geometry(s).place(at), at);
            assert_eq!(d.shell.options.header, prefs);
            d.shell.layer_strip = true;
        }
        let top = d.sketch_drop(s, size, pos2(8., 15.), true);
        assert_eq!(top.y, 0.);
        assert!(top.x > d.sketch_geometry(s).home.right());
        assert_eq!(d.sketch_drop(s, size, pos2(8., 327.), true).x, 0.);
        assert_eq!(d.sketch_drop(s, size, pos2(190., 740.), true).y, 800. - size.y);
    }
}
