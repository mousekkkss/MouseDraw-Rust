use super::*;
use model::{Axis, Space};

#[derive(Default)]
pub(super) struct GridCache {
    key: Option<(model::Grid, usize, bool, Model, Rgb)>,
    values: Vec<Rgb>,
}
impl GridCache {
    fn values(
        &mut self,
        grid: &model::Grid,
        n: usize,
        middle: bool,
        mode: Model,
        base: Rgb,
    ) -> &[Rgb] {
        let id = (
            grid.clone(),
            n,
            middle,
            mode,
            if middle { [0; 3] } else { base },
        );
        if self.key.as_ref() != Some(&id) {
            self.values = grid.entries(n, middle, base, mode);
            self.key = Some(id);
        }
        &self.values
    }
}

// A procedural local starter palette. No swatch files or imported artwork.
const START: [[u8; 3]; 24] = [
    [18, 20, 26],
    [61, 64, 78],
    [119, 123, 137],
    [177, 181, 184],
    [219, 218, 214],
    [255, 255, 255],
    [255, 240, 210],
    [229, 174, 139],
    [166, 23, 43],
    [234, 81, 84],
    [254, 147, 91],
    [252, 192, 88],
    [255, 218, 102],
    [135, 182, 93],
    [25, 136, 119],
    [116, 198, 184],
    [47, 103, 151],
    [134, 183, 236],
    [98, 85, 174],
    [165, 140, 216],
    [219, 146, 186],
    [179, 91, 120],
    [144, 88, 73],
    [84, 63, 55],
];
fn starter(index: usize) -> Rgb {
    if index < 24 {
        return START[index];
    }
    let (s, v) = [(0.35, 1.), (1., 1.), (0.8, 0.71), (0.65, 0.39)][((index - 24) / 12) % 4];
    rgb([(index % 12) as f32 / 12., s, v])
}

pub(super) fn insert(custom: &mut Vec<Rgb>, colors: &[Rgb]) -> usize {
    let free = 512usize.saturating_sub(custom.len());
    if free == 0 {
        return 0;
    }
    let mut existing: std::collections::HashSet<Rgb> = custom.iter().copied().collect();
    let add: Vec<_> = colors
        .iter()
        .copied()
        .filter(|c| existing.insert(*c))
        .take(free)
        .collect();
    let count = add.len();
    custom.splice(..0, add);
    count
}
fn save(custom: &mut Vec<Rgb>, values: &[Rgb], desk: &mut Desk) {
    let n = insert(custom, values);
    desk.message = match (n, custom.len()) {
        (_, 512) => format!("新增 {n} 色，本机色板已满（512 色）"),
        (0, _) => "本机色板已有这些颜色".into(),
        _ => format!("已加入本机色板 · {n} 色"),
    };
}

fn swatch(ui: &Ui, r: Rect, ink: Rgb, selected: bool, round: f32) {
    ui.painter().rect_filled(r, round, color(ink));
    if selected {
        ui.painter().rect_stroke(
            r.shrink(1.),
            round,
            Stroke::new(2.7, C::from_black_alpha(155)),
            StrokeKind::Inside,
        );
        ui.painter().rect_stroke(
            r.shrink(2.),
            round,
            Stroke::new(1.25, C::WHITE),
            StrokeKind::Inside,
        );
    }
}
fn item_at(r: Rect, n: usize, p: Pos2) -> usize {
    let col = (((p.x - r.left()) / r.width() * n as f32) as usize).min(n - 1);
    let row = (((p.y - r.top()) / r.height() * n as f32) as usize).min(n - 1);
    col + n * row
}

impl Colors {
    pub(super) fn strip(
        &mut self,
        ui: &mut Ui,
        desk: &mut Desk,
        custom: &[Rgb],
        _c: Chrome,
        rows: usize,
    ) {
        let w = ui.available_width();
        let h = if rows == 1 { 38. } else { 29. };
        let (r, _) = ui.allocate_exact_size(vec2(w, h * rows as f32), Sense::hover());
        let gap = if rows == 1 { 4. } else { 1. };
        let current = self.get(desk);
        for i in 0..rows * 8 {
            let x = r.left() + (i % 8) as f32 * w / 8.;
            let y = r.top() + (i / 8) as f32 * h;
            let chip = cell(x, y, w / 8. - gap, h - gap);
            let active = self.library.current();
            let named = active.and_then(|book| book.colors.get(i));
            let value = if let Some(c) = named {
                c.rgb
            } else if active.is_some() {
                continue;
            } else {
                custom
                    .get(i)
                    .copied()
                    .unwrap_or_else(|| starter(i - custom.len()))
            };
            let hit = ui
                .interact(chip, ui.make_persistent_id(("strip", i)), Sense::click())
                .on_hover_text(named.map_or_else(|| hex(value), library::Chip::describe));
            swatch(
                ui,
                chip,
                value,
                current == value || hit.hovered(),
                if rows == 1 { 7. } else { 1. },
            );
            if hit.clicked() {
                self.choose_chip(desk, value, named.is_some_and(|v| v.transparent));
            }
        }
    }

    pub(super) fn collection(
        &mut self,
        ui: &mut Ui,
        desk: &mut Desk,
        custom: &mut Vec<Rgb>,
        c: Chrome,
        history: bool,
    ) {
        let current = self.get(desk);
        let mut erase = None;
        let mut replace = None;
        let mut edit = None;
        if history {
            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().interact_size.y = 30.;
                ui.label(format!("最近 {} 色", self.settings.history.len()));
                if ui.button("转入自定义").clicked() {
                    save(custom, &self.settings.history, desk);
                }
                if ui.button("新建色板").clicked() {
                    let entries = self.settings.history.clone();
                    self.new_book("历史色", &entries, desk);
                }
                if !self.settings.history.is_empty() {
                    if self.panel.clear_history {
                        if ui.button("确认清空").clicked() {
                            self.recent.clear(&mut self.settings);
                            self.panel.clear_history = false;
                        }
                        if ui.button("取消").clicked() {
                            self.panel.clear_history = false;
                        }
                    } else if ui.button("清空").clicked() {
                        self.panel.clear_history = true;
                    }
                }
                if ui.selectable_label(self.panel.manage, "管理").clicked() {
                    self.panel.manage = !self.panel.manage;
                }
            });
        } else {
            self.book_tools(ui, desk, custom);
            if self.books.editing() {
                return;
            }
        }
        let entries = if history {
            &self.settings.history[..]
        } else {
            &custom[..]
        };
        let active = if history {
            None
        } else {
            self.library.current()
        };
        let count = active.map_or(
            entries.len() + if !history && !self.custom_only { 72 } else { 0 },
            |v| v.colors.len(),
        );
        if count == 0 {
            ui.add_space(12.);
            ui.colored_label(
                c.sub,
                if history {
                    "落笔或调色后，最近使用的颜色会显示在这里。"
                } else {
                    "点「＋ 当前色」向色板添加颜色。"
                },
            );
            return;
        }
        let removing = if history {
            self.panel.manage
        } else {
            self.books.manage && active.is_none()
        };
        if removing {
            ui.colored_label(c.sub, "点按带角标的色块移除。再次点「管理」退出。");
        }
        let width = ui.available_width();
        let cols = ((width / 36.) as usize).clamp(3, 14);
        let side = width / cols as f32;
        let (r, _) = ui.allocate_exact_size(
            vec2(width, side * count.div_ceil(cols) as f32),
            Sense::hover(),
        );
        let clip = ui.clip_rect().intersect(r);
        let first = (((clip.top() - r.top()) / side) as usize * cols).min(count);
        let last = (((clip.bottom() - r.top()) / side).ceil() as usize * cols).min(count);
        for i in first..last {
            let chip = cell(
                r.left() + (i % cols) as f32 * side,
                r.top() + (i / cols) as f32 * side,
                side - 3.,
                side - 3.,
            );
            let named = active.and_then(|set| set.colors.get(i));
            let stored = named.is_some() || i < entries.len();
            let ink = named
                .map(|v| v.rgb)
                .or_else(|| entries.get(i).copied())
                .unwrap_or_else(|| starter(i - entries.len()));
            let hit = ui
                .interact(chip, ui.make_persistent_id(("local", i)), Sense::click())
                .on_hover_text(named.map_or_else(|| hex(ink), library::Chip::describe));
            swatch(ui, chip, ink, ink == current || hit.hovered(), 5.);
            if removing && stored {
                let corner = chip.right_top() + vec2(-8., 8.);
                ui.painter()
                    .circle_filled(corner, 7., C::from_black_alpha(150));
                glyph(
                    ui,
                    Rect::from_center_size(corner, vec2(14., 14.)),
                    Icon::X,
                    11.,
                    C::WHITE,
                );
            } else if let Some(item) = named {
                if item.kind != library::Kind::Normal {
                    let corner = chip.right_bottom() - vec2(6., 6.);
                    ui.painter()
                        .circle(corner, 3.5, C::WHITE, Stroke::new(1., C::BLACK));
                    if item.kind == library::Kind::Spot {
                        ui.painter().circle_filled(corner, 1.5, C::BLACK);
                    }
                }
                if item.transparent {
                    ui.painter().line_segment(
                        [chip.left_bottom(), chip.right_top()],
                        Stroke::new(2., C::RED),
                    );
                }
            }
            if hit.clicked() {
                if stored && removing {
                    erase = Some(i);
                } else if stored && !history && ui.input(|i| i.modifiers.alt) {
                    replace = Some(i);
                } else if named.is_some() && self.books.manage {
                    edit = Some(i);
                } else {
                    self.choose_chip(desk, ink, named.is_some_and(|v| v.transparent));
                }
            }
            hit.context_menu(|ui| {
                if command(ui, "复制色值", true) {
                    ui.ctx().copy_text(hex(ink));
                }
                if named.is_some() && command(ui, "编辑名称、分组与类型", true) {
                    edit = Some(i);
                }
                if stored && !history && command(ui, "替换为当前颜色", true) {
                    replace = Some(i);
                }
                if stored && command(ui, "移除此颜色", true) {
                    erase = Some(i);
                }
            });
        }
        if let Some(i) = erase {
            if history {
                self.settings.history.remove(i);
            } else if let Some(list) = self.library.colors() {
                list.remove(i);
                self.books.reset();
            } else {
                custom.remove(i);
            }
        } else if let Some(i) = replace {
            if self.library.current().is_some() {
                self.write_current(desk, i);
                self.books.reset();
            } else if let Some(dest) = custom.iter().position(|v| *v == current) {
                custom.swap(i, dest);
            } else {
                custom[i] = current;
            }
        } else if let Some(i) = edit {
            self.edit_chip(i);
            ui.scroll_to_rect(
                Rect::from_min_size(r.min, vec2(20., 20.)),
                Some(egui::Align::Max),
            );
        }
    }

    pub(super) fn relations(
        &mut self,
        ui: &mut Ui,
        desk: &mut Desk,
        custom: &mut Vec<Rgb>,
        c: Chrome,
        middle: bool,
    ) {
        let mut save_now = false;
        let mut quick = false;
        let current = self.get(desk);
        let grid = &mut self.settings.grid;
        let corners =
            grid.corners
                .get_or_insert([desk.color, desk.background, [255; 3], [23, 25, 39]]);
        if middle {
            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().interact_size.y = 29.;
                egui::ComboBox::from_id_salt("interpolate")
                    .selected_text(grid.space.label())
                    .width(107.)
                    .show_ui(ui, |ui| {
                        for mode in [Space::Rgb, Space::Linear, Space::Lab] {
                            ui.selectable_value(&mut grid.space, mode, mode.label());
                        }
                    });
                if ui.button("交换左右").clicked() {
                    corners.swap(0, 1);
                    corners.swap(2, 3);
                }
                if ui.button("重设").clicked() {
                    *corners = [desk.color, desk.background, [255; 3], [23, 25, 39]];
                }
            });
        } else {
            ui.horizontal_wrapped(|ui| {
                let (r, _) = ui.allocate_exact_size(vec2(28., 28.), Sense::hover());
                swatch(ui, r, self.panel.lock.unwrap_or(current), false, 4.);
                if ui
                    .selectable_label(self.panel.lock.is_some(), "锁定基色")
                    .clicked()
                {
                    self.panel.lock = if self.panel.lock.is_some() {
                        None
                    } else {
                        Some(current)
                    };
                }
                if ui.button("复位").clicked() {
                    grid.axes = [Axis::Sat, Axis::Value];
                    grid.spread = [36, 36];
                }
            });
        }
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().interact_size.y = 29.;
            let desc = if grid.pixel > 0 {
                format!("{} px", grid.pixel)
            } else {
                format!("{} × {}", grid.side, grid.side)
            };
            egui::ComboBox::from_id_salt("tile-count")
                .width(84.)
                .selected_text(desc)
                .show_ui(ui, |ui| {
                    for n in [5, 9, 10, 20, 30] {
                        if ui
                            .selectable_label(
                                grid.side == n && grid.pixel == 0,
                                format!("{n} × {n}"),
                            )
                            .clicked()
                        {
                            grid.side = n;
                            grid.pixel = 0;
                        }
                    }
                    for px in [7, 10, 15] {
                        ui.selectable_value(&mut grid.pixel, px, format!("{px} px"));
                    }
                });
            ui.checkbox(&mut grid.lines, "网格线");
            if ui.button("转入色板").clicked() {
                save_now = true;
            }
            if ui.button("加入自定义").clicked() {
                quick = true;
            }
        });
        let side = ui.available_width().min(370.);
        let n = grid.count(side);
        let colors = self.grid_cache.values(
            grid,
            n,
            middle,
            self.settings.model,
            self.panel.lock.unwrap_or(current),
        );
        if quick {
            save(custom, colors, desk);
        }
        let new_book = save_now.then(|| colors.to_vec());
        let (r, response) = ui.allocate_exact_size(vec2(side, side), Sense::click_and_drag());
        let step = side / n as f32;
        let indices = [0, n - 1, n * (n - 1), n * n - 1];
        let selected = response
            .interact_pointer_pos()
            .or_else(|| response.hover_pos())
            .map(|p| item_at(r, n, p));
        let mut mesh = Mesh::default();
        let mut highlight = None;
        for (i, &ink) in colors.iter().enumerate() {
            let gap = if grid.lines { 1. } else { 0. };
            let chip = cell(
                r.left() + (i % n) as f32 * step,
                r.top() + (i / n) as f32 * step,
                step - gap,
                step - gap,
            );
            if !ui.is_rect_visible(chip) {
                continue;
            }
            mesh.add_colored_rect(chip, color(ink));
            if Some(i) == selected {
                highlight = Some((chip, ink));
            }
            if middle && indices.contains(&i) {
                let start = mesh.vertices.len() as u32;
                for p in [
                    chip.min,
                    chip.min + vec2(step * 0.32, 0.),
                    chip.min + vec2(0., step * 0.32),
                ] {
                    mesh.colored_vertex(p, C::from_white_alpha(220));
                }
                mesh.add_triangle(start, start + 1, start + 2);
            }
        }
        ui.painter().add(mesh);
        if let Some((chip, value)) = highlight {
            swatch(ui, chip, value, true, 0.);
        }
        let mut pick = None;
        if (response.clicked() || response.drag_stopped())
            && let Some(i) = selected
        {
            if middle && let Some(corner) = indices.iter().position(|j| *j == i) {
                grid.corners.as_mut().unwrap()[corner] = current;
            } else {
                pick = Some(colors[i]);
            }
        }
        if let Some(index) = selected {
            response.on_hover_text(hex(colors[index]));
        }
        if let Some(ink) = pick {
            self.set(desk, ink);
        }
        if let Some(values) = new_book {
            self.new_book(if middle { "中间色" } else { "近似色" }, &values, desk);
        }
        if middle {
            ui.colored_label(c.sub, "点四角写入当前色，点其他色格取色。");
        } else {
            for i in 0..2 {
                let grid = &mut self.settings.grid;
                ui.horizontal_wrapped(|ui| {
                    ui.label(if i == 0 { "横" } else { "纵" });
                    egui::ComboBox::from_id_salt(("axis", i))
                        .width(93.)
                        .selected_text(grid.axes[i].label())
                        .show_ui(ui, |ui| {
                            for axis in Axis::ALL {
                                ui.selectable_value(&mut grid.axes[i], axis, axis.label());
                            }
                        });
                    ui.spacing_mut().slider_width = (ui.available_width() - 56.).clamp(65., 180.);
                    ui.add(egui::Slider::new(&mut grid.spread[i], 0..=100).suffix("%"));
                });
            }
        }
    }
}
