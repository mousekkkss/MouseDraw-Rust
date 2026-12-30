//! The two sketch dials have independent pages. A popover follows its
//! original dial, including after the user docks the strip at the bottom.
use super::*;
pub(super) mod range;
use range::Range;

impl Adjust {
    // Layer cards get their own state so opening one cannot commit or
    // otherwise interfere with a brush control that had keyboard focus.
    pub(crate) fn layer_amount(&mut self,ui:&mut Ui,fill:bool,current:f32)->Option<f32>{
        let name=if fill {"填充不透明度"}else{"不透明度"};
        Range::new(name,"%",0.,100.,1.).show(ui,self,current,false,true)
    }
}

struct Flyout {
    at: Pos2,
    pivot: egui::Align2,
    width: f32,
    height: f32,
}
impl Flyout {
    fn new(screen: Rect, ring: Rect) -> Self {
        let gap = 12.;
        let width = (screen.width() - 36.).clamp(144., 318.);
        // The frame contributes 10 points on each side. Keep enough room
        // around the pen and avoid placing the new surface over its trigger.
        let left = screen.left() + 6.;
        let right = (screen.right() - width - 26.).max(left);
        let x = (ring.center().x - width * 0.5 - 10.).clamp(left, right);
        let above = ring.top() - gap - screen.top();
        let start = ring.bottom().max(screen.top());
        let below = screen.bottom() - gap - start;
        let (pivot, y, available) = if above.max(below) < 148. {
            (egui::Align2::LEFT_TOP, screen.top() + 5., screen.height() - 5.)
        } else if above > below {
            (egui::Align2::LEFT_BOTTOM, ring.top() - gap, above)
        } else {
            (egui::Align2::LEFT_TOP, start + gap, below)
        };
        Self { at: pos2(x, y), pivot, width, height: (available - 31.).max(55.) }
    }
}

fn row(ui: &mut Ui, title: &str, height: f32) -> Rect {
    let (_, r) = ui.allocate_space(vec2(ui.available_width(), height));
    #[cfg(test)]
    ui.data_mut(|d| d.insert_temp(Id::new(("sketch-adjust", title)), r));
    #[cfg(not(test))]
    let _ = title;
    r
}

impl Desk {
    pub(super) fn sketch_adjust_panel(&mut self, ctx: &Context, selected: Binding) {
        let Some(target) = self.shell.adjust.hits[usize::from(!selected.is_size())]
            .filter(|hit| hit.kind.current(self) && !hit.rail) else {
            self.shell.adjust.close();
            return;
        };
        let ring = target.area;
        let fly = Flyout::new(self.sketch_menu_space(ctx.screen_rect()), ring);
        let brush = matches!(selected.code, 259 | 260 | 276);
        let size = selected.is_size();
        let id = Id::new(("sketch-adjust-popover", selected.code, size));
        let area = egui::Area::new(id)
            .order(Order::Foreground)
            .pivot(fly.pivot)
            .fixed_pos(fly.at)
            .movable(false)
            .fade_in(false)
            .sense(Sense::hover());
        let mut done = false;
        let mut edit = false;
        let response = egui::Modal::new(id)
            .area(area)
            .backdrop_color(C::TRANSPARENT)
            .frame(Frame::popup(ctx.style().as_ref()).inner_margin(Margin::same(9)))
            .show(ctx, |ui| {
                ui.set_width(fly.width);
                ui.spacing_mut().item_spacing.y = 3.;
                let c = color(ui);
                let controls = egui::ScrollArea::vertical().id_salt("sketch-dials")
                    .auto_shrink([false, true]).max_height((fly.height - 45.).max(40.));
                controls.show(ui, |ui| {
                    if brush {
                        let sample = row(ui, "试画", (ctx.screen_rect().height() * 0.11).clamp(62., 86.));
                        self.sketch_sample(ui, sample);
                    }
                    let name = if size && selected.shape { "线宽" }
                        else if !size && selected.code == 259 { "笔触不透明度" }
                        else { selected.label() };
                    let (min, max) = target.kind.dial_range();
                    let scale = if size && !selected.shape { 1. } else { 0.1 };
                    let primary = Range::new(name, selected.unit(), min, max, scale);
                    let current = selected.get(self);
                    if let Some(value) = primary.show(ui, &mut self.shell.adjust, current, true, selected.special()) {
                        selected.set(self, value);
                    }
                    if !brush { return; }
                    if size {
                        let angle = self.brush().angle.to_degrees();
                        let current = if angle.abs() <= 180. { angle } else { (angle + 180.).rem_euclid(360.) - 180. };
                        if let Some(value) = Range::new("角度", "°", -180., 180., 1.)
                            .show(ui, &mut self.shell.adjust, current, false, false)
                        {
                            self.brush_mut().angle = value.to_radians();
                        }
                        if self.tool == Tool::Brush {
                            let editable = !self.editor.doc().edit_mask && !self.selections.painting();
                            ui.add_enabled_ui(editable, |ui| {
                                ui.horizontal(|ui| {
                                    ui.label("混合模式");
                                    ui.spacing_mut().interact_size.y = 36.;
                                    let mode = &mut self.brush_mut().paint_mode;
                                    egui::ComboBox::from_id_salt("sketch-brush-mode")
                                        .width(ui.available_width()).selected_text(mode.name())
                                        .show_ui(ui, |ui| {
                                            for option in PaintMode::all() {
                                                ui.selectable_value(mode, option, option.name());
                                            }
                                        });
                                });
                            });
                        } else {
                            self.sketch_stabilizer(ui);
                        }
                    } else if self.tool == Tool::Smudge {
                        let width = ui.available_width();
                        mix::rows(ui, self.brush_mut(), width, 42.);
                    } else {
                        let flow = self.brush().flow * 100.;
                        if let Some(value) = Range::new("流量", "%", 0.1, 100., 0.1)
                            .show(ui, &mut self.shell.adjust, flow, false, false)
                        {
                            self.brush_mut().flow = value / 100.;
                        }
                        let softness = (1. - self.brush().hardness) * 100.;
                        if let Some(value) = Range::new("柔软度", "%", 0., 100., 1.)
                            .show(ui, &mut self.shell.adjust, softness, false, false)
                        {
                            self.brush_mut().hardness = (1. - value / 100.).clamp(0., 1.);
                        }
                        if self.tool == Tool::Brush {
                            self.sketch_stabilizer(ui);
                        }
                    }
                });
                let foot = row(ui, "操作", 42.);
                let close = cell(foot.left(), foot.top(), 42., foot.height());
                done = c.icon(ui, close, "关闭调节", Icon::X, 17., false).clicked();
                let settings = cell(foot.right() - 42., foot.top(), 42., foot.height());
                let right = if brush { settings.left() } else { foot.right() };
                center(ui, Rect::from_min_max(close.right_top(), pos2(right, foot.bottom())),
                    selected.title(self), 12.5, c.sub);
                if brush {
                    edit = c.icon(ui, settings, "编辑笔刷", Icon::SlidersHorizontal, 17., false).clicked();
                }
            });
        #[cfg(test)]
        ctx.data_mut(|d| d.insert_temp(Id::new("sketch-dial-window"), response.response.rect));
        if edit || done || response.should_close() {
            self.shell.adjust.close();
            if edit {
                self.run_command(313);
            } else if !done && !response.any_popup_open
                && response.backdrop_response.clicked_by(egui::PointerButton::Primary)
                && let Some(at) = response.backdrop_response.interact_pointer_pos()
            {
                self.switch_sketch_sheet(at, selected);
            }
        }
    }

    fn switch_sketch_sheet(&mut self, at: Pos2, was: Binding) {
        // The backdrop owns this tap. Only hand it to a currently visible
        // control in the same toolbar. Never synthesize a pointer on paper.
        if !self.workbench_available(at) || self.creative_active() || self.focus
            || !self.shell.hot.is_some_and(|s| s.mode == Mode::Sketch && s.toolbar.contains(at))
        { return; }
        if let Some(target) = self.shell.adjust.hits.iter().flatten()
            .find(|t| t.area.contains(at) && t.kind.current(self)).copied()
        {
            if target.kind.kind != was.kind {
                self.shell.adjust.edit = Some(target.kind);
            }
        } else if !self.tap_sketch_swatch_at(at) {
            self.tap_visible_sketch_tool(at);
        }
        self.context.request_repaint();
    }

    fn sketch_stabilizer(&mut self, ui: &mut Ui) {
        let current = self.brush().stabilization * 100.;
        if let Some(value) = Range::new("防抖", "%", 0., 100., 1.)
            .show(ui, &mut self.shell.adjust, current, false, false)
        {
            self.brush_mut().stabilization = value / 100.;
        }
    }
}
