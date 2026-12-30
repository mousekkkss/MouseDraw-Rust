use super::*;
use crate::shell::{Mode, anchor, position};
use egui::{Area, StrokeKind, Vec2};
impl Desk {
    // A temporary split-screen or DPI change must not overwrite the user's
    // chosen workspace, pinned state, dimensions or detached coordinates.
    pub(crate) fn desktop_overlay(&self) -> bool {
        let screen=self.context.screen_rect();
        self.shell.options.overlay || screen.width()<=740.&&(screen.width()>=screen.height()||screen.height()<520.)
    }
    fn temporary_width(screen:Rect)->f32{
        298_f32.min((screen.width()-65.).max(1.))
    }
    pub(crate) fn fitted_desktop(&self,view:Rect)->Rect{
        if !self.panel||!self.shell.options.rail||self.shell.options.overlay||!self.desktop_overlay(){
            return view;
        }
        let screen=self.context.screen_rect();
        let offset=Self::temporary_width(screen)+12.;
        let mut free=view;
        if self.controls.left_handed {
            free.min.x=free.min.x.max(screen.left()+offset);
        }else{
            free.max.x=free.max.x.min(screen.right()-offset);
        }
        if free.width()>=105. {free} else {view}
    }
    pub(crate) fn dock_windows(&mut self, ctx: &Context, mode: Mode) {
        let screen = ctx.screen_rect();
        // Resolve against the real dock before borrowing its panels. The
        // replacement dock does not know the expanded rail or pinned state.
        let strip=mode==Mode::Sketch&&self.sketch_show_strip(screen);
        let color_rect=if mode==Mode::Sketch && self.shell.palette {
            self.sketch_color_rect(screen)
        }else{None};
        let mut dock = std::mem::take(&mut self.dock);
        let c = Chrome::from_visuals(&ctx.style().visuals);
        let mut panel = dock.panel_rect.unwrap_or_else(|| {
            cell(
                screen.right() - 24.,
                screen.top() + 60.,
                22.,
                screen.height() - 60.,
            )
        });
        if self.shell.options.rail {
            if self.panel && (mode != Mode::Desktop || self.desktop_overlay()) {
                panel = dock.overlay(ctx, self, mode, c);
            } else if strip {
                dock.layers.strip(ctx, self, c,&mut dock.pending);
            }
        }
        dock.colors.palette(ctx, self, &mut dock.layout.colors,color_rect);
        if !self.side_docked() {
            dock.colors.editor(ctx, self, panel, c);
        }
        dock.layers.options(ctx, self);
        self.finish_dock(dock);
        self.desktop_palette(ctx, panel, c);
    }
}
impl Dock {
    fn overlay(&mut self, ctx: &Context, d: &mut Desk, mode: Mode, c: Chrome) -> Rect {
        let s = ctx.screen_rect();
        let compact=if d.pad_strip_available(){
            let bounds=d.pad_strip_rect(s);
            if bounds.height()>=166. && bounds.width()>=48.{
                if d.pad_layer_strip(){
                    self.layers.pad_strip(ctx,d,bounds,c,&mut self.pending);
                    return bounds;
                }
                true
            }else{false}
        }else{false};
        let small = mode != Mode::Desktop;
        let temporary=!small && !d.shell.options.overlay && d.desktop_overlay();
        let pad = small && d.shell.options.dock.is_none();
        let side = d.controls.left_handed;
        let top = if temporary {
            d.view.rect.top().min((s.height()-200.).max(0.))
        } else if pad {
            if s.height() < 495. { 54. } else { 67. }
        } else {
            110.
        };
        let width = if temporary {
            Desk::temporary_width(s)
        } else if pad {
            358.
        } else {
            d.shell.options.dock_size[0]
        };
        let height = if temporary {
            (d.view.rect.bottom()-top-3.).max(165.)
        } else if pad {
            (s.height() - top - 14.).max(165.)
        } else {
            d.shell.options.dock_size[1]
        };
        let size = vec2(width, height).min((s.size() - vec2(12., 12.)).max(Vec2::splat(1.)));
        let origin = pos2(if side { 12. } else { s.right() - size.x - 12. }, top);
        let pos = position(if temporary{None}else{d.shell.options.dock}, origin, s, size);
        let mut bounds = Rect::from_min_size(pos, size);
        Area::new("detached-panels".into())
            .movable(false)
            .constrain(false)
            .fixed_pos(pos)
            .default_size(size)
            .fade_in(false)
            .show(ctx, |ui| {
                let r = Rect::from_min_size(ui.min_rect().min, size);
                bounds = r;
                ui.set_min_size(size);
                ui.set_max_size(size);
                let h = if small { 54. } else { 32. };
                let b = if compact { ((r.width()-80.)/4.).clamp(30.,41.) }
                    else if small { 41. } else { 31. };
                let radius = if small { 17. } else { 7. };
                ui.painter().rect_filled(
                    r.expand(2.).translate(vec2(0., 3.)),
                    radius + 1.,
                    C::from_black_alpha(23),
                );
                ui.painter().rect(
                    r,
                    radius,
                    c.sheet,
                    Stroke::new(1., c.edge),
                    StrokeKind::Inside,
                );
                let buttons=if compact{4.}else{3.};
                let nav = cell(r.left() + 12., r.top(), (r.width() - buttons * b - 19.).max(1.), h);
                let title = if small { "图层" } else { "工作台面板" };
                let hit = ui
                    .interact(nav, ui.id().with("move-panel"), Sense::click_and_drag())
                    .on_hover_cursor(CursorIcon::Grab);
                label(
                    ui,
                    nav.shrink2(vec2(6., 0.)),
                    title,
                    if small { 18. } else { 12. },
                    c.text,
                );
                if small && nav.width()>=65. {
                    glyph(
                        ui,
                        cell(nav.left() + 47., nav.top(), 18., h),
                        Icon::ChevronDown,
                        13.,
                        c.sub,
                    );
                }
                let button = |i| cell(r.right() - 7. - i as f32 * b, r.top() + (h - b) / 2., b, b);
                let pin = d.shell.options.pinned;
                if compact && c.icon(ui,button(4),"收为图层缩略栏",
                    if side{Icon::ChevronLeft}else{Icon::ChevronRight},18.,false).clicked(){
                    self.layers.collapse_pad(d);
                }
                let back = if small {
                    if side {
                        Icon::PanelLeft
                    } else {
                        Icon::PanelRight
                    }
                } else {
                    Icon::PanelRight
                };
                if c.icon(
                    ui,
                    button(3),
                    if small {
                        "切换图层边栏方向"
                    } else {
                        "停靠面板"
                    },
                    back,
                    17.,
                    false,
                )
                .clicked()
                {
                    if small {
                        d.controls.left_handed = !side;
                    }
                    d.shell.options.overlay = false;
                    d.shell.options.dock = None;
                }
                if c.icon(ui, button(2), "固定面板", Icon::Pin, 17., pin)
                    .clicked()
                {
                    d.shell.options.pinned = !pin;
                }
                if c.icon(ui, button(1), "关闭面板", Icon::X, 17., false)
                    .clicked()
                {
                    d.panel = false;
                }
                if crate::widgets::double(&hit) {
                    d.shell.options.overlay = false;
                    d.shell.options.dock = None;
                    d.shell.options.dock_size = [310., 570.];
                } else if hit.dragged() {
                    if temporary{d.shell.options.overlay=true;}
                    let dest = r.min + hit.drag_delta();
                    d.shell.options.dock_size = size.into();
                    d.shell.options.dock = Some(anchor(dest, s, size));
                }
                if hit.drag_stopped()
                    && !small
                    && ((side && r.left() < 13.) || (!side && s.right() - r.right() < 13.))
                {
                    d.shell.options.overlay = false;
                    d.shell.options.dock = None;
                }
                ui.painter().hline(
                    r.left() + 1.0..=r.right() - 1.,
                    r.top() + h,
                    Stroke::new(1., c.edge),
                );
                let inside = cell(
                    r.left() + 1.,
                    r.top() + h + 1.,
                    r.width() - 2.,
                    r.height() - h - 14.,
                );
                if inside.width() > 90. && inside.height() > 58. {
                    if small {
                        self.layers.tablet(ui, d, inside, c,&mut self.pending);
                    } else {
                        self.groups(ui, d, inside, c);
                    }
                }
                let grip = cell(r.right() - 22., r.bottom() - 22., 21., 21.);
                for off in [6., 10.] {
                    let p = grip.right_bottom() - vec2(6., 6.);
                    ui.painter().line_segment(
                        [p - vec2(off, 0.), p - vec2(0., off)],
                        Stroke::new(1.4, c.grip),
                    );
                }
                let resize = ui
                    .interact(grip, ui.id().with("grip"), Sense::drag())
                    .on_hover_cursor(CursorIcon::ResizeNwSe);
                if resize.dragged() {
                    if temporary{d.shell.options.overlay=true;}
                    let target = (size + resize.drag_delta())
                        .clamp(vec2(230., 185.), vec2(620., 1320.))
                        .min(s.size());
                    d.shell.options.dock_size = target.into();
                    d.shell.options.dock = Some(anchor(r.min, s, target));
                }
            });
        bounds
    }
}
