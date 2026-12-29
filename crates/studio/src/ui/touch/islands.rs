use super::*;

pub(super) fn sketch_size(s: Rect, win: f32) -> Vec2 {
    let w = (s.width() - win - 78.).clamp(168., 292.);
    vec2(w, if w >= 258. { 51. } else { 45. })
}
fn drag_handle(ui: &Ui, id: &str, grip: Rect, r: Rect, s: Rect, saved: &mut Option<[f32; 2]>) {
    let h = ui
        .interact(grip, ui.id().with(id), Sense::click_and_drag())
        .on_hover_cursor(egui::CursorIcon::Grab);
    if crate::widgets::double(&h) {
        *saved = None;
    } else if h.dragged() {
        ui.ctx().set_cursor_icon(egui::CursorIcon::Grabbing);
        let move_by = h.drag_delta();
        if move_by.is_finite() {
            *saved = Some(anchor(r.min + move_by, s, r.size()));
        }
    }
    h.on_hover_text("拖动工具栏，双击复位");
}
impl Desk {
    pub(super) fn tablet_rail(&self, s: Rect) -> Rect {
        let bar = pad_height(s);
        let width = if s.width() < 600. { 44. } else { 52. };
        let h = (s.height() - bar - 26.).clamp(172., 504.);
        let left = if self.controls.left_handed {
            s.right() - 10. - width
        } else {
            s.left() + 10.
        };
        cell(left, s.center().y + (bar - h) * 0.5, width, h)
    }
    pub(super) fn float_rail(&self, s: Rect) -> Rect {
        let h = if self.shell.options.compact {
            77.
        } else {
            (s.height() - 86.).clamp(186., 474.)
        };
        let size = vec2(if s.width() < 600. { 48. } else { 54. }, h);
        let start = pos2(
            if self.controls.left_handed {
                s.right() - 12. - size.x
            } else {
                s.left() + 12.
            },
            s.center().y - h * 0.5 + 2.,
        );
        Rect::from_min_size(position(self.shell.options.floating, start, s, size), size)
    }
    pub(super) fn footer_rect(&self, s: Rect) -> Rect {
        let full = if self.shell.active_layout == Mode::Float {
            450.
        } else {
            430.
        };
        let w = if self.shell.compact_bar {
            55.
        } else {
            (s.width() - 22.).min(full).max(165.)
        };
        let size = vec2(
            w,
            if self.shell.active_layout == Mode::Float {
                44.
            } else {
                42.
            },
        );
        let mut mid = s.center().x;
        if self.panel && s.width() > 840. && !self.shell.options.overlay {
            mid += if self.controls.left_handed {
                158.
            } else {
                -158.
            };
        }
        let start = pos2(mid - w * 0.5, s.bottom() - 12. - size.y);
        Rect::from_min_size(position(self.shell.options.bottom, start, s, size), size)
    }
    fn window_island(&mut self, ctx: &Context, s: Rect) {
        let width = self.shell.window_width();
        if width == 0. {
            return;
        }
        surface(
            ctx,
            "window-controls",
            pos2(s.right() - width - 6., s.top() + 8.),
            vec2(width, 38.),
            |ui, r| {
                island(ui, r, 9.);
                self.window_buttons(ui, r);
            },
        );
    }
    pub(super) fn float_bodies(&mut self, ctx: &Context, s: Rect) {
        let room = s.width() - self.shell.window_width();
        let top = s.top() + 10.;
        let h = if s.height() < 590. { 43. } else { 49. };
        let right = if room >= 664. {
            182.
        } else if room >= 431. {
            136.
        } else {
            92.
        };
        let left = (room - right - 35.).clamp(53., 355.);
        surface(
            ctx,
            "float-start",
            pos2(s.left() + 12., top),
            vec2(left, h),
            |ui, r| {
                island(ui, r, 15.);
                self.touch_left(ui, r.shrink2(vec2(8., 0.)));
            },
        );
        let gap = room - left - right - 55.;
        if gap >= 93. {
            let w = gap.min(159.);
            surface(
                ctx,
                "float-project",
                pos2(s.left() + left + 21., top),
                vec2(w, h),
                |ui, r| {
                    island(ui, r, 15.);
                    self.project_title(ui, r.shrink2(vec2(5., 0.)), true);
                },
            );
        }
        let end = s.left() + room
            - right
            - if self.shell.window_width() > 0. {
                16.
            } else {
                12.
            };
        surface(ctx, "float-end", pos2(end, top), vec2(right, h), |ui, r| {
            island(ui, r, 15.);
            self.touch_workspace(
                ui,
                cell(
                    r.left() + 8.,
                    r.top() + 3.,
                    right - 59. - if right >= 159. { 45. } else { 0. },
                    h - 6.,
                ),
                Mode::Float,
            );
            if right >= 159.
                && touch_button(
                    ui,
                    cell(r.right() - 96., r.top() + 4., 43., h - 8.),
                    "素材库",
                    Icon::Library,
                    false,
                    20.,
                )
                .clicked()
            {
                self.materials.open = true;
            }
            self.layer_trigger(ui, cell(r.right() - 50., r.top() + 3., 44., h - 6.));
        });
        self.window_island(ctx, s);
        if !self.shell.options.tools {
            return;
        }
        let panel = self.float_rail(s);
        surface(ctx, "float-brush", panel.min, panel.size(), |ui, r| {
            island(ui, r, 15.);
            let c = color(ui);
            let handle = cell(r.left(), r.top() + 1., r.width(), 25.);
            for off in [-5., 0., 5.] {
                for y in [-2.3, 2.3] {
                    ui.painter()
                        .circle_filled(handle.center() + vec2(off, y + 2.), 1.3, c.sub);
                }
            }
            drag_handle(
                ui,
                "grab-dock",
                handle,
                r,
                s,
                &mut self.shell.options.floating,
            );
            if self.shell.options.compact {
                if touch_button(
                    ui,
                    cell(r.left() + 3., r.top() + 27., r.width() - 6., 44.),
                    "展开工具栏",
                    Icon::ChevronsDown,
                    false,
                    18.,
                )
                .clicked()
                {
                    self.shell.options.compact = false;
                }
                return;
            }
            let actions = r.height() > 332.;
            let n = if actions { 9. } else { 7. };
            let unit = (r.height() - if actions { 67. } else { 55. }) / n;
            let row = |i: f32| {
                cell(
                    r.left() + 4.,
                    r.top() + 28. + unit * i + if i >= 4. { 4. } else { 0. },
                    r.width() - 8.,
                    unit.min(46.),
                )
            };
            self.color_disc(ui, row(0.), r, s, Mode::Float);
            for (i, t) in [Tool::Brush, Tool::Smudge, Tool::Eraser]
                .into_iter()
                .enumerate()
            {
                self.paint_tool(ui, row(1. + i as f32), t, Mode::Float);
            }
            ui.painter().hline(
                r.left() + 12.0..=r.right() - 12.,
                row(4.).top() - 3.,
                Stroke::new(1., c.edge),
            );
            self.slider_touch(ui, row(4.), Size, false);
            self.slider_touch(ui, row(5.), Power, false);
            if touch_button(ui, row(6.), "吸管", Icon::Pipette, self.input.picker, 19.).clicked()
            {
                if self.input.picker {
                    self.input.clear_tools();
                } else {
                    self.run_command(261);
                }
            }
            if actions {
                ui.painter().hline(
                    r.left() + 12.0..=r.right() - 12.,
                    row(7.).top() + 4.,
                    Stroke::new(1., c.edge),
                );
                self.undo_icon(ui, row(7.).translate(vec2(0., 7.)), false, 18.);
                self.undo_icon(ui, row(8.).translate(vec2(0., 7.)), true, 18.);
            }
            if touch_button(
                ui,
                cell(r.left() + 4., r.bottom() - 30., r.width() - 8., 27.),
                "收起工具栏",
                Icon::ChevronsUp,
                false,
                15.,
            )
            .clicked()
            {
                self.shell.options.compact = true;
            }
        });
    }
    pub(super) fn floating_footer(&mut self, ctx: &Context, s: Rect) {
        let f = self.footer_rect(s);
        surface(ctx, "pad-footer", f.min, f.size(), |ui, r| {
            island(ui, r, 24.);
            let c = color(ui);
            let mid = r.center().y;
            let compact = self.shell.compact_bar;
            let toggle = cell(
                r.right() - if compact { 49. } else { 41. },
                mid - 18.,
                if compact { 43. } else { 36. },
                36.,
            );
            if touch_button(
                ui,
                toggle,
                if compact {
                    "展开底部工具栏"
                } else {
                    "收起底部工具栏"
                },
                if compact {
                    Icon::ChevronUp
                } else {
                    Icon::ChevronDown
                },
                false,
                16.,
            )
            .clicked()
            {
                self.shell.compact_bar = !compact;
            }
            if compact {
                return;
            }
            let w = r.width();
            let mut x = r.left() + 7.;
            let title_w = if w >= 398. {
                (w - 337.).clamp(81., 110.)
            } else {
                34.
            };
            let brush = cell(x, mid - 18., title_w, 36.);
            let hit = ui.interact(brush, ui.id().with("bottom-brush"), Sense::click_and_drag());
            if hit.clicked() {
                self.brush_open = !self.brush_open;
            }
            if hit.dragged() {
                self.shell.options.bottom = Some(anchor(r.min + hit.drag_delta(), s, r.size()));
            }
            if hit.hovered() {
                ui.painter().rect_filled(brush, 9., c.hover);
            }
            glyph(
                ui,
                cell(x, mid - 16., 31., 32.),
                match self.tool {
                    Tool::Brush => Icon::Brush,
                    Tool::Eraser => Icon::Eraser,
                    Tool::Smudge => Icon::Fingerprint,
                },
                15.,
                c.text,
            );
            if title_w > 40. {
                label(
                    ui,
                    cell(x + 34., mid - 16., title_w - 35., 32.),
                    &self.catalogue.title[slot(self.tool)],
                    12.,
                    c.text,
                );
            }
            x = brush.right() + 6.;
            separator(ui, x, mid);
            x += 7.;
            if touch_button(
                ui,
                cell(x, mid - 17., 35., 34.),
                "适合窗口",
                Icon::Maximize,
                false,
                16.,
            )
            .clicked()
            {
                self.view.fit();
            }
            x += 36.;
            if w > 244. {
                let zoom = cell(x, mid - 17., 49., 34.);
                let response = ui.interact(zoom, ui.id().with("zoom"), Sense::click());
                center(
                    ui,
                    zoom,
                    &format!("{:.0}%", self.view.zoom * self.ppp * 100.),
                    12.,
                    c.sub,
                );
                popup(ui, "zoom-menu", &response, |ui| {
                    for value in [5, 10, 15, 25, 50, 66, 100, 150, 200, 400] {
                        if ui.button(format!("{value}%")).clicked() {
                            let p = self.view.rect.center();
                            self.view.gesture(
                                p,
                                p,
                                value as f32 / 100. / self.ppp / self.view.zoom,
                                0.,
                            );
                            ui.memory_mut(|m| m.close_popup());
                        }
                    }
                });
                x += 49.;
            }
            if w > 292. {
                if touch_button(
                    ui,
                    cell(x, mid - 17., 37., 34.),
                    "水平翻转",
                    Icon::FlipHorizontal2,
                    self.view.mirror,
                    16.,
                )
                .clicked()
                {
                    self.view.mirror = !self.view.mirror;
                }
                x += 41.;
            }
            let avail = toggle.left() - x - 38.;
            if avail >= 36. {
                let a = cell(x, mid - 17., avail, 34.);
                let pen = !self.finger_paint;
                let res = ui.interact(a, ui.id().with("pen-only"), Sense::click());
                if res.hovered() {
                    ui.painter().rect_filled(a, 6., c.hover);
                }
                if avail > 90. {
                    glyph(ui, cell(x, mid - 14., 20., 28.), Icon::Pencil, 15., c.text);
                    label(
                        ui,
                        cell(x + 22., mid - 14., 51., 28.),
                        "仅手写笔",
                        12.,
                        c.text,
                    );
                }
                let toggle = cell(a.right() - 30., mid - 7., 24., 14.);
                let anim = if self.shell.options.reduced {
                    f32::from(u8::from(pen))
                } else {
                    ui.ctx().animate_bool_with_time(res.id, pen, 0.105)
                };
                ui.painter()
                    .rect_filled(toggle, 7., if pen { c.accent } else { c.grip });
                ui.painter().circle_filled(
                    pos2(toggle.left() + 7. + 10. * anim, mid),
                    5.5,
                    C::WHITE,
                );
                if res
                    .on_hover_text("仅手写笔绘画，手指平移、缩放与旋转")
                    .clicked()
                {
                    self.finger_paint = !self.finger_paint;
                }
            }
            if touch_button(
                ui,
                cell(toggle.left() - 37., mid - 17., 36., 34.),
                "专注模式",
                Icon::Maximize2,
                false,
                16.,
            )
            .clicked()
            {
                self.focus = true;
            }
        });
    }
    pub(super) fn sketch_bodies(&mut self, ctx: &Context, s: Rect) {
        let win = self.shell.window_width();
        let size = sketch_size(s, win);
        let available = s.width() - win;
        let narrow = available < size.x + 278.;
        let tiny = available < size.x + 173.;
        let commands = if tiny {
            36.
        } else if narrow {
            168.
        } else {
            188.
        };
        let home = if tiny { 36. } else { 48. };
        let start = pos2(
            (s.center().x - size.x / 2.)
                .min(s.left() + available - commands - size.x - 6.)
                .max(s.left() + home + 2.),
            s.top(),
        );
        let at = position(self.shell.options.header, start, s, size);
        surface(
            ctx,
            "sketch-home",
            s.min + vec2(if tiny { 0. } else { 7. }, 2.),
            vec2(home, 48.),
            |ui, r| {
                let resp = ui.interact(r, ui.id().with("home"), Sense::click());
                let c = color(ui);
                if resp.hovered() {
                    ui.painter().circle_filled(r.center(), 18., c.hover);
                }
                let path = [
                    (-7., -2.),
                    (0., -8.),
                    (7., -2.),
                    (7., 7.),
                    (2., 7.),
                    (2., 0.),
                    (-2., 0.),
                    (-2., 7.),
                    (-7., 7.),
                    (-7., -2.),
                ]
                .map(|(x, y)| r.center() + vec2(x, y))
                .to_vec();
                ui.painter()
                    .add(Shape::line(path, Stroke::new(1.5, c.text)));
                if resp.on_hover_text("返回工程库").clicked() {
                    self.show_gallery();
                }
            },
        );
        self.window_island(ctx, s);
        surface(
            ctx,
            "sketch-menubar",
            pos2(
                s.left() + available - commands - if tiny { 1. } else { 5. },
                s.top() + 2.,
            ),
            vec2(commands, 48.),
            |ui, r| {
                let entry = |i| {
                    cell(
                        r.left() + i as f32 * commands / 4.,
                        r.top(),
                        commands / 4.,
                        r.height(),
                    )
                };
                if !tiny {
                    let draw =
                        touch_button(ui, entry(0), "绘制工具", Icon::DraftingCompass, false, 20.);
                    popup(ui, "drawing", &draw, |ui| {
                        self.command_menu(ui, [259, 260, 276, 261, 262, 266, 263, 0, 313, 314]);
                        self.symmetry(ui);
                        ui.checkbox(&mut self.finger_paint, "允许手指绘画");
                    });
                    let edit = touch_button(ui, entry(1), "编辑工具", Icon::Pencil, false, 14.);
                    let origin = entry(1).center();
                    let path = [
                        (-0.5, -7.5),
                        (-6., -7.5),
                        (-7.5, -6.),
                        (-7.5, 6.),
                        (-6., 7.5),
                        (6., 7.5),
                        (7.5, 6.),
                        (7.5, 0.5),
                    ];
                    ui.painter().add(Shape::line(
                        path.map(|(x, y)| origin + vec2(x, y)).to_vec(),
                        Stroke::new(1.35, color(ui).text),
                    ));
                    popup(ui, "edit", &edit, |ui| {
                        self.command_menu(
                            ui,
                            [
                                26, 27, 0, 109, 110, 115, 116, 118, 117, 0, 176, 177, 178, 179,
                                180, 181, 182, 0, 209, 210, 213,
                            ],
                        );
                    });
                    self.layer_trigger(ui, entry(2));
                }
                let more = touch_button(
                    ui,
                    if tiny { r } else { entry(3) },
                    "更多",
                    Icon::Ellipsis,
                    false,
                    21.,
                );
                popup(ui, "more", &more, |ui| {
                    egui::ScrollArea::vertical()
                        .max_height((s.height() - 96.).max(85.))
                        .show(ui, |ui| {
                            self.command_menu(
                                ui,
                                [1, 2, 6, 7, 9, 11, 0, 316, 317, 0, 209, 213, 235],
                            );
                            ui.menu_button("多工程与视图", |ui| {
                                self.command_menu(ui, 13..=21)
                            });
                            ui.checkbox(&mut self.shell.layer_strip, "显示图层缩略图");
                            if ui.button("界面布局").clicked() {
                                self.shell.chooser = true;
                                ui.memory_mut(|m| m.close_popup());
                            }
                            if ui.button("素材库").clicked() {
                                self.materials.open = true;
                                ui.memory_mut(|m| m.close_popup());
                            }
                            if ui.button("悬浮参考图…").clicked() {
                                self.reference_from_file();
                                ui.memory_mut(|m| m.close_popup());
                            }
                            self.command_menu(ui, [0, 22, 23, 24, 25]);
                            if tiny {
                                self.tool_menu(ui);
                            }
                        });
                });
            },
        );
        if self.shell.options.tools {
            surface(ctx, "sketch-nib", at, size, |ui, r| {
                let c = color(ui);
                let radius = if r.top() <= 1. {
                    CornerRadius {
                        nw: 0,
                        ne: 0,
                        sw: 8,
                        se: 8,
                    }
                } else {
                    8.into()
                };
                ui.painter().rect_filled(
                    r,
                    radius,
                    if self.shell.light() { c.sheet } else { c.mist },
                );
                let unit = (r.width() - 10.) / 6.;
                let at = |i| {
                    cell(
                        r.left() + 5. + i as f32 * unit,
                        r.center().y - unit / 2.,
                        unit,
                        unit,
                    )
                };
                for (i, t) in [Tool::Brush, Tool::Smudge, Tool::Eraser]
                    .into_iter()
                    .enumerate()
                {
                    self.paint_tool(ui, at(i), t, Mode::Sketch);
                }
                self.slider_touch(ui, at(3), Size, false);
                self.color_disc(ui, at(4), r, s, Mode::Sketch);
                self.slider_touch(ui, at(5), Power, false);
            });
        }
        let show = self.shell.tool_window;
        let width = if show { 208. } else { 28. };
        let left = if self.controls.left_handed {
            s.right() - width
        } else {
            s.left()
        };
        let top = (s.height() * 0.64 - 17.).max(57.);
        surface(
            ctx,
            "sketch-quick",
            pos2(left, top),
            vec2(width, if show { 46. } else { 85. }),
            |ui, r| {
                let c = color(ui);
                if show {
                    island(ui, r, 9.);
                    let one = |i| cell(r.left() + 3. + 40. * i as f32, r.top() + 3., 39., 40.);
                    if touch_button(ui, one(0), "收起快捷操作", Icon::X, false, 17.).clicked()
                    {
                        self.shell.tool_window = false;
                    }
                    self.undo_icon(ui, one(1), false, 17.);
                    self.undo_icon(ui, one(2), true, 17.);
                    if touch_button(ui, one(3), "适应窗口", Icon::Maximize, false, 17.).clicked()
                    {
                        self.view.fit();
                    }
                    if touch_button(ui, one(4), "专注模式", Icon::Maximize2, false, 17.).clicked()
                    {
                        self.focus = true;
                    }
                } else {
                    let res = ui.interact(r, ui.id().with("sketch-quick"), Sense::click());
                    glyph(
                        ui,
                        cell(left, top, 28., 34.),
                        Icon::Pencil,
                        15.,
                        if res.hovered() { c.text } else { c.grip },
                    );
                    let edge = if self.controls.left_handed {
                        r.right() - 4.
                    } else {
                        r.left()
                    };
                    ui.painter()
                        .rect_filled(cell(edge, top + 38., 4., 46.), 3., c.grip);
                    if res.on_hover_text("快捷操作").clicked() {
                        self.shell.tool_window = true;
                    }
                }
            },
        );
    }
}
