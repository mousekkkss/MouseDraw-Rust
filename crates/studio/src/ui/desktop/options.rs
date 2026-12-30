//! One horizontal strip retains every control on small screens. Resizing
//! the divider into several rows switches to a wrapped vertical scroller.
use super::*;

impl Desk {
    pub(super) fn option_strip(&mut self, ui: &mut Ui, outer: Rect) {
        let margin = if outer.width() <= 740. { 5. } else if outer.width() <= 1280. { 10. } else { 16. };
        let inner = outer.shrink2(vec2(margin, 3.));
        let mut body = section(ui, "desktop-options", inner);
        let key = (self.tool_id(), self.geometry.active());
        if inner.height() >= 72. {
            egui::ScrollArea::vertical()
                .auto_shrink([false, false])
                .id_salt(("option-rows", key))
                .show(&mut body, |ui| self.desktop_options(ui));
            return;
        }
        let hover = body.rect_contains_pointer(inner);
        body.spacing_mut().scroll.bar_width = 3.;
        body.spacing_mut().scroll.floating_width = 3.;
        egui::ScrollArea::horizontal()
            .id_salt(("option-strip", key))
            .auto_shrink([false, false])
            .show(&mut body, |ui| {
                let number = self.desktop_options(ui);
                // A numeric input or nested pop-up gets first use of the wheel.
                // Keep horizontal trackpad movement on its native axis.
                if hover && !ui.memory(|m| m.any_popup_open()) {
                    let (motion, cursor, time) = ui.input(|i|
                        (i.smooth_scroll_delta, i.pointer.hover_pos(), i.time));
                    if motion.y.abs() > motion.x.abs() && let Some(cursor) = cursor {
                        let anchor = ui.make_persistent_id(("wheel", key));
                        // A moving readout can slide underneath a stationary
                        // pointer. Keep the gesture with its original target.
                        let carrying = ui.data(|d| d.get_temp::<(egui::Pos2, f64)>(anchor))
                            .is_some_and(|(p, t)| cursor.distance(p) < 3. && time - t <= 0.65);
                        if !number || carrying {
                            ui.input_mut(|i| i.smooth_scroll_delta = vec2(motion.y, 0.));
                            ui.data_mut(|d| d.insert_temp(anchor, (cursor, time)));
                        } else {
                            ui.input_mut(|i| i.smooth_scroll_delta.y = 0.);
                        }
                    }
                }
            });
    }
    fn brush_card(&mut self, ui: &mut Ui, w: f32) {
        let c = color(ui);
        let i = slot(self.tool);
        let (r, hit) = ui.allocate_exact_size(vec2(w, 31.), Sense::click());
        ui.painter().rect(
            r,
            4.,
            if hit.hovered() {
                c.hover
            } else {
                self.shell.panel()
            },
            Stroke::new(1., c.edge),
            StrokeKind::Inside,
        );
        let compact = ui.ctx().screen_rect().width() <= 920.;
        let sample = if compact { 0. } else { (w * 0.405).min(65.) };
        if !compact {
        self.catalogue.option_strip(
            ui,
            &self.brushes[i],
            cell(r.left() + 8., r.top() + 3., sample, 25.),
        );
        }
        let left = if compact { 9. } else { sample + 17. };
        label(
            ui,
            cell(r.left() + left, r.top(), w - left - 20., 31.),
            &self.catalogue.title[i],
            12.,
            c.text,
        );
        glyph(
            ui,
            cell(r.right() - 21., r.top(), 16., 31.),
            Icon::ChevronDown,
            12.,
            c.sub,
        );
        if hit.on_hover_text(&self.catalogue.title[i]).clicked() {
            self.brush_open = !self.brush_open;
        }
    }
    fn desktop_options(&mut self, ui: &mut Ui) -> bool {
        let mut number = false;
        let c = color(ui);
        let width = ui.ctx().screen_rect().width();
        let wrap = ui.max_rect().height() >= 72.;
        let options=|ui:&mut Ui|{
            ui.spacing_mut().item_spacing.y=3.;
            ui.spacing_mut().item_spacing.x = if width > 1280. { 14. } else if width > 1120. { 8. } else { 7. };
            if self.geometry.active()&&self.geometry_options(ui,false){return;}
            let name = self.tool_id();
            if ui.ctx().screen_rect().width()>920. {
                let title=if self.selection_tool_id().is_some(){""}else{self.shortcuts.title(name)};
                let text_width=title.chars().count() as f32*13.5;
                let (r,res)=ui.allocate_exact_size(vec2(25.+text_width,32.),Sense::click());
                strip::draw_symbol(ui,cell(r.left(),r.top(),20.,32.),name,strip::symbol(name),16.,c.accent);
                if !title.is_empty(){
                    label(ui,cell(r.left()+25.,r.top(),text_width,32.),title,13.,c.accent);
                }
                popup(ui,"toolbar-tools",&res,|ui|self.tool_menu(ui));
                sep(ui,22.);
            }
            if self.geometry_options(ui,false){return;}
            if self.input.picker||matches!(self.input.extra,Some(243..=246)){
                self.measure_options(ui);return;
            }
            if self.input.extra==Some(269){self.bucket_options(ui);return;}
            if self.input.extra==Some(270){self.gradient_options(ui);return;}
            if self.input.extra.is_some_and(Self::retouch_tool){
                self.retouch_options(ui);return;
            }
            if self.input.extra.is_some_and(Self::paths_tool){
                self.paths_options(ui);return;
            }
            if self.selection_tool_id().is_some(){
                self.selection_options(ui);
                return;
            }
            if self.input.extra==Some(267){
                if ui.button("添加文字").clicked(){
                    let p=self.view.document(self.view.rect.center());self.add_text([p.x,p.y]);
                }
                if crate::typography::is_text(self.editor.doc().active_layer()){
                    if ui.button("编辑文字…").clicked(){self.edit_text(self.editor.doc().active);}
                    if ui.button("栅格化图层").clicked(){self.run_command(137);}
                }
                return;
            }
            if self.input.pan_tool || self.input.zoom_tool || self.input.turn_tool {
                for code in [209, 210, 211, 212, 213, 214, 215, 217] {
                    if ui.button(self.shortcuts.title(code)).clicked() {
                        self.run_command(code);
                    }
                }
                return;
            }
            self.brush_card(ui, if width <= 920. { 92. } else if width <= 1280. { 135. } else { 164. });
            if self.tool == Tool::Brush {
                let mode = &mut self.brush_mut().paint_mode;
                egui::ComboBox::from_id_salt("brush-ink-mode")
                    .width(if width <= 1120. { 94. } else { 116. })
                    .selected_text(mode.name())
                    .show_ui(ui, |ui| {
                        for option in PaintMode::all() {
                            ui.selectable_value(mode, option, option.name());
                        }
                    })
                    .response
                    .on_hover_text("当前画笔混合模式");
            }
            let smudge = self.tool == Tool::Smudge;
            let size = if wrap {
                (width * 0.175).clamp(170., 305.)
            } else if width <= 740. { 134. }
              else if width <= 1120. { 144. }
              else if width <= 1280. { 155. }
              else { (width * 0.135).clamp(132., 215.) };
            let b = self.brush_mut();
            let (diameter, _) = ui.allocate_exact_size(vec2(size, 30.), Sense::hover());
            control(ui, diameter, "大小", &mut b.size, (1., 1000.), "px", false);
            number |= ui.rect_contains_pointer(cell(diameter.right() - 59., diameter.center().y - 13., 40., 26.));
            if smudge {
                let (_, bounds) = ui.allocate_space(vec2(31., 31.));
                mix::button(ui, bounds, b);
            }
            for (title, value, limits, unit) in [
                ("涂抹强度", &mut b.smudge_strength, (0., 1.), "%"),
                ("不透明度", &mut b.opacity, (0., 1.), "%"),
                ("防抖", &mut b.stabilization, (0., 1.), "%"),
                ("流量", &mut b.flow, (0., 1.), "%"),
            ] {
                if title == "涂抹强度" && !smudge {
                    continue;
                }
                let w = if title == "不透明度" && !wrap && width > 740. && width <= 1280. {
                    size + 21.
                } else { size };
                let (r, _) = ui.allocate_exact_size(vec2(w, 30.), Sense::hover());
                control(ui, r, title, value, limits, unit, false);
                let field = cell(r.right() - 55.,
                                 r.center().y - 13., 40., 26.);
                number |= ui.rect_contains_pointer(field);
            }
            if icon(
                ui,
                Icon::PenTool,
                "压感开关",
                self.controls.pressure_enabled,
                31.,
            )
            .clicked()
            {
                self.run_command(324);
            }
            if icon(
                ui,
                Icon::SlidersHorizontal,
                "笔刷设置",
                self.catalogue.studio,
                31.,
            )
            .clicked()
            {
                self.run_command(313);
            }
            self.symmetry(ui);
            if !wrap {
                let space = ui.available_width() - 89.;
                if space > 0. { ui.add_space(space); }
            }
            let (_, r) = ui.allocate_space(vec2(89., 30.));
            let res = ui.interact(r, egui::Id::new("desktop-pen-mode"), Sense::click());
                    ui.painter().rect(
                        r,
                        4.,
                        if res.hovered() {
                            c.hover
                        } else {
                            self.shell.bar()
                        },
                        Stroke::new(1., c.edge),
                        StrokeKind::Inside,
                    );
                    glyph(
                        ui,
                        cell(r.left() + 5., r.top(), 24., 30.),
                        Icon::Pencil,
                        15.,
                        c.sub,
                    );
                    label(
                        ui,
                        cell(r.left() + 32., r.top(), 55., 30.),
                        "笔与触摸",
                        12.,
                        c.text,
                    );
                    if res.clicked() {
                        self.catalogue.pen_open = true;
                    }
        };
        if wrap{ui.horizontal_wrapped(options);}else{ui.horizontal_centered(options);}
        number
    }
}
