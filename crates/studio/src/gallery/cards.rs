use super::skin::{btn, diamond, icon, label, text_button};
use super::*;
use egui::epaint::{Mesh, Vertex};

pub(super) fn bytes(n: u64) -> String {
    if n < 1024 {
        format!("{n} B")
    } else if n < 1 << 20 {
        format!("{:.1} KB", n as f64 / 1024.)
    } else if n < 1 << 30 {
        format!("{:.1} MB", n as f64 / 1048576.)
    } else {
        format!("{:.2} GB", n as f64 / 1073741824.)
    }
}
pub(super) fn date(ms: u64) -> String {
    if ms == 0 {
        return "—".into();
    }
    let day = ms / 86_400_000 + 719468;
    let era = day / 146097;
    let d = day % 146097;
    let years = (d - d / 1460 + d / 36524 - d / 146096) / 365;
    let ordinal = d - (365 * years + years / 4 - years / 100);
    let mp = (5 * ordinal + 2) / 153;
    let number = ordinal - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = era * 400 + years + u64::from(month < 3);
    format!(
        "{year:04}/{month:02}/{number:02} {:02}:{:02}",
        ms / 3_600_000 % 24,
        ms / 60_000 % 60
    )
}
fn corners(r: Rect, amount: f32) -> [Pos2; 6] {
    let d = vec2(r.width() * 0.08, r.height() * 0.12) * amount;
    [
        r.left_top() + vec2(d.x, 0.),
        r.right_top(),
        r.right_bottom() - vec2(0., d.y),
        r.right_bottom() - vec2(d.x, 0.),
        r.left_bottom(),
        r.left_top() + vec2(0., d.y),
    ]
}
fn frame(ui: &Ui, r: Rect, c: C) {
    ui.painter().add(Shape::convex_polygon(
        corners(r, 1.).to_vec(),
        c,
        Stroke::NONE,
    ));
}
pub(super) fn fitted(r: Rect, texture: &egui::TextureHandle) -> Rect {
    let size = texture.size_vec2();
    Rect::from_center_size(
        r.center(),
        size * (r.width() / size.x).min(r.height() / size.y),
    )
}
pub(super) fn image(ui: &Ui, r: Rect, thumb: &cache::Thumb, slide: bool, opacity: f32) {
    let src = thumb.texture.size_vec2();
    let crop = if slide {
        Rect::from_center_size(
            r.center(),
            src * (r.width() / src.x).max(r.height() / src.y),
        )
    } else {
        fitted(r, &thumb.texture)
    };
    let color = C::WHITE.gamma_multiply(opacity);
    let mut mesh = Mesh::with_texture(thumb.texture.id());
    if slide {
        for p in corners(r, 1.) {
            let uv = (p - crop.min) / crop.size();
            mesh.vertices.push(Vertex {
                pos: p,
                uv: pos2(uv.x, uv.y),
                color,
            });
        }
        mesh.indices.extend([0, 1, 2, 0, 2, 3, 0, 3, 4, 0, 4, 5]);
    } else {
        mesh.add_rect_with_uv(crop, Rect::from_min_max(Pos2::ZERO, pos2(1., 1.)), color);
    }
    ui.painter().add(mesh);
}
fn fallback(ui: &Ui, r: Rect, c: &Card) {
    let symbol = match c.kind {
        Kind::Folder => Icon::Folder,
        Kind::Picture => Icon::FileImage,
        Kind::Stack => Icon::Layers,
        _ => Icon::File,
    };
    let size = (r.height() * 0.3).clamp(13., 46.);
    glyph(
        ui,
        Rect::from_center_size(
            r.center() - vec2(0., if r.height() > 86. { 9. } else { 0. }),
            Vec2::splat(size),
        ),
        symbol,
        size,
        color(ui).sub,
    );
    if r.height() > 86. {
        label(
            ui,
            cell(r.left(), r.center().y + size * 0.4, r.width(), 25.),
            Align2::CENTER_CENTER,
            12.,
            color(ui).sub,
            &c.label(),
        );
    }
}
fn interpolated(mut n: f32, values: [f32; 7]) -> f32 {
    n = n.abs().min(6.);
    let i = n as usize;
    if i >= 6 {
        values[6]
    } else {
        values[i] + (values[i + 1] - values[i]) * n.fract()
    }
}
impl Gallery {
    pub(super) fn orbit(&mut self, ui: &mut Ui, desk: &Desk, r: Rect, narrow: bool) {
        let (w, h) = (ui.max_rect().width(), ui.max_rect().height());
        let short = h <= 720.;
        let tall = narrow && h >= 900. && h > w * 1.2;
        let landscape = short && !narrow && w >= 960. && h >= 580.;
        let n = self.page.items.len();
        let mut caption = if landscape {
            103.
        } else if short {
            94.
        } else {
            123.
        };
        let mut pager = if n < 2 {
            0.
        } else if short {
            45.
        } else {
            67.
        };
        if r.height() < 265. {
            caption = 70.;
            pager = if n > 1 { 30. } else { 0. };
        }
        let orbit_h = (r.height() - caption - pager)
            .min(if tall {
                h * 0.477
            } else if narrow {
                h * 0.42
            } else {
                h * 0.62
            })
            .max(24.);
        let inset = if tall {
            0.045 * h
        } else if narrow {
            0.07 * h
        } else {
            0.
        };
        let top = r.top() + ((r.height() - orbit_h - caption - pager - inset) * 0.5).max(0.);
        let orbit = cell(r.left(), top, r.width(), orbit_h);
        self.gesture.area = orbit;
        let af = pos2(orbit.center().x, top + orbit_h * 0.53);
        let width = if narrow {
            (r.width() * 0.70).min(h * 0.52)
        } else if short {
            (r.width() * 0.54).min(h * 0.51)
        } else if w <= 1180. {
            (r.width() * 0.59).min(h * 0.57)
        } else {
            (r.width() * 0.52).min(h * 0.55)
        };
        let height = (width
            / if !narrow && !short && w > 1180. {
                1.57
            } else {
                1.52
            })
        .min(orbit_h * 0.84);
        let c = color(ui);
        let pointer = ui
            .input(|i| i.pointer.interact_pos())
            .or(self.gesture.released.take());
        if !self.modal() && ui.rect_contains_pointer(orbit) {
            let delta = ui.input(|i| i.raw_scroll_delta);
            let motion = if delta.y.abs() > delta.x.abs() {
                delta.y
            } else {
                delta.x
            };
            if motion.abs() > 4.
                && self
                    .wheel
                    .is_none_or(|t| t.elapsed() >= Duration::from_millis(190))
            {
                self.wheel = Some(Instant::now());
                self.step(if motion < 0. { 1 } else { -1 });
            }
        }
        let mut ellipse = Vec::with_capacity(81);
        for i in 0..=80 {
            let (s, k) = (std::f32::consts::TAU * i as f32 / 80.).sin_cos();
            ellipse.push(pos2(
                af.x + k * r.width() * 0.45,
                top + orbit_h * (0.47 + s * 0.26),
            ));
        }
        let ring = if ui.visuals().dark_mode {
            C::from_rgba_premultiplied(15, 15, 16, 32)
        } else {
            skin::white(150)
        };
        ui.painter()
            .add(Shape::line(ellipse, Stroke::new(1., ring)));
        if n > 2 {
            for i in -10..=10 {
                let (s, k) = (std::f32::consts::PI * i as f32 / 20.).sin_cos();
                let x = af.x + s * 0.44 * r.width();
                let y = top + (0.42 - 0.305 * k) * orbit_h;
                let width = r.width() * 0.1 * (1.05 - 0.5 * k);
                let col = if ui.visuals().dark_mode {
                    let tint = 10 + (s.abs() * 9.) as u8;
                    C::from_rgba_premultiplied(tint, tint, tint + 1, tint * 2)
                } else {
                    C::from_black_alpha(7 + (s.abs() * 23.) as u8)
                };
                frame(
                    ui,
                    Rect::from_center_size(pos2(x, y), vec2(width, width / 1.65)),
                    col,
                );
            }
        }
        let drift = if let Some((dir, t)) = self.transitioning {
            let progress = (t.elapsed().as_secs_f32() / 0.55).min(1.);
            if progress < 1. && !desk.shell.options.reduced {
                ui.ctx().request_repaint();
            }
            if desk.shell.options.reduced {
                0.
            } else {
                dir as f32 * (1. - progress).powi(4)
            }
        } else {
            0.
        };
        let mut slides = Vec::with_capacity(13);
        for d in -(((n - 1) / 2).min(6) as i32)..=(n / 2).min(6) as i32 {
            let i = (self.choose.focus as i32 + d).rem_euclid(n as i32) as usize;
            let mut axis = d as f32 + drift;
            if axis > n as f32 / 2. {
                axis -= n as f32;
            }
            if axis < -(n as f32 / 2.) {
                axis += n as f32;
            }
            let offset =
                interpolated(axis, [0., 0.59, 0.83, 0.92, 0.85, 0.74, 0.51]) * axis.signum();
            let y = interpolated(axis, [0., -0.08, -0.25, -0.42, -0.54, -0.62, -0.66]);
            let scale = interpolated(axis, [1., 0.74, 0.5, 0.35, 0.26, 0.20, 0.16]);
            let alpha = interpolated(axis, [1., 0.84, 0.62, 0.44, 0.36, 0.26, 0.20]);
            let center = af + vec2(width * offset * 1.022, height * y);
            let rect = Rect::from_center_size(center, vec2(width, height) * scale);
            slides.push((i, rect, alpha));
        }
        slides.sort_by(|a, b| a.2.total_cmp(&b.2));
        let current = self.current().unwrap();
        let mut info = None;
        let mut under = None;
        for (index, rect, alpha) in slides {
            let card = self.page.items[index].clone();
            let front = index == self.choose.focus;
            if pointer.is_some_and(|p| rect.contains(p)) {
                under = Some(index);
            }
            let hovered = front && under == Some(index);
            let slide = if hovered {
                rect.translate(vec2(0., -3.))
            } else {
                rect
            };
            for i in 1..=6 {
                let ghost = slide
                    .translate(vec2(0., if front { 12. } else { 7. }))
                    .expand(i as f32 * 1.7);
                frame(
                    ui,
                    ghost,
                    C::from_black_alpha(if front {
                        if ui.visuals().dark_mode { 12 } else { 5 }
                    } else {
                        3
                    }),
                );
            }
            frame(ui, slide, c.sheet.gamma_multiply(alpha));
            let inner = slide.shrink((3.8 * alpha).min(height * 0.09));
            if let Some(thumb) = self.cache.get(
                ui,
                &card,
                if front && self.preview.is_none() {
                    1024
                } else {
                    0
                },
            ) {
                image(ui, inner, &thumb, true, alpha);
                if front {
                    info = Some(thumb.info);
                }
            } else {
                fallback(ui, inner, &card);
            }
            if front && height > 64. {
                let mark = slide.left_top() + vec2(14., 7.);
                diamond(
                    ui,
                    mark,
                    16.,
                    C::from_rgb(120, 12, 26),
                    C::from_rgb(219, 142, 153),
                );
                diamond(ui, mark, 13., C::from_rgb(149, 17, 39), C::WHITE);
                diamond(
                    ui,
                    mark,
                    10.,
                    C::from_rgb(178, 28, 49),
                    C::from_rgb(192, 35, 52),
                );
                let tag = if matches!(card.kind, Kind::Study(_)) {
                    "示例".into()
                } else {
                    card.label()
                };
                let badge = cell(
                    inner.left(),
                    inner.bottom() - 25.,
                    (tag.chars().count() * 13 + 28) as f32,
                    25.,
                );
                ui.painter()
                    .rect_filled(badge, 0., C::from_rgba_unmultiplied(32, 24, 33, 182));
                label(ui, badge, Align2::CENTER_CENTER, 12., C::WHITE, &tag);
                if hovered {
                    let r = cell(inner.right() - 43., inner.top() + 10., 32., 32.);
                    ui.painter().rect_filled(r, 1., C::WHITE);
                    glyph(ui, r, Icon::ArrowUpRight, 18., C::from_rgb(159, 19, 39));
                }
            }
        }
        let hit = ui.interact(
            orbit,
            ui.id().with("gallery-slide"),
            Sense::click_and_drag(),
        );
        if let Some(i) = under {
            if hit.hovered() {
                ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
            }
            if hit.clicked() && self.gesture.allow() {
                if i == self.choose.focus {
                    self.open_card(current.clone());
                } else {
                    let mut delta = i as i32 - self.choose.focus as i32;
                    if delta.unsigned_abs() as usize > n / 2 {
                        delta -= delta.signum() * n as i32;
                    }
                    self.step(delta);
                }
            } else if hit.secondary_clicked() {
                self.select(i);
                self.menu(self.page.items[i].clone());
            }
        }
        let detail = cell(r.left(), orbit.bottom(), r.width(), caption);
        self.caption(ui, detail, &current, info);
        if pager > 0. {
            let dy = if tall {
                (r.bottom() - detail.bottom() - pager).clamp(0., 10.)
            } else {
                0.
            };
            self.pager(
                ui,
                cell(r.left(), detail.bottom() + dy, r.width(), pager),
                n,
            );
        }
    }
    fn caption(&mut self, ui: &Ui, r: Rect, item: &Arc<Card>, info: Option<model::Info>) {
        let c = color(ui);
        let size = if r.height() < 100. {
            20.
        } else {
            (ui.max_rect().width() * 0.021).clamp(22., 38.)
        };
        let mid = r.center().x;
        let width = (item.title.chars().count() as f32 * (size + 1.5) + 7.).min(r.width() * 0.67);
        let y = r.top()
            + if r.height() < 80. {
                10.
            } else if r.height() > 110. && size > 24. {
                size * 0.66
            } else {
                size * 0.9
            };
        let stars = if item.virtual_row() { 0. } else { 31. };
        let title = cell(
            mid - (width + stars) / 2.,
            y - size * 0.72,
            width,
            size * 1.44,
        );
        label(ui, title, Align2::CENTER_CENTER, size, c.text, &item.title);
        if stars > 0.
            && icon(
                ui,
                cell(title.right(), y - 15., 30., 30.),
                "收藏",
                Icon::Star,
                self.state.stars.contains(&item.key),
            )
        {
            self.star(item);
        }
        for d in [-1., 1.] {
            let at = pos2(mid + d * ((width + stars) / 2. + 13.), y);
            ui.painter()
                .line_segment([at, at + vec2(d * 55., 0.)], Stroke::new(1., c.edge));
            diamond(ui, at, 4.4, c.sheet, c.sub);
        }
        let mut details = Vec::new();
        if let Kind::Study(i) = item.kind {
            details.push(model::STUDIES[i as usize].1.to_string());
        }
        if let Some(info) = info {
            details.push(format!("{} × {} px", info.width, info.height));
            if info.layers > 0 {
                details.push(format!("{} 个图层", info.layers));
            }
        }
        if !matches!(item.kind, Kind::Study(_)) {
            if item.kind == Kind::Stack {
                details.push(format!("{} 个工程", item.members.len()));
            }
            if item.kind != Kind::Folder {
                details.push(bytes(item.bytes));
            }
            details.push(date(item.time));
        }
        if r.height() > 78. {
            let cy = y + size * 0.8 + if r.height() > 110. { 14. } else { 10. };
            let painter = ui.painter().with_clip_rect(ui.clip_rect().intersect(r));
            let gap = if r.width() < 450. { 13. } else { 24. };
            let rows: Vec<_> = details
                .into_iter()
                .map(|line| {
                    painter.layout_no_wrap(
                        line,
                        FontId::proportional(if r.width() < 450. { 11. } else { 12. }),
                        c.sub,
                    )
                })
                .collect();
            let total = rows.iter().map(|g| g.size().x).sum::<f32>()
                + gap * rows.len().saturating_sub(1) as f32;
            let mut x = (mid - total * 0.5).max(r.left());
            for (i, galley) in rows.into_iter().enumerate() {
                if i > 0 {
                    diamond(ui, pos2(x + gap / 2., cy), 1.55, c.sub, c.sub);
                    x += gap;
                }
                let width = galley.size().x;
                painter.galley(pos2(x, cy - galley.size().y / 2.), galley, c.sub);
                x += width;
            }
        }
        let (symbol, action) = match item.kind {
            Kind::Study(_) => (Icon::PanelTopOpen, "打开练习图"),
            Kind::Stack => (Icon::Layers, "展开堆叠"),
            Kind::Folder => (Icon::FolderOpen, "进入文件夹"),
            Kind::Picture => (Icon::ImagePlus, "新建为工程"),
            Kind::Other => (Icon::Images, "打开素材库"),
            Kind::Project => (Icon::PanelTopOpen, "打开工程"),
        };
        let more = !matches!(item.kind, Kind::Study(_));
        let h = if r.height() < 100. { 34. } else { 43. };
        let main = cell(
            mid - 71. - if more { 20. } else { 0. },
            r.bottom() - h,
            143.,
            h,
        );
        if btn(ui, main, "打开所选", symbol, action, true, false).clicked() {
            self.open_card(item.clone());
        }
        if more
            && icon(
                ui,
                cell(main.right() + 6., main.top(), h, h),
                "工程操作",
                Icon::Ellipsis,
                false,
            )
        {
            self.menu(item.clone());
        }
    }
    fn pager(&mut self, ui: &Ui, r: Rect, n: usize) {
        let c = color(ui);
        let y = r.bottom() - r.height().min(42.) * 0.5;
        let step = if n <= 7 {
            if r.width() < 600. { 18. } else { 30. }
        } else {
            13.
        };
        let count = if n > 20 { 0 } else { n };
        let len = (step * count as f32).min((r.width() - 145.).max(15.));
        let start = r.center().x - len / 2.;
        let end = start + len;
        ui.painter().hline(start..=end, y, Stroke::new(1., c.edge));
        if icon(
            ui,
            cell(start - 77., y - 19., 38., 38.),
            "上一个",
            Icon::ChevronLeft,
            false,
        ) {
            self.step(-1);
        }
        if icon(
            ui,
            cell(end + 39., y - 19., 38., 38.),
            "下一个",
            Icon::ChevronRight,
            false,
        ) {
            self.step(1);
        }
        label(
            ui,
            cell(start - 44., y - 14., 43., 28.),
            Align2::CENTER_CENTER,
            14.,
            c.accent,
            &format!("{:02}", self.choose.focus + 1),
        );
        label(
            ui,
            cell(end + 1., y - 14., 43., 28.),
            Align2::CENTER_CENTER,
            12.,
            c.sub,
            &format!("{n:02}"),
        );
        for i in 0..count {
            let delta = len / count as f32;
            let center = pos2(start + (i as f32 + 0.5) * delta, y);
            let hit = ui.interact(
                Rect::from_center_size(center, vec2(delta, 28.)),
                ui.id().with(("page", i)),
                Sense::click(),
            );
            if hit.clicked() {
                self.step(i as i32 - self.choose.focus as i32);
            }
            if self.choose.focus == i {
                diamond(ui, center, 7., c.accent, c.accent);
            } else {
                diamond(
                    ui,
                    center,
                    5.,
                    c.sheet,
                    if hit.hovered() { c.accent } else { c.sub },
                );
            }
        }
    }

    fn columns(ui: &Ui, r: Rect, touch: bool) -> [Rect; 6] {
        let width = r.width();
        let actions = if touch { 86. } else { 68. };
        let sizes = if width < 450. {
            [0., 0., 0., 0., actions]
        } else if width < 565. {
            [0., 0., 112., 0., actions]
        } else if width < 752. {
            [0., 100., 117., 70., actions]
        } else {
            [
                width * 0.13,
                width * 0.17,
                width * 0.18,
                width * 0.11,
                actions,
            ]
        };
        let mut x = r.left() + 6.;
        let first = (width - 12. - sizes.iter().sum::<f32>()).max(70.);
        let _ = ui;
        std::array::from_fn(|i| {
            let w = if i == 0 { first } else { sizes[i - 1] };
            let part = cell(x, r.top(), w, r.height());
            x += w;
            part
        })
    }
    fn headings(&mut self, ui: &Ui, r: Rect, touch: bool) {
        let c = color(ui);
        ui.painter().rect_filled(r, 1., c.field);
        let parts = Self::columns(ui, r, touch);
        for (i, name, by) in [
            (0, "名称", Sort::Name),
            (1, "类型", Sort::Kind),
            (3, "修改时间", Sort::Time),
            (4, "大小", Sort::Size),
        ] {
            if parts[i].width() < 1. {
                continue;
            }
            let active = self.state.sort == by;
            let title = if active {
                format!("{} {}", name, if self.state.asc { "↑" } else { "↓" })
            } else {
                name.to_owned()
            };
            if text_button(ui, parts[i], name, &title, false) {
                self.sort(by);
            }
        }
        label(
            ui,
            parts[2],
            Align2::CENTER_CENTER,
            12.,
            c.sub,
            "尺寸 / 图层",
        );
    }
    pub(super) fn shelf(&mut self, ui: &mut Ui, r: Rect, touch: bool) {
        let grid = self.state.view == View::Grid;
        let n = self.page.items.len();
        let c = color(ui);
        let head = if grid { 0. } else { 40. };
        if !grid {
            self.headings(ui, cell(r.left(), r.top(), r.width() - 10., head), touch);
        }
        let body = cell(
            r.left(),
            r.top() + head,
            r.width() - 10.,
            (r.height() - head).max(1.),
        );
        self.gesture.area = body;
        if !self.modal() && ui.rect_contains_pointer(body) {
            let (wheel, ctrl) = ui.input(|i| {
                (
                    i.smooth_scroll_delta.y,
                    i.modifiers.command || i.modifiers.ctrl,
                )
            });
            if ctrl && grid {
                let raw = ui.input(|i| i.raw_scroll_delta.y);
                if raw != 0. {
                    let z = self.state.zoom;
                    self.update().zoom = (z * (raw * 0.002).exp()).clamp(0.62, 2.);
                }
            } else if wheel.abs() > 0.01 {
                self.gesture.speed = 0.;
                self.scroll = (self.scroll - wheel).max(0.);
            }
        }
        let m = model::Metrics::new(
            body.width(),
            ui.max_rect().width(),
            grid,
            touch,
            self.state.zoom,
        );
        if let Some(old) = self.metrics
            && old.columns != m.columns
        {
            let anchor = (self.scroll / old.pitch()).floor().max(0.) as usize * old.columns;
            self.scroll = (anchor / m.columns) as f32 * m.pitch();
        }
        self.metrics = Some(m);
        if std::mem::take(&mut self.choose.reveal) {
            let y = (self.choose.focus / m.columns) as f32 * m.pitch();
            if y < self.scroll {
                self.scroll = y;
            } else if y + m.height > self.scroll + body.height() {
                self.scroll = y + m.height - body.height() + 2.;
            }
        }
        let total = m.extent(n);
        let max = (total - body.height()).max(0.);
        if self.scroll <= 0. && self.gesture.speed < 0.
            || self.scroll >= max && self.gesture.speed > 0.
        {
            self.gesture.speed = 0.;
        }
        self.scroll = self.scroll.clamp(0., max);
        if max > 0. && body.height() > 20. {
            let bar = cell(body.right() + 1., body.top(), 9., body.height());
            let response =
                ui.interact(bar, ui.id().with("scroll-gallery"), Sense::click_and_drag());
            let thumb = (body.height() * body.height() / total).max(20.);
            let travel = (body.height() - thumb).max(1.);
            if response.is_pointer_button_down_on()
                && let Some(pos) = response.interact_pointer_pos()
            {
                self.scroll = max * ((pos.y - bar.top() - thumb / 2.) / travel).clamp(0., 1.);
            }
            let rect = cell(
                bar.left() + 2.,
                bar.top() + travel * self.scroll / max,
                5.,
                thumb,
            );
            ui.painter()
                .rect_filled(rect, 2., if response.hovered() { c.sub } else { c.edge });
        }
        let before = ui.clip_rect();
        ui.set_clip_rect(before.intersect(body));
        let modifier = ui.input(|i| i.modifiers);
        let range = m.visible(n, self.scroll, body.height());
        let images = if grid {
            self.page.items[range.clone()]
                .iter()
                .map(|item| item.members.len().clamp(1, 3))
                .sum()
        } else {
            range.len()
        };
        let high = self.cache.shelf(images, grid) && self.preview.is_none();
        // The primary pointer can be stationary on a button throughout a
        // pinch. Draw every control but apply the same gesture guard as the
        // card body, including secondary clicks generated by a long press.
        let allow_actions = self.gesture.allow();
        for index in range {
            let item = self.page.items[index].clone();
            let x = body.left() + (index % m.columns) as f32 * (m.width + m.gap);
            let y = body.top() + (index / m.columns) as f32 * m.pitch() - self.scroll;
            let rect = cell(x, y, m.width, m.height);
            let visible = rect.intersects(body);
            if !visible {
                // One overscan row on either side. Do not allocate widgets
                // or emit mesh vertices outside the clipped viewport.
                if y > body.top() - m.pitch() * 2. && y < body.bottom() + m.pitch() {
                    let _ = self.cache.get(ui, &item, 0);
                }
                continue;
            }
            let checked = self.choose.keys.contains(&item.key);
            let highlight = index == self.choose.focus || checked;
            let bg = if highlight {
                c.selected
            } else if ui.rect_contains_pointer(rect) {
                c.hover
            } else if ui.visuals().dark_mode {
                C::from_rgba_premultiplied(12, 12, 13, 32)
            } else {
                skin::white(130)
            };
            ui.painter().rect(
                rect,
                4.,
                bg,
                Stroke::new(
                    if highlight { 1.5 } else { 0.7 },
                    if highlight { c.accent } else { c.edge },
                ),
                StrokeKind::Inside,
            );
            let parts = Self::columns(ui, rect, touch);
            let small = if touch { 40. } else { 32. };
            let artwork = if grid {
                cell(x + 1., y + 1., m.width - 2., m.thumb)
            } else {
                cell(
                    x + 8.,
                    y + 7.,
                    if body.width() < 450. { 54. } else { 67. },
                    m.height - 14.,
                )
            };
            let actions = if grid {
                cell(
                    rect.right() - small * 2. - 3.,
                    rect.bottom() - small - 9.,
                    small * 2.,
                    small,
                )
            } else {
                cell(
                    parts[5].left(),
                    rect.center().y - small * 0.5,
                    small * 2.,
                    small,
                )
            };
            let mut parent = rect;
            if !grid {
                parent.max.x = actions.left();
            }
            let open_area = if grid {
                cell(x, y, m.width, m.thumb)
            } else {
                parent
            };
            let resp = ui.interact(
                open_area,
                ui.id().with(("open-card", index)),
                Sense::click(),
            );
            let mut pressed = resp.clicked();
            let mut context = resp.secondary_clicked();
            let annotation = if grid {
                cell(
                    x + 9.,
                    artwork.bottom() + 4.,
                    (if item.virtual_row() {
                        rect.right()
                    } else {
                        actions.left()
                    }) - x
                        - 11.,
                    m.height - m.thumb - 7.,
                )
            } else {
                cell(
                    artwork.right() + 9.,
                    y,
                    parts[0].right() - artwork.right() - 12.,
                    m.height,
                )
            };
            if grid {
                let name = ui.interact(annotation, ui.id().with(("label", index)), Sense::click());
                pressed |= name.clicked();
                context |= name.secondary_clicked();
            }
            if resp.hovered() {
                ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
            }
            let mut cover = artwork;
            let collage = grid && item.members.len() > 1;
            if collage {
                cover.max.x = cover.left() + artwork.width() * 0.69;
            }
            ui.painter().rect_filled(artwork, 1., c.field);
            let info = if let Some(thumb) = self.cache.get(
                ui,
                &item,
                if high && grid && cover.width() * ui.ctx().pixels_per_point() > 480. {
                    768
                } else {
                    0
                },
            ) {
                image(ui, cover, &thumb, false, 1.);
                Some(thumb.info)
            } else {
                fallback(ui, cover, &item);
                None
            };
            if collage {
                let side = item.members.len().min(3) - 1;
                let h = artwork.height() / side as f32;
                for (i, member) in item.members.iter().skip(1).take(side).enumerate() {
                    let strip = cell(
                        cover.right() + 2.,
                        artwork.top() + i as f32 * h,
                        artwork.right() - cover.right() - 3.,
                        h - 2.,
                    );
                    if let Some(t) = self.cache.get(ui, member, 0) {
                        image(ui, strip, &t, false, 1.);
                    }
                }
                let badge = cell(artwork.left() + 5., artwork.bottom() - 27., 49., 22.);
                ui.painter()
                    .rect_filled(badge, 3., C::from_black_alpha(160));
                glyph(
                    ui,
                    cell(badge.left() + 4., badge.top() + 4., 14., 14.),
                    Icon::Layers,
                    14.,
                    C::WHITE,
                );
                label(
                    ui,
                    cell(badge.left() + 22., badge.top(), 26., 22.),
                    Align2::CENTER_CENTER,
                    12.,
                    C::WHITE,
                    &item.members.len().to_string(),
                );
            }
            let second = if item.kind == Kind::Stack {
                format!("{} 个工程", item.members.len())
            } else if let Some(i) = &info {
                format!("{} × {} px", i.width, i.height)
            } else {
                item.label()
            };
            let label_rect = |dy: f32| {
                cell(
                    annotation.left(),
                    annotation.center().y + dy,
                    annotation.width(),
                    21.,
                )
            };
            label(
                ui,
                label_rect(-21.),
                Align2::LEFT_CENTER,
                14.,
                c.text,
                &item.title,
            );
            label(
                ui,
                label_rect(0.),
                Align2::LEFT_CENTER,
                11.5,
                c.sub,
                &second,
            );
            if !grid {
                let dimensions = info.as_ref().map_or("—".into(), |v| {
                    format!("{} × {} / {}", v.width, v.height, v.layers)
                });
                let time = if let Kind::Study(i) = item.kind {
                    model::STUDIES[i as usize].1.to_owned()
                } else {
                    date(item.time)
                };
                for (j, text) in [
                    (1, item.label()),
                    (2, dimensions),
                    (3, time),
                    (
                        4,
                        if item.bytes > 0 {
                            bytes(item.bytes)
                        } else {
                            "—".into()
                        },
                    ),
                ] {
                    label(ui, parts[j], Align2::CENTER_CENTER, 11.5, c.sub, &text);
                }
            }
            let mut controls = false;
            if !matches!(item.kind, Kind::Study(_)) {
                self.gesture.controls.push(actions);
                ui.push_id(("file-controls", index), |ui| {
                    let a = cell(actions.left(), actions.top(), small, small);
                    let b = a.translate(vec2(small, 0.));
                    if self.choose.multi && item.kind == Kind::Project {
                        if icon(
                            ui,
                            a,
                            "选中",
                            if checked { Icon::Check } else { Icon::Square },
                            checked,
                        ) && allow_actions {
                            self.toggle(index, modifier.shift);
                            controls = true;
                        }
                    } else if !item.virtual_row()
                        && icon(
                            ui,
                            a,
                            "星标",
                            Icon::Star,
                            self.state.stars.contains(&item.key),
                        )
                        && allow_actions
                    {
                        self.star(&item);
                        controls = true;
                    }
                    if icon(ui, b, "更多", Icon::Ellipsis, false) && allow_actions {
                        context = true;
                        controls = true;
                    }
                    if grid && item.previewable() && !self.choose.multi {
                        let peek = cell(artwork.right() - 35., artwork.top() + 4., 31., 31.);
                        self.gesture.controls.push(peek);
                        ui.painter()
                            .rect_filled(peek, 3., c.sheet.gamma_multiply(0.9));
                        if icon(ui, peek, "快速预览", Icon::Scan, false) && allow_actions {
                            self.select(index);
                            self.preview = Some(input::Look::default());
                            controls = true;
                        }
                    }
                });
            }
            self.gesture
                .hits
                .push((index, if grid { rect } else { parent }));
            if context && allow_actions {
                self.select(index);
                self.menu(item);
            } else if !controls && pressed && allow_actions {
                if self.choose.multi || modifier.shift || modifier.command || modifier.ctrl {
                    self.toggle(index, modifier.shift);
                } else {
                    self.select(index);
                    self.open_card(item);
                }
            }
        }
        self.drag_target();
        if let Some(drop) = self.gesture.feedback
            && let Some((_, rect)) = self
                .gesture
                .hits
                .iter()
                .find(|(index, _)| *index == drop.at)
        {
            match drop.how {
                Place::Stack => {
                    ui.painter().rect_stroke(
                        *rect,
                        3.,
                        Stroke::new(3., c.accent),
                        StrokeKind::Inside,
                    );
                }
                p if grid => {
                    ui.painter().vline(
                        if p == Place::Before {
                            rect.left() + 2.
                        } else {
                            rect.right() - 2.
                        },
                        rect.y_range(),
                        Stroke::new(3., c.accent),
                    );
                }
                p => {
                    ui.painter().hline(
                        rect.x_range(),
                        if p == Place::Before {
                            rect.top() + 1.
                        } else {
                            rect.bottom() - 1.
                        },
                        Stroke::new(3., c.accent),
                    );
                }
            }
        }
        ui.set_clip_rect(before);
        if let Some(drop) = self.gesture.feedback {
            let text = match drop.how {
                Place::Before => "移至前方",
                Place::After => "移至后方",
                Place::Stack
                    if self
                        .page
                        .items
                        .get(drop.at)
                        .is_some_and(|row| row.kind == Kind::Stack) =>
                {
                    "加入堆叠"
                }
                Place::Stack => "新建堆叠",
            };
            let x = drop.cursor.x.clamp(
                body.left() + 50.,
                (body.right() - 50.).max(body.left() + 50.),
            );
            let y = (drop.cursor.y - 39.).max(body.top() + 17.);
            let badge = Rect::from_center_size(pos2(x, y), vec2(99., 31.));
            ui.painter()
                .rect_filled(badge, 4., C::from_rgb(147, 22, 36));
            label(ui, badge, Align2::CENTER_CENTER, 13., C::WHITE, text);
        }
    }
}
