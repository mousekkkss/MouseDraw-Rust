use super::*;
use crate::shell::Mode;
use egui::{Align, Frame, Layout, ScrollArea, TopBottomPanel, UiBuilder};

enum Command {
    Select(u64),
    Close(u64),
    Pair(u64, Axis),
    Others(u64),
    All,
    Move(u64, u64),
    New,
    Manage,
    Split,
}
struct Info<'a> {
    title: &'a str,
    status: &'a str,
    dirty: bool,
    active: bool,
    asleep: bool,
    shared: bool,
    paired: bool,
    error: bool,
}
impl Desk {
    fn tab_info(&self, key: u64) -> Option<Info<'_>> {
        let active = key == self.projects.current.key;
        let (file, dirty, asleep, busy) = if active {
            (&self.projects.current, self.editor.unsaved(), false, false)
        } else {
            let tab = self.projects.tabs.iter().find(|t| t.file.key == key)?;
            (&tab.file, tab.dirty(), !tab.resident(), tab.busy())
        };
        Some(Info {
            title: &file.title,
            dirty,
            asleep,
            active,
            status: if busy {
                "处理中"
            } else if asleep {
                "休眠"
            } else {
                file.status(dirty)
            },
            shared: self.lan.sharing(key),
            paired: self.projects.tabs_ui.visible_key() == Some(key),
            error: file.io.failed.is_some(),
        })
    }
    pub fn tab_bar(&mut self, ctx: &Context) {
        if self.projects.tabs.is_empty() || self.projects.blank && self.projects.activate.is_some()
        {
            return;
        }
        self.reconcile_tabs();
        let c = Chrome::from_visuals(&ctx.style().visuals);
        let mode = self.shell.active_layout;
        let creative=self.creative_active();
        let tablet = mode == Mode::Tablet;
        let floating = creative||matches!(mode, Mode::Float | Mode::Sketch);
        let height = if tablet { 37. } else { 32. };
        let screen = ctx.screen_rect();
        let cap = if tablet {
            (screen.width() * 0.32).min(236.)
        } else {
            (screen.width() * 0.40).min(280.)
        };
        let floating_width = (self.projects.tabs_ui.order.len() as f32 * 158. + 99.)
            .min((screen.width() - 150.).max(134.));
        let mut event = None;
        let locked = self.tab_interaction_locked();
        let mut paint = |ui: &mut Ui| {
            let rect = ui.max_rect();
            let size = if tablet { 33. } else { 29. };
            let button = |n: f32| {
                Rect::from_center_size(
                    pos2(rect.right() - size * (n + 0.5) - 3., rect.center().y),
                    Vec2::splat(size),
                )
            };
            if c.icon(
                ui,
                button(0.),
                "已打开的工程",
                Icon::ChevronDown,
                16.,
                self.projects.manage,
            )
            .clicked()
            {
                event = Some(Command::Manage);
            }
            if c.icon(ui, button(1.), "新建工程", Icon::Plus, 17., false)
                .clicked()
            {
                event = Some(Command::New);
            }
            let mut reserved = 2.;
            if rect.width() > 410. {
                let split = self.projects.tabs_ui.split.is_some();
                if c.icon(
                    ui,
                    button(2.),
                    if split {
                        "返回单一画布"
                    } else {
                        "左右并排"
                    },
                    Icon::PanelLeft,
                    16.,
                    split,
                )
                .clicked()
                {
                    event = Some(Command::Split);
                }
                reserved += 1.;
            }
            let strip = Rect::from_min_max(
                rect.min,
                pos2(rect.right() - reserved * size - 6., rect.bottom()),
            );
            if strip.width() < 54. {
                return;
            }
            let mut row = ui.new_child(
                UiBuilder::new()
                    .id_salt("tab-row")
                    .max_rect(strip)
                    .layout(Layout::left_to_right(Align::Center)),
            );
            row.set_clip_rect(strip.intersect(ui.clip_rect()));
            row.spacing_mut().item_spacing = Vec2::ZERO;
            let order = &self.projects.tabs_ui.order;
            let minimum = if tablet { 132_f32 } else { 116. };
            let width =
                (strip.width() / order.len().max(1) as f32).clamp(minimum, cap.max(minimum));
            let mut scroll = ScrollArea::horizontal()
                .id_salt("doc-tabs")
                .auto_shrink([false, false])
                .scroll_bar_visibility(egui::scroll_area::ScrollBarVisibility::AlwaysHidden);
            if self.projects.tabs_ui.scroll {
                let n = order
                    .iter()
                    .position(|k| *k == self.projects.current.key)
                    .unwrap_or(0);
                scroll = scroll.horizontal_scroll_offset(
                    ((n as f32 + 0.5) * width - strip.width() * 0.5).max(0.),
                );
            }
            let mut drag = self.projects.tabs_ui.drag_from;
            if row.rect_contains_pointer(strip) {
                row.input_mut(|i| {
                    i.smooth_scroll_delta.x += i.smooth_scroll_delta.y;
                    i.smooth_scroll_delta.y = 0.;
                });
            }
            scroll.show(&mut row, |ui| {
                let (line, _) = ui
                    .allocate_exact_size(vec2(order.len() as f32 * width, height), Sense::hover());
                let first = ((strip.left() - line.left()) / width).floor().max(0.) as usize;
                let visible = (strip.width() / width).ceil() as usize + 2;
                for (i, &id) in order.iter().enumerate().skip(first).take(visible) {
                    let r = Rect::from_min_size(
                        line.min + vec2(width * i as f32, 0.),
                        vec2(width, height),
                    );
                    let Some(info) = self.tab_info(id) else {
                        continue;
                    };
                    let sense = if self.android {
                        Sense::click()
                    } else {
                        Sense::click_and_drag()
                    };
                    let hit = ui.interact(r, ui.id().with(("project", id)), sense);
                    let end = Rect::from_center_size(
                        pos2(r.right() - height * 0.46, r.center().y),
                        Vec2::splat(if tablet { 31. } else { 23. }),
                    );
                    let close = ui
                        .interact(end, ui.id().with(("close", id)), Sense::click())
                        .on_hover_text("关闭工程");
                    let dropping = drag.is_some() && hit.contains_pointer();
                    let bg = if info.active {
                        c.sheet
                    } else if hit.hovered() || dropping {
                        c.hover
                    } else {
                        c.mist
                    };
                    ui.painter().rect_filled(r, 0., bg);
                    ui.painter()
                        .vline(r.right() - 0.5, r.y_range(), Stroke::new(1., c.edge));
                    if info.active || info.paired {
                        let y = r.bottom() - 1.;
                        ui.painter().hline(
                            r.x_range(),
                            y,
                            Stroke::new(2., if info.active { c.accent } else { c.grip }),
                        );
                    }
                    let mut x = r.left() + 11.;
                    if info.dirty || info.error {
                        ui.painter().circle_filled(
                            pos2(x + 2., r.center().y),
                            3.1,
                            if info.error {
                                Color32::LIGHT_RED
                            } else {
                                c.accent
                            },
                        );
                        x += 11.;
                    }
                    if info.shared || info.asleep {
                        let marker =
                            Rect::from_center_size(pos2(x + 6., r.center().y), Vec2::splat(16.));
                        glyph(
                            ui,
                            marker,
                            if info.shared {
                                Icon::RefreshCw
                            } else {
                                Icon::History
                            },
                            13.,
                            if info.shared { c.accent } else { c.sub },
                        );
                        x += 18.;
                    }
                    let title =
                        Rect::from_min_max(pos2(x, r.top()), pos2(end.left() - 2., r.bottom()));
                    let label = ui.painter().with_clip_rect(title.intersect(ui.clip_rect()));
                    label.text(
                        title.left_center(),
                        Align2::LEFT_CENTER,
                        info.title,
                        FontId::proportional(if tablet { 13. } else { 12. }),
                        if info.active { c.text } else { c.sub },
                    );
                    if close.hovered() {
                        ui.painter().rect_filled(end.shrink(2.), 5., c.pink);
                    }
                    glyph(
                        ui,
                        end,
                        Icon::X,
                        14.,
                        if close.hovered() { c.accent } else { c.sub },
                    );
                    if close.clicked() || hit.middle_clicked() {
                        event = Some(Command::Close(id));
                    } else if hit.clicked() {
                        event = Some(Command::Select(id));
                    }
                    if !self.android && hit.drag_started() && !locked {
                        drag = Some(id);
                    }
                    if dropping
                        && let Some(source) = drag
                        && source != id
                    {
                        ui.painter()
                            .vline(r.left() + 1., r.y_range(), Stroke::new(2., c.accent));
                        if ui.input(|i| i.pointer.primary_released()) {
                            event = Some(Command::Move(source, id));
                        }
                    }
                    hit.clone().on_hover_text(format!(
                        "{}\n{}{}",
                        info.title,
                        info.status,
                        if info.shared { " · 协作中" } else { "" }
                    ));
                    hit.context_menu(|ui| {
                        if !info.active {
                            if ui.button("切换到此工程").clicked() {
                                event = Some(Command::Select(id));
                                ui.close_menu();
                            }
                            if ui.button("与当前工程左右并排").clicked() {
                                event = Some(Command::Pair(id, Axis::Columns));
                                ui.close_menu();
                            }
                            if ui.button("与当前工程上下并排").clicked() {
                                event = Some(Command::Pair(id, Axis::Rows));
                                ui.close_menu();
                            }
                            ui.separator();
                        }
                        if ui.button("关闭工程").clicked() {
                            event = Some(Command::Close(id));
                            ui.close_menu();
                        }
                        if ui.button("关闭其他工程").clicked() {
                            event = Some(Command::Others(id));
                            ui.close_menu();
                        }
                        if ui.button("关闭全部工程").clicked() {
                            event = Some(Command::All);
                            ui.close_menu();
                        }
                    });
                }
            });
            if !ui.input(|i| i.pointer.primary_down()) {
                drag = None;
            }
            self.projects.tabs_ui.drag_from = drag;
            self.projects.tabs_ui.scroll = false;
        };
        let frame = Frame::new().fill(c.mist).inner_margin(egui::Margin::ZERO);
        if floating {
            let at = pos2(screen.center().x - floating_width * 0.5, screen.top() + if creative{74.}else{61.});
            egui::Area::new("md-floating-project-strip".into())
                .order(egui::Order::Middle)
                .movable(false)
                .default_size(vec2(floating_width, height + 2.))
                .constrain(false)
                .fade_in(false)
                .fixed_pos(at)
                .show(ctx, |ui| {
                    frame
                        .corner_radius(7)
                        .stroke(Stroke::new(1., c.edge))
                        .show(ui, |ui| {
                            let size = vec2(floating_width - 2., height);
                            ui.set_min_size(size);
                            ui.set_max_size(size);
                            paint(ui);
                        });
                });
        } else {
            TopBottomPanel::top("md-project-strip")
                .exact_height(height)
                .frame(frame)
                .show(ctx, paint);
        }
        if !locked && let Some(cmd) = event {
            match cmd {
                Command::Select(id) => self.choose_tab(id),
                Command::Close(id) => self.close_projects(vec![id]),
                Command::Pair(id, axis) => self.pair_project(id, axis),
                Command::Others(id) => {
                    let keys = self
                        .projects
                        .tabs_ui
                        .order
                        .iter()
                        .copied()
                        .filter(|k| *k != id)
                        .collect();
                    self.close_projects(keys);
                }
                Command::All => {
                    self.tabs_command(16);
                }
                Command::Move(from, to) => self.projects.tabs_ui.reorder(from, to),
                Command::New => self.new_project_dialog(),
                Command::Manage => self.projects.manage = true,
                Command::Split => {
                    self.tabs_command(if self.projects.tabs_ui.split.is_some() {
                        19
                    } else {
                        17
                    });
                }
            }
            ctx.request_repaint();
        }
    }
}
