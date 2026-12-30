use super::*;
use crate::dock::chrome::glyph;

// The catalogue artwork can have a different aspect ratio from the full
// image or the generated brush sample. Crop UVs only for paper textures.
fn thumbnail_rect(frame: Rect, pixels: Vec2, cover: bool) -> (Rect, Rect) {
    let fit = frame.size() / pixels;
    if cover {
        let visible = fit / fit.x.max(fit.y);
        (frame, Rect::from_center_size(pos2(0.5, 0.5), visible))
    } else {
        let size = pixels * (0.8 * fit.x.min(fit.y));
        (
            Rect::from_center_size(frame.center(), size),
            Rect::from_min_max(Pos2::ZERO, pos2(1., 1.)),
        )
    }
}

#[test]
fn card_fits_the_actual_thumb_and_only_texture_cards_crop() {
    let frame = Rect::from_min_size(pos2(13., 35.), vec2(100., 100.));
    let (fit, all) = thumbnail_rect(frame, vec2(20., 40.), false);
    assert_eq!(fit.size(), vec2(40., 80.));
    assert_eq!(fit.center(), frame.center());
    assert_eq!(all.size(), Vec2::splat(1.));
    let (fill, crop) = thumbnail_rect(frame, vec2(40., 20.), true);
    assert_eq!(fill, frame);
    assert_eq!(crop.min, pos2(0.25, 0.));
    assert_eq!(crop.max, pos2(0.75, 1.));
}

impl Shelf {
    fn mode(&self) -> Mode {
        if !self.open {
            Mode::Small
        } else {
            self.prefs.mode
        }
    }
    pub(super) fn grid_size(&self, width: f32) -> (usize, f32, f32) {
        let width = (width - 10.).max(50.);
        let min = match self.mode() {
            Mode::Small => 92.,
            Mode::Grid => 130.,
            Mode::Large => 196.,
            Mode::List => return (1, width, 72.),
        };
        let cols = (((width + 12.) / (min + 12.)).floor() as usize).max(1);
        let side = (width + 12.) / cols as f32 - 12.;
        let height = side + if self.mode() == Mode::Small { 32. } else { 52. };
        (cols, side, height)
    }
    pub(super) fn grid(&mut self, ui: &mut Ui, quick: bool) {
        if self.results.list.is_empty() {
            ui.vertical_centered(|ui| {
                ui.add_space(17.);
                ui.strong(if !self.loaded {
                    "正在读取本机素材…"
                } else {
                    "没有符合条件的素材"
                });
                if self.loaded && ui.button("查看全部素材").clicked() {
                    self.query.text.clear();
                    self.scope(Scope::All);
                }
                if ui.button("导入素材").clicked() {
                    self.target(Action::Browse(Next::Image));
                }
            });
            return;
        }
        let (cols, width, height) = self.grid_size(ui.available_width());
        let gap = if self.mode() == Mode::List { 5. } else { 12. };
        let total = self.results.list.len().div_ceil(cols);
        let visible_rows = (ui.available_height() / (height + gap)).ceil() as usize;
        self.cache.visible_grid(
            self.results
                .list
                .len()
                .min(cols.saturating_mul(visible_rows.saturating_add(2))),
        );
        let mut area = egui::ScrollArea::vertical()
            .id_salt(("material-cards", quick))
            .auto_shrink([false, false]);
        ui.spacing_mut().item_spacing.y = gap;
        if self.scroll_to && !quick {
            if let Some(index) = self
                .results
                .list
                .iter()
                .position(|&i| self.cards[i].id() == self.prefs.selected)
            {
                let y = (index / cols) as f32 * (height + gap);
                area = area.vertical_scroll_offset(
                    (y - (ui.available_height() - height).max(0.) * 0.5).max(0.),
                );
            }
            self.scroll_to = false;
        }
        let mut visible = total..0;
        area.show_rows(ui, height, total, |ui, rows| {
            for row in rows {
                let (strip, _) =
                    ui.allocate_exact_size(vec2(ui.available_width(), height), Sense::hover());
                for col in 0..cols {
                    let Some(&index) = self.results.list.get(row * cols + col) else {
                        break;
                    };
                    let r = Rect::from_min_size(
                        strip.min + vec2(col as f32 * (width + gap), 0.),
                        vec2(width, height),
                    );
                    if ui.is_rect_visible(r) {
                        visible.start = visible.start.min(row);
                        visible.end = visible.end.max(row + 1);
                        self.card_tile(ui, index, r, quick);
                    }
                }
            }
        });
        if !visible.is_empty() && !self.loupe && self.form.is_none() {
            self.cache.follow_scroll(visible, cols, &self.results.list);
        }
    }
    fn card_tile(&mut self, ui: &mut Ui, index: usize, r: Rect, quick: bool) {
        let c = color(ui);
        let card = &self.cards[index];
        let id = card.id().to_owned();
        let active = self.prefs.selected == id;
        let favorite = card.favorite;
        let checked = self.checked.contains(&id);
        let selected = active || checked;
        let key = ui.id().with(&id);
        let sense = if self.touch {
            Sense::click()
        } else {
            Sense::click_and_drag()
        };
        let response = ui.interact(r, key, sense);
        let border = if selected {
            c.accent
        } else if response.hovered() {
            c.grip
        } else {
            c.edge
        };
        ui.painter().rect(
            r,
            10.,
            if selected { c.pink } else { c.sheet },
            Stroke::new(if selected { 2. } else { 1. }, border),
            StrokeKind::Inside,
        );
        let list = self.mode() == Mode::List;
        let main = if list {
            Rect::from_min_size(r.min + Vec2::splat(6.), vec2(64., 60.))
        } else {
            Rect::from_min_size(r.min + Vec2::splat(4.), Vec2::splat(r.width() - 8.))
        };
        let visual = self.cache.show(ui.ctx(), card, 300);
        let cover = card.kind == Kind::Texture;
        if cover && self.prefs.surface == Surface::Checks && !card.meta.preview_dark {
            ui.painter().rect_filled(main, 4., C::from_gray(250));
        } else {
            viewport::material_backdrop(ui, main, self.prefs.surface, card, visual.as_ref());
        }
        if let Some(visual) = visual {
            let (paint, uv) = thumbnail_rect(main, visual.pixel_size(), cover);
            ui.painter().image(visual.texture.id(), paint, uv, C::WHITE);
        } else if self.cache.failure(card, 300).is_some() {
            ui.painter().text(
                main.center(),
                Align2::CENTER_CENTER,
                "预览不可用",
                FontId::proportional(11.),
                c.sub,
            );
        } else {
            glyph(
                ui,
                Rect::from_center_size(main.center(), Vec2::splat(35.)),
                Icon::Image,
                22.,
                c.grip,
            );
        }
        let title = if list {
            pos2(main.right() + 8., r.top() + 23.)
        } else {
            pos2(r.left() + 9., main.bottom() + 18.)
        };
        let label = Rect::from_min_max(
            pos2(title.x - 1., r.top()),
            pos2(r.right() - if list { 41. } else { 6. }, r.bottom()),
        );
        let painter = ui.painter().with_clip_rect(label.intersect(ui.clip_rect()));
        painter.text(
            title,
            Align2::LEFT_CENTER,
            &card.title,
            FontId::proportional(if self.mode() == Mode::Small {
                12.
            } else {
                13.5
            }),
            c.text,
        );
        if self.mode() != Mode::Small {
            let summary = if card.origin == Origin::Brush {
                card.kind.name().into()
            } else {
                format!(
                    "{} · {}×{}",
                    card.kind.name(),
                    card.meta.width,
                    card.meta.height
                )
            };
            painter.text(
                title + vec2(0., 18.),
                Align2::LEFT_CENTER,
                summary,
                FontId::proportional(11.5),
                c.sub,
            );
            if list && r.width() > 460. {
                painter.text(
                    pos2(r.right() - 48., r.center().y),
                    Align2::RIGHT_CENTER,
                    card.keywords
                        .iter()
                        .take(3)
                        .cloned()
                        .collect::<Vec<_>>()
                        .join(" · "),
                    FontId::proportional(11.5),
                    c.sub,
                );
            }
        }
        if self.many {
            let box_rect = Rect::from_min_size(main.min + Vec2::splat(5.), Vec2::splat(22.));
            ui.painter().rect(
                box_rect,
                6.,
                if checked { c.accent } else { c.sheet },
                Stroke::new(1., c.edge),
                StrokeKind::Inside,
            );
            if checked {
                glyph(ui, box_rect, Icon::Check, 14., c.sheet);
            }
        }
        let star = Rect::from_center_size(
            pos2(
                r.right() - 21.,
                if list { r.center().y } else { r.top() + 21. },
            ),
            Vec2::splat(31.),
        );
        let flag = ui
            .interact(star, key.with("star"), Sense::click())
            .on_hover_text(if favorite {
                "取消收藏"
            } else {
                "加入我的收藏"
            });
        if favorite || flag.hovered() || response.hovered() || self.touch {
            ui.painter()
                .circle_filled(star.center(), 14., C::from_white_alpha(225));
            glyph(
                ui,
                star,
                Icon::Star,
                18.,
                if favorite {
                    C::from_rgb(190, 121, 9)
                } else {
                    C::from_gray(89)
                },
            );
        }
        if flag.clicked() {
            self.mark(std::slice::from_ref(&id), |m| m.star = !favorite);
            return;
        }
        if self.task.is_none()
            && !self.loupe
            && self.form.is_none()
            && !self.cards[index].deleted
            && response.is_pointer_button_down_on()
            && let Some((pos, time)) = ui.input(|i| {
                i.pointer
                    .primary_pressed()
                    .then_some((i.pointer.press_origin()?, i.time))
            })
            && !star.contains(pos)
        {
            self.dragging.begin(&id, pos, time, self.touch);
        }
        if response.clicked() || response.secondary_clicked() || crate::widgets::double(&response) {
            let range = response.clicked() && ui.input(|i| i.modifiers.shift);
            if range {
                self.select_range(index);
            }
            if response.secondary_clicked() && !checked {
                self.checked.clear();
            }
            self.choose(id.clone());
            if response.clicked() && !range {
                if ui.input(|i| i.modifiers.command) {
                    self.many = true;
                }
                if self.many {
                    if !self.checked.remove(&id) {
                        self.checked.insert(id.clone());
                    }
                } else if crate::widgets::double(&response) {
                    if quick {
                        self.activate_default();
                    } else {
                        self.loupe = true;
                    }
                } else if !quick {
                    self.detail = true;
                    if self.previous_width < 1110. {
                        self.side = false;
                    }
                    ui.ctx().request_repaint();
                }
            }
        }
        let card = &self.cards[index];
        let description = format!(
            "{} · {} × {} px",
            card.title, card.meta.width, card.meta.height
        );
        response.clone().on_hover_text(description);
        response.context_menu(|ui| {
            if self.cards[index].deleted {
                if ui.button("恢复素材").clicked() {
                    self.choose(id.clone());
                    self.context_trash(&id);
                    ui.close_menu();
                }
                if self.cards[index].origin == Origin::Local && !self.many
                    && ui.button("永久删除…").clicked()
                {
                    self.choose(id.clone());
                    self.confirm_purge();
                    ui.close_menu();
                }
                return;
            }
            if ui.button("删除素材…    Delete").clicked() {
                self.choose(id.clone());
                self.context_trash(&id);
                ui.close_menu();
            }
            ui.separator();
            if ui.button("查看原图    空格").clicked() {
                self.choose(id.clone());
                self.loupe = true;
                ui.close_menu();
            }
            if ui.button("使用素材    Enter").clicked() {
                self.choose(id.clone());
                self.activate_default();
                ui.close_menu();
            }
            if ui.button("编辑名称、标签或文件夹    F2").clicked() {
                self.choose(id.clone());
                self.edit_selected();
                ui.close_menu();
            }
            if ui
                .button(if favorite {
                    "取消收藏"
                } else {
                    "加入我的收藏"
                })
                .clicked()
            {
                self.choose(id.clone());
                self.star();
                ui.close_menu();
            }
            if self.cards[index].origin != Origin::Brush {
                if ui.button("置入为新图层").clicked() {
                    self.choose(id.clone());
                    self.apply_selected(false);
                    ui.close_menu();
                }
                if ui.button("悬浮参考图").clicked() {
                    self.choose(id.clone());
                    self.target(Action::Pin);
                    ui.close_menu();
                }
                if ui.button("作为独立工程打开").clicked() {
                    self.choose(id.clone());
                    self.apply_selected(true);
                    ui.close_menu();
                }
                if ui.button("保存原图 PNG…").clicked() {
                    self.choose(id.clone());
                    self.target(Action::Export(Export::Png));
                    ui.close_menu();
                }
                if ui.button("导出素材…").clicked() {
                    self.choose(id.clone());
                    self.target(Action::Export(Export::Material));
                    ui.close_menu();
                }
            }
            if self.book.marks.contains_key(&id) && ui.button("重置属性…").clicked() {
                self.choose(id.clone());
                self.reset_selected();
                ui.close_menu();
            }
            if ui
                .button(if self.cards[index].hidden {
                    "恢复显示"
                } else {
                    "隐藏素材"
                })
                .clicked()
            {
                self.choose(id);
                self.hide_selected();
                ui.close_menu();
            }
        });
    }
    fn context_trash(&mut self, id: &str) {
        if self.many && !self.checked.contains(id) {
            self.checked.clear();
            self.checked.insert(id.to_owned());
        }
        self.trash_action();
    }
    pub(super) fn select_range(&mut self, index: usize) {
        let list = &self.results.list;
        let Some(end) = list.iter().position(|i| *i == index) else {
            return;
        };
        let start = self
            .selected()
            .and_then(|n| list.iter().position(|i| *i == n))
            .unwrap_or(end);
        self.many = true;
        for &n in &list[start.min(end)..=start.max(end)] {
            self.checked.insert(self.cards[n].id().to_owned());
        }
    }
    pub(super) fn reset_selected(&mut self) {
        let ids = self.selected_ids();
        if !ids.is_empty() {
            self.form = Some(Form::Reset(ids));
        }
    }
    pub(super) fn activate_default(&mut self) {
        if self.query.scope == Scope::Trash { self.loupe = true; return; }
        if self.choosing_pattern&&let Some(i)=self.selected()&&self.cards[i].origin!=Origin::Brush{
            self.target(Action::Pattern(Box::new(self.cards[i].clone())));
            return;
        }
        if self.query.scope != Scope::Surface
            && let [n] = self.chosen().as_slice()
            && self.cards[*n].kind == Kind::Tip
        {
            self.target(Action::Texture {
                paper: false,
                card: Box::new(self.cards[*n].clone()),
            });
            return;
        }
        self.apply_selected(false);
    }
    pub(super) fn apply_selected(&mut self, new: bool) {
        let selection = self.chosen();
        if selection.len() == 1 && self.cards[selection[0]].origin == Origin::Brush {
            self.target(Action::UseBrush(self.cards[selection[0]].id().to_owned()));
            return;
        }
        if selection.is_empty() || selection.len() > 64 {
            self.fail("请选择 1 至 64 项图像素材");
            return;
        }
        if selection
            .iter()
            .any(|i| self.cards[*i].origin == Origin::Brush)
        {
            self.fail("分层置入时请只选择图像素材");
            return;
        }
        let items = selection
            .into_iter()
            .map(|i| self.cards[i].clone())
            .collect();
        self.target(Action::Place {
            new,
            items,
            at: None,
        });
    }
    pub(super) fn star(&mut self) {
        let ids = self.selected_ids();
        let add = ids
            .iter()
            .any(|id| !self.book.marks.get(id).is_some_and(|m| m.star));
        self.mark(&ids, |m| m.star = add);
    }
    pub(super) fn edit_selected(&mut self) {
        let Some(n) = self.chosen().first().copied() else {
            return;
        };
        let item = &self.cards[n];
        let ids = self.selected_ids();
        let one = ids.len() == 1;
        self.form = Some(Form::Card {
            ids,
            title: item.title.clone(),
            keywords: if one {
                item.keywords.join(" ")
            } else {
                String::new()
            },
            kind: item.kind,
            folder: if one { item.folder.clone() } else { "-".into() },
            replace: one,
        });
    }
    pub(super) fn hide_selected(&mut self) {
        let ids = self.selected_ids();
        if self.query.scope == Scope::Hidden {
            self.mark(&ids, |m| m.hidden = false);
        } else {
            self.form = Some(Form::Hide(ids));
        }
    }
}
