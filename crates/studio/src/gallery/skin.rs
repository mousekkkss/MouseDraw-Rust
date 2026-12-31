//! Immediate-mode gallery chrome. Geometry uses logical screen points.
use super::*;
use egui::epaint::{Mesh, Vertex, WHITE_UV};

pub(super) fn label(ui: &Ui, r: Rect, align: Align2, size: f32, c: C, text: &str) {
    if !r.is_positive() {
        return;
    }
    let painter = ui.painter().with_clip_rect(ui.clip_rect().intersect(r));
    let galley = painter.layout_no_wrap(text.into(), FontId::proportional(size), c);
    let mut pos = align.align_size_within_rect(galley.size(), r).left_top();
    pos.x = pos.x.max(r.left());
    painter.galley(pos, galley, c);
}
pub(super) fn gradient(ui: &Ui, r: Rect, top: C, bottom: C) {
    if !r.is_positive() {
        return;
    }
    let mut mesh = Mesh::default();
    for (pos, color) in [
        (r.left_top(), top),
        (r.right_top(), top),
        (r.left_bottom(), bottom),
        (r.right_bottom(), bottom),
    ] {
        mesh.vertices.push(Vertex {
            pos,
            uv: WHITE_UV,
            color,
        });
    }
    mesh.indices.extend([0, 1, 2, 2, 1, 3]);
    ui.painter().add(mesh);
}
pub(super) fn white(a: u8) -> C {
    C::from_rgba_premultiplied(a, a, a, a)
}
pub(super) fn diamond(ui: &Ui, p: Pos2, r: f32, fill: C, stroke: C) {
    ui.painter().add(Shape::convex_polygon(
        vec![
            p - vec2(0., r),
            p + vec2(r, 0.),
            p + vec2(0., r),
            p - vec2(r, 0.),
        ],
        fill,
        Stroke::new(1., stroke),
    ));
}
fn emblem(ui: &Ui, p: Pos2, r: f32) {
    let accent = color(ui).accent;
    let dark = ui.visuals().dark_mode;
    let rim = if dark {
        C::from_rgb(139, 80, 91)
    } else {
        accent
    };
    let gap = if dark {
        C::from_rgb(44, 38, 45)
    } else {
        C::WHITE
    };
    diamond(ui, p, r, gap, rim);
    diamond(ui, p, r - 2.4, accent, accent);
    let m = |x: f32, y: f32| p + vec2(x * r, y * r);
    ui.painter().add(Shape::line(
        vec![
            m(-0.47, 0.11),
            m(-0.38, 0.11),
            m(-0.19, -0.17),
            m(-0.03, 0.05),
            m(0.20, -0.23),
            m(0.40, 0.09),
            m(0.48, 0.09),
        ],
        Stroke::new((r * 0.108).clamp(1.1, 1.75), C::WHITE),
    ));
    for d in [vec2(0., -1.), vec2(0., 1.), vec2(1., 0.), vec2(-1., 0.)] {
        ui.painter().circle_filled(p + d * r * 1.05, 1.18, accent);
    }
}
fn wordmark(ui: &Ui, pos: Pos2, size: f32) {
    let c = color(ui);
    let mut x = pos.x;
    for (text, tint) in [("Mouse", c.text), ("Draw", c.accent)] {
        let galley = ui
            .painter()
            .layout_no_wrap(text.to_owned(), FontId::proportional(size), tint);
        let p = pos2(x, pos.y - galley.size().y / 2.);
        x += galley.size().x - 0.5;
        // Use the same face as the UI. A second narrow pass keeps the
        // logotype legible on both low- and high-density displays.
        ui.painter().galley(p, galley.clone(), tint);
        ui.painter().galley(p + vec2(0.7, 0.), galley, tint);
    }
}
fn hit(ui: &Ui, r: Rect, key: &str) -> egui::Response {
    ui.interact(r, ui.id().with(key), Sense::click())
        .on_hover_cursor(egui::CursorIcon::PointingHand)
}
pub(super) fn btn(
    ui: &Ui,
    r: Rect,
    key: &str,
    icon: Icon,
    title: &str,
    primary: bool,
    active: bool,
) -> egui::Response {
    let response = hit(ui, r, key);
    let c = color(ui);
    let hot = response.hovered();
    if primary {
        let (a, b) = if hot {
            (C::from_rgb(157, 15, 33), C::from_rgb(216, 59, 70))
        } else {
            (C::from_rgb(119, 9, 25), C::from_rgb(190, 31, 47))
        };
        gradient(ui, r, a, b);
        ui.painter().rect_stroke(
            r,
            2.,
            Stroke::new(1., C::from_rgb(180, 49, 63)),
            StrokeKind::Inside,
        );
    } else if active || hot {
        ui.painter()
            .rect_filled(r, 4., if active { c.sheet } else { c.hover });
    }
    let ink = if primary {
        C::WHITE
    } else if active {
        c.accent
    } else if hot {
        c.text
    } else {
        c.sub
    };
    let size = if r.height() < 31. {
        12.
    } else if r.width() < 100. {
        13.
    } else {
        14.
    };
    let count = title.chars().count() as f32;
    let gap = if count > 0. { 6. } else { 0. };
    let side = if r.height() < 31. { 15. } else { 17. };
    let x = r.center().x - (count * size + gap + side) * 0.5;
    glyph(
        ui,
        cell(x, r.center().y - side / 2., side, side),
        icon,
        side,
        ink,
    );
    if !title.is_empty() {
        label(
            ui,
            cell(
                x + side + gap,
                r.top(),
                r.right() - x - side - gap,
                r.height(),
            ),
            Align2::LEFT_CENTER,
            size,
            ink,
            title,
        );
    }
    if title.is_empty() {
        response.on_hover_text(key)
    } else {
        response
    }
}
pub(super) fn icon(ui: &Ui, r: Rect, key: &str, symbol: Icon, on: bool) -> bool {
    btn(ui, r, key, symbol, "", false, on).clicked()
}
pub(super) fn text_button(ui: &Ui, r: Rect, key: &str, name: &str, active: bool) -> bool {
    let h = hit(ui, r, key);
    let c = color(ui);
    if h.hovered() || active {
        ui.painter()
            .rect_filled(r, 3., if active { c.pink } else { c.hover });
    }
    label(
        ui,
        r.shrink2(vec2(4., 0.)),
        Align2::CENTER_CENTER,
        13.,
        if active { c.accent } else { c.text },
        name,
    );
    h.clicked()
}
fn backdrop(ui: &Ui, area: Rect) {
    let p = ui.painter();
    let dark = ui.visuals().dark_mode;
    let mut mesh = Mesh::default();
    let nx = 28u32;
    let ny = 18u32;
    for j in 0..=ny {
        for i in 0..=nx {
            let x = i as f32 / nx as f32;
            let y = j as f32 / ny as f32;
            let d = ((x - 0.43) * 1.28).hypot(y - 0.47).min(1.);
            let tone = |v: f32, k: f32| (v - d * k).clamp(0., 255.) as u8;
            let color = if dark {
                C::from_rgb(tone(52., 22.), tone(53., 22.), tone(57., 22.))
            } else {
                C::from_rgb(tone(255., 31.), tone(255., 39.), tone(255., 45.))
            };
            let pos = area.min + area.size() * vec2(x, y);
            mesh.colored_vertex(pos, color);
            if i > 0 && j > 0 {
                let k = j * (nx + 1) + i;
                mesh.indices
                    .extend([k - nx - 2, k - nx - 1, k - 1, k - 1, k - nx - 1, k]);
            }
        }
    }
    p.add(mesh);
    // Explicit premultiplied intensities keep very thin marks from
    // turning into bright white streaks after gamma-space blending.
    let faint = |a: u8| {
        if !dark {
            return white(a);
        }
        let alpha = a / 11;
        let tint = (alpha * 3 + 4) / 8;
        C::from_rgba_premultiplied(tint, tint, tint, alpha)
    };
    let w = area.width();
    let h = area.height();
    for i in 0..=((w / 322.) as usize + 1) {
        let x = i as f32 * 322. + if dark { 16. } else { 32. };
        let marks: &[(f32, f32, u8)] = if dark {
            &[(0., 11., 25), (0., 6., 42), (0., 2., 105), (58., 1., 55)]
        } else {
            &[
                (0., 3., 147),
                (2., 13., 28),
                (52., 2., 85),
                (108., 1., 98),
                (126., 5., 23),
                (266., 4., 110),
            ]
        };
        for &(offset, thickness, alpha) in marks {
            p.vline(
                area.left() + x + offset,
                area.y_range(),
                Stroke::new(thickness, faint(alpha)),
            );
        }
    }
    for (offset, slope) in [
        (0.382, -0.14),
        (0.466, -0.14),
        (0.584, 0.10),
        (0.797, -0.14),
        (0.699, 0.1),
    ] {
        let a = area.left_top() + vec2(0., h * offset);
        let b = a + vec2(w, w * slope);
        for (s, alpha) in [(22., 9), (14., 16), (7., 27), (2., 47), (0.9, 183)] {
            p.line_segment([a, b], Stroke::new(s, faint(alpha)));
        }
    }
    for j in 0..32 {
        let x = (j as f32 * 0.618 + 0.12).fract();
        let y = (j as f32 * 0.437 + 0.68).fract();
        let center = area.min + vec2(x * w, y * h);
        let r = 5. + ((j * 173) % 29) as f32 * 0.46;
        let a = j as f32 * 0.93;
        let u = Vec2::angled(a) * r;
        let v = vec2(-u.y, u.x);
        p.add(Shape::convex_polygon(
            vec![
                center - u - v,
                center + u - v,
                center + u + v,
                center - u + v,
            ],
            faint(if dark { 62 } else { 46 }),
            Stroke::new(0.8, faint(if dark { 92 } else { 151 })),
        ));
    }
    if w > 760. {
        for j in 0..44 {
            let t = j as f32 / 43.;
            let x = w * (0.034 + 0.071 * (t * 8.4).cos());
            diamond(
                ui,
                area.min + vec2(x, h * t),
                11. + 5. * (t * 7.).sin(),
                faint(33),
                faint(66),
            );
        }
    }
}
fn bar_color(ui: &Ui) -> C {
    if ui.visuals().dark_mode {
        C::from_rgb(33, 34, 36)
    } else {
        C::from_rgb(250, 249, 248)
    }
}
fn header(ui: &mut Ui, desk: &mut Desk, r: Rect) -> bool {
    let c = color(ui);
    ui.painter().rect_filled(r, 0., bar_color(ui));
    ui.painter()
        .hline(r.x_range(), r.bottom() - 0.5, Stroke::new(1., c.edge));
    let w = r.width();
    let compact = w < 760.;
    let tiny = w < 545.;
    let l = r.left() + if w > 900. { (0.035 * w).min(65.) } else { 18. };
    let mid = r.center().y;
    let reserve = desk.shell.window_width();
    let win = cell(r.right() - reserve, r.top(), reserve, r.height());
    desk.window_buttons(ui, win);
    let mut right = win.left() - if w < 900. { 4. } else { 16. };
    right -= 36.;
    if icon(
        ui,
        cell(right, mid - 18., 36., 36.),
        "布局与偏好",
        Icon::SlidersHorizontal,
        false,
    ) {
        desk.shell.settings = true;
    }
    if !tiny {
        right -= 43.;
        let light = desk.shell.light();
        ui.painter()
            .circle_stroke(pos2(right + 18., mid), 18., Stroke::new(1., c.edge));
        if icon(
            ui,
            cell(right, mid - 18., 36., 36.),
            "切换明暗主题",
            if light { Icon::Moon } else { Icon::Sun },
            false,
        ) {
            desk.toggle_light();
        }
    }
    let wire = if compact { 34. } else { 101. };
    right -= wire + 7.;
    let sync = cell(right, mid - 16., wire, 32.);
    ui.painter()
        .rect_stroke(sync, 3., Stroke::new(1., c.edge), StrokeKind::Inside);
    if btn(
        ui,
        sync,
        "连接电脑",
        Icon::MonitorSmartphone,
        if compact {
            ""
        } else if desk.lan.active() {
            "已连接"
        } else {
            "连接电脑"
        },
        false,
        desk.lan.active(),
    )
    .clicked()
    {
        desk.lan.open = true;
    }
    let brand = right - l > 353.;
    emblem(
        ui,
        pos2(l + 16., mid),
        if compact {
            12.
        } else if w <= 900. {
            14.
        } else {
            17.
        },
    );
    if brand {
        let size = if w > 900. { 22. } else { 20. };
        wordmark(ui, pos2(l + if w > 900. { 44. } else { 38. }, mid), size);
    }
    let start = l + if brand {
        (0.20 * w).clamp(147., 220.)
    } else {
        34.
    };
    let compact_tabs = right - start < if w > 900. { 205. } else { 185. };
    let tab = if compact_tabs {
        34.
    } else if w > 900. {
        84.
    } else {
        64.
    };
    let here = cell(start, r.top(), tab, r.height() - 1.);
    let draw = cell(
        here.right() + if compact_tabs { 5. } else { 13. },
        r.top(),
        if compact_tabs { 34. } else { 108. },
        r.height() - 1.,
    );
    let show = |rect: Rect, icon: Icon, title: &str, col: C| {
        let narrow = !compact_tabs && rect.width() < 78.;
        let inset = if narrow { 3. } else { 7. };
        let text = if narrow { 21. } else { 27. };
        glyph(
            ui,
            cell(rect.left() + inset, mid - 8., 16., 16.),
            icon,
            16.,
            col,
        );
        if !compact_tabs {
            label(
                ui,
                cell(rect.left() + text, r.top(), rect.width() - text, r.height()),
                Align2::LEFT_CENTER,
                14.,
                col,
                title,
            );
        }
    };
    show(here, Icon::Library, "库浏览", c.accent);
    ui.painter()
        .hline(here.x_range(), here.bottom(), Stroke::new(2., c.accent));
    diamond(ui, here.center_bottom(), 2.4, c.accent, c.accent);
    let go = hit(ui, draw, "绘画工作台").on_hover_text("绘画工作台");
    show(
        draw,
        Icon::Paintbrush,
        "绘画工作台",
        if go.hovered() { c.accent } else { c.sub },
    );
    if right > draw.right() {
        desk.window_drag(
            ui,
            cell(draw.right(), r.top(), right - draw.right(), r.height()),
        );
    }
    go.clicked()
}

impl Gallery {
    pub(super) fn ui(&mut self, ui: &mut Ui, desk: &mut Desk) {
        let screen = ui.max_rect();
        let (w, h) = (screen.width(), screen.height());
        let portrait = w < 756. || w < h && w <= 1100.;
        let compact = h <= 720.;
        let landscape = compact && !portrait && w >= 960. && h >= 580.;
        let top = if w <= 700. || compact { 50. } else { 56. };
        let foot = if compact && !landscape {
            36.
        } else if compact || w < 1180. {
            41.
        } else {
            46.
        };
        let body = cell(
            screen.left(),
            screen.top() + top,
            w,
            (h - top - foot).max(1.),
        );
        backdrop(ui, screen);
        if header(ui, desk, cell(screen.left(), screen.top(), w, top)) {
            self.open = false;
        }
        self.gesture_frame(ui.ctx());
        let left = if portrait {
            if w >= 700. { 21. } else { 12. }
        } else if w < 980. {
            184.
        } else {
            (w * 0.22).clamp(213., 345.)
        };
        let pad = if portrait {
            left
        } else if w < 980. {
            18.
        } else if w <= 1180. {
            w * 0.036
        } else {
            (w * 0.047).clamp(24., 106.)
        };
        let margin = if portrait {
            if w >= 700. { 12. } else { 9. }
        } else if compact && !landscape {
            (h * 0.034).max(14.)
        } else {
            (h * 0.041).clamp(16., 56.)
        };
        let mut y = body.top() + margin;
        let bottom = body.bottom()
            - if portrait {
                9.
            } else if landscape {
                h * 0.035
            } else if compact {
                h * 0.015
            } else {
                (h * 0.03).clamp(12., 34.)
            };
        let x = if portrait {
            let height = if w >= 700. { 43. } else { 36. };
            self.tabs(ui, cell(screen.left() + left, y, w - left - pad, height));
            y += height + if w >= 700. { 12. } else { 8. };
            screen.left() + left
        } else {
            self.rail(ui, desk, cell(screen.left(), y, left, bottom - y));
            screen.left() + left + (w * if w <= 1180. { 0.02 } else { 0.021 }).clamp(15., 48.)
        };
        let width = (screen.right() - x - pad).max(1.);
        let bar = if portrait && w < 700. { 35. } else { 42. };
        self.toolbar(ui, desk, cell(x, y, width, bar));
        y += bar + if portrait || compact { 9. } else { 15. };
        ui.painter()
            .hline(x..=x + width, y, Stroke::new(1., color(ui).edge));
        let crumb = if compact { 41. } else { 48. };
        self.crumb(ui, cell(x, y, width, crumb));
        y += crumb;
        let area = cell(x, y, width, (bottom - y).max(1.));
        self.gesture.area = area;
        self.gesture.hits.clear();
        self.gesture.controls.clear();
        if self.page.items.is_empty() {
            self.empty(ui, desk, area);
        } else {
            let before = ui.clip_rect();
            ui.set_clip_rect(area.intersect(before));
            if self.state.view == View::Gallery {
                self.orbit(ui, desk, area, portrait);
            } else {
                self.shelf(
                    ui,
                    area,
                    desk.android || desk.shell.options.layout != crate::shell::Mode::Desktop,
                );
            }
            ui.set_clip_rect(before);
        }
        self.footer(
            ui,
            desk,
            cell(screen.left(), screen.bottom() - foot, w, foot),
        );
    }

    fn tabs(&mut self, ui: &Ui, r: Rect) {
        let extra = if self.query.search.is_empty() && r.width() > 560. {
            0.15
        } else {
            0.
        };
        let width = r.width() / (6. + extra);
        let mut x = r.left();
        for (i, mode) in Mode::ALL.into_iter().enumerate() {
            let key = mode.label();
            let active = self.query.search.is_empty() && self.query.mode == mode;
            let slot = width * if active { 1. + extra } else { 1. };
            let area = cell(x, r.top(), slot - 1., r.height());
            x += slot;
            let response = hit(ui, area, key);
            let c = color(ui);
            if active {
                gradient(ui, area, C::from_rgb(96, 13, 22), C::from_rgb(195, 32, 44));
            } else if response.hovered() {
                ui.painter().rect_filled(area, 2., c.hover);
            }
            let narrow = width < 61.;
            let title = if active && width > 92. {
                diamond(
                    ui,
                    area.center() - vec2(31., 0.),
                    7.,
                    C::from_rgb(202, 73, 87),
                    C::from_rgb(241, 132, 145),
                );
                area.translate(vec2(8., 0.))
            } else {
                area
            };
            label(
                ui,
                title,
                Align2::CENTER_CENTER,
                if width < 78. { 11. } else { 14. },
                if active { C::WHITE } else { c.text },
                if narrow {
                    ["全部", "最近", "收藏", "文件夹", "素材", "示例"][i]
                } else {
                    key
                },
            );
            if response.clicked() {
                self.switch(mode);
            }
        }
    }
    fn rail(&mut self, ui: &Ui, desk: &mut Desk, r: Rect) {
        let c = color(ui);
        let (w, h) = (ui.max_rect().width(), ui.max_rect().height());
        let x = r.left() + (w * 0.045).clamp(30., 82.);
        let compact = h <= 720.;
        let small = r.width() < 216.;
        let y = r.top() + if compact { 2. } else { h * 0.017 };
        if h > 460. {
            label(
                ui,
                cell(x, y, r.right() - x, 13.),
                Align2::LEFT_CENTER,
                10.,
                c.accent,
                "W O R K S P A C E   ──   01",
            );
            label(
                ui,
                cell(x, y + 15., r.right() - x, 53.),
                Align2::LEFT_CENTER,
                if compact {
                    29.
                } else {
                    (w * 0.0302).clamp(29., 53.)
                },
                c.text,
                "工 程 库",
            );
        }
        let gap = if compact && h < 580. {
            4.
        } else {
            (h * 0.0105).clamp(5., 14.)
        };
        let height = if compact {
            (h * 0.062).clamp(29., 44.)
        } else {
            (h * 0.0555).clamp(37., 65.)
        }
        .min(((r.height() - if h > 460. { 120. } else { 40. } - gap * 5.) / 6.).max(17.));
        let start = r.center().y - (height * 6. + gap * 5.) * 0.5 + if compact { 0. } else { 7. };
        for (i, mode) in Mode::ALL.into_iter().enumerate() {
            let y = start + (height + gap) * i as f32;
            let row = cell(r.left(), y, r.width() * 0.98, height);
            let active = self.query.search.is_empty() && mode == self.query.mode;
            let response = hit(ui, row, mode.label());
            let shift = [6., 22., 33., 25., 9., 0.][i] * if small { 0.65 } else { 1. };
            let x = row.left() + w * if w < 1180. { 0.032 } else { 0.037 } + shift + 8.;
            let center = pos2(x, row.center().y);
            let ink = if active {
                let body = row.shrink2(vec2(0., height * 0.035));
                let tip = body.right_center();
                let stripe = cell(body.left(), body.top(), body.width() - 19., body.height());
                gradient(
                    ui,
                    stripe,
                    C::from_rgb(91, 12, 24),
                    C::from_rgb(196, 30, 47),
                );
                ui.painter().add(Shape::convex_polygon(
                    vec![stripe.right_top(), tip, stripe.right_bottom()],
                    C::from_rgb(170, 23, 41),
                    Stroke::NONE,
                ));
                for k in 0..21 {
                    let a = stripe.right() - k as f32 * 4.;
                    ui.painter().line_segment(
                        [pos2(a, stripe.top()), pos2(a - 19., stripe.bottom())],
                        Stroke::new(1., C::from_rgba_premultiplied(14, 7, 8, 14)),
                    );
                }
                for (o, tint) in [
                    (-12., C::from_rgb(80, 12, 23)),
                    (-8., C::from_rgb(217, 78, 84)),
                    (-5., C::from_rgb(100, 12, 24)),
                ] {
                    diamond(ui, center + vec2(o, 0.), 15., tint, tint);
                }
                diamond(ui, center, 15., C::from_rgb(176, 30, 45), white(215));
                C::WHITE
            } else {
                if response.hovered() {
                    ui.painter().rect_filled(row, 3., c.hover);
                }
                diamond(ui, center - vec2(5., 0.), 10., c.edge, c.edge);
                diamond(
                    ui,
                    center,
                    11.,
                    if response.hovered() {
                        c.accent
                    } else {
                        c.sub.gamma_multiply(0.82)
                    },
                    c.edge,
                );
                c.text
            };
            let label_x = x + if small { 19. } else { 24. };
            let count_x = row.right() - 47.;
            label(
                ui,
                cell(label_x, y, count_x - label_x + 6., height),
                Align2::LEFT_CENTER,
                if small {
                    14.
                } else if active {
                    16.
                } else {
                    15.
                },
                ink,
                mode.label(),
            );
            label(
                ui,
                cell(count_x, y, 45., height),
                Align2::CENTER_CENTER,
                12.,
                if active { C::WHITE } else { c.sub },
                &format!("{:02}", self.page.counts[i]),
            );
            if response.clicked() {
                self.switch(mode);
            }
        }
        if h > 459. {
            let by = r.bottom() - if compact { 45. } else { 69. };
            let status = cell(x, by, r.right() - x - 7., 42.);
            glyph(ui, cell(x, by + 10., 20., 20.), Icon::HardDrive, 18., c.sub);
            label(
                ui,
                cell(x + 28., by, status.width() - 47., 17.),
                Align2::LEFT_CENTER,
                11.,
                c.sub,
                "当前工程库",
            );
            label(
                ui,
                cell(x + 28., by + 16., status.width() - 47., 20.),
                Align2::LEFT_CENTER,
                13.,
                c.text,
                self.root_name(desk),
            );
            glyph(
                ui,
                cell(status.right() - 20., by + 10., 20., 20.),
                Icon::ChevronRight,
                14.,
                c.sub,
            );
            if hit(ui, status, "当前工程库").clicked() {
                self.choose_root(desk);
            }
            if !desk.android
                && !compact
                && text_button(
                    ui,
                    cell(x + 20., by + 37., 79., 22.),
                    "切换目录",
                    "切换目录",
                    false,
                )
            {
                self.choose_root(desk);
            }
        }
    }
    fn root_name<'a>(&'a self, desk: &Desk) -> &'a str {
        if self.root == desk.data.join("Projects") || desk.android {
            "本机工程"
        } else {
            self.root
                .file_name()
                .and_then(|s| s.to_str())
                .unwrap_or("本机工程")
        }
    }
    fn choose_root(&self, desk: &mut Desk) {
        if desk.android {
            desk.lan.open = true;
        } else if !self.work.busy() {
            desk.projects.select_root = true;
            desk.requests.push(Request::PickDirectory {
                title: "选择工程目录".into(),
            });
        }
    }

    fn toolbar(&mut self, ui: &mut Ui, desk: &mut Desk, r: Rect) {
        let screen = ui.max_rect().width();
        let narrow = r.width() < 595. || screen <= 920.;
        let tiny = r.width() < 420.;
        let c = color(ui);
        let gap = if narrow { 4. } else { 8. };
        let size = if tiny {
            28.
        } else if r.width() < 595. {
            35.
        } else {
            41.
        };
        let mut x = r.left();
        let mut next = |w: f32| {
            let out = cell(x, r.top(), w, r.height());
            x += w + gap;
            out
        };
        let new = next(if tiny {
            35.
        } else if narrow {
            98.
        } else if screen <= 1180. {
            112.
        } else {
            127.
        });
        if btn(
            ui,
            new,
            "新建工程",
            Icon::Plus,
            if tiny { "" } else { "新建工程" },
            true,
            false,
        )
        .clicked()
        {
            desk.new_project_dialog();
        }
        let import = next(if narrow {
            size
        } else if screen <= 1180. {
            80.
        } else {
            87.
        });
        let field = if ui.visuals().dark_mode {
            c.sheet
        } else {
            white(154)
        };
        ui.painter().rect(
            import,
            3.,
            field,
            Stroke::new(1., c.edge),
            StrokeKind::Inside,
        );
        if btn(
            ui,
            import,
            "导入",
            Icon::Upload,
            if narrow { "" } else { "导入" },
            false,
            false,
        )
        .clicked()
        {
            desk.file_picker(false);
        }
        if r.width() >= 302. {
            let full = screen >= 980. && !narrow;
            let folder = next(if full { 91. } else { size });
            if full {
                ui.painter().rect(
                    folder,
                    3.,
                    field,
                    Stroke::new(1., c.edge),
                    StrokeKind::Inside,
                );
            }
            if btn(
                ui,
                folder,
                "素材库",
                Icon::Images,
                if full { "素材库" } else { "" },
                false,
                false,
            )
            .clicked()
            {
                desk.materials.open = true;
            }
        }
        if icon(ui, next(size), "新建文件夹", Icon::FolderPlus, false) {
            self.folder_dialog();
        }
        let views = [
            (View::Gallery, Icon::GalleryHorizontalEnd, "环形画廊"),
            (View::Grid, Icon::LayoutGrid, "缩略图"),
            (View::List, Icon::List, "详细列表"),
        ];
        let divider = r.right() - 3. * size - 4.;
        for (i, (v, symbol, hint)) in views.into_iter().enumerate() {
            let rect = cell(divider + (size + 2.) * i as f32, r.top(), size, r.height());
            if icon(ui, rect, hint, symbol, self.state.view == v) {
                self.view(v);
            }
        }
        let width = (divider - x - gap * 2.).max(16.).min(if narrow {
            344.
        } else {
            (screen * 0.17).clamp(212., 290.)
        });
        let search = cell(divider - width - 2. * gap, r.top(), width, r.height());
        ui.painter().rect(
            search,
            4.,
            if ui.visuals().dark_mode {
                c.field
            } else {
                white(157)
            },
            Stroke::new(1., c.edge),
            StrokeKind::Inside,
        );
        glyph(
            ui,
            cell(search.left() + 5., search.center().y - 9., 18., 18.),
            Icon::Search,
            16.,
            c.sub,
        );
        let has_text = !self.query.search.is_empty();
        let text = cell(
            search.left() + 29.,
            search.center().y - 10.,
            (width - if has_text { 55. } else { 34. }).max(5.),
            22.,
        );
        let edit = ui.put(
            text,
            egui::TextEdit::singleline(&mut self.query.search)
                .id_salt("gallery-search")
                .frame(false)
                .hint_text(if width < 165. {
                    "搜索"
                } else {
                    "搜索工程和素材"
                })
                .font(FontId::proportional(13.))
                .desired_width(text.width())
                .char_limit(512),
        );
        if std::mem::take(&mut self.search_focus) {
            edit.request_focus();
        }
        if !has_text && width > 237. && !edit.has_focus() && !desk.android {
            label(
                ui,
                cell(search.right() - 53., search.top(), 43., search.height()),
                Align2::RIGHT_CENTER,
                11.,
                c.sub,
                "Ctrl F",
            );
        }
        let clear = has_text
            && icon(
                ui,
                cell(search.right() - 25., search.center().y - 11., 22., 22.),
                "清空搜索",
                Icon::X,
                false,
            );
        if edit.changed() || clear {
            if clear {
                self.query.search.clear();
            }
            self.search_changed();
        }
    }
    fn crumb(&mut self, ui: &mut Ui, r: Rect) {
        if self.choose.multi {
            self.batch_bar(ui, r);
            return;
        }
        let compact = r.width() < 560.;
        let c = color(ui);
        let mut right = r.right();
        let mut place = |width: f32| {
            right -= width;
            let target = cell(right, r.center().y - 15., width, 30.);
            right -= 3.;
            target
        };
        if icon(ui, place(31.), "刷新工程库", Icon::RefreshCw, false) {
            self.refresh();
            self.release_textures();
        }
        let searched = !self.query.search.is_empty();
        if self.query.inside.is_empty()
            && (searched || !matches!(self.query.mode, Mode::Samples | Mode::Recent))
        {
            let sort = match self.state.sort {
                Sort::Name => "名称",
                Sort::Time => "修改时间",
                Sort::Manual => "自定义顺序",
                Sort::Size => "大小",
                Sort::Kind => "类型",
            };
            if btn(
                ui,
                place(if compact { 30. } else { 96. }),
                "排序方式",
                Icon::ArrowDownWideNarrow,
                if compact { "" } else { sort },
                false,
                false,
            )
            .clicked()
            {
                self.dialog = Some(dialogs::Dialog::Sort);
            }
        }
        if self.page.eligible > 0
            && btn(
                ui,
                place(if compact { 30. } else { 62. }),
                "多选工程",
                Icon::Check,
                if compact { "" } else { "多选" },
                false,
                false,
            )
            .clicked()
        {
            if self.state.view == View::Gallery {
                self.view(View::Grid);
            }
            self.choose.multi = true;
        }
        if self.current().is_some_and(|card| card.previewable())
            && btn(
                ui,
                place(if compact { 30. } else { 62. }),
                "快速预览 · 空格",
                Icon::Scan,
                if compact { "" } else { "预览" },
                false,
                false,
            )
            .clicked()
        {
            self.preview = Some(input::Look::default());
        }
        if self.state.view == View::Grid && !self.page.items.is_empty() && right - r.left() > 248. {
            let mut zoom = self.state.zoom;
            let slider = ui.put(
                cell(right - 94., r.center().y - 11., 90., 22.),
                egui::Slider::new(&mut zoom, 0.62..=2.).show_value(false),
            );
            if crate::widgets::double(&slider) {
                zoom = 1.;
            }
            if zoom != self.state.zoom {
                self.update().zoom = zoom;
            }
            right -= 112.;
        }
        let mut left = r.left();
        if !self.query.inside.is_empty() || self.query.mode == Mode::Folder && !searched {
            if icon(
                ui,
                cell(left, r.center().y - 15., 30., 30.),
                "返回上级",
                Icon::ArrowLeft,
                false,
            ) {
                self.back();
            }
            left += 34.;
        }
        let title = if searched {
            "搜索结果".into()
        } else if let Some(stack) = self.state.layout.stack(&self.query.inside) {
            stack.title.clone()
        } else if self.query.mode == Mode::Folder && !self.query.folder.is_empty() {
            format!("根目录  /  {}", self.query.folder.replace('/', "  /  "))
        } else {
            self.query.mode.label().to_owned()
        };
        let w = (title.chars().count() as f32 * 15. + 7.).min((right - left - 54.).max(18.));
        let area = cell(left, r.top(), w, r.height());
        label(ui, area, Align2::LEFT_CENTER, 14., c.text, &title);
        if self.query.mode == Mode::Folder
            && !self.query.folder.is_empty()
            && hit(ui, area, "回到根目录").clicked()
        {
            self.folder(String::new());
        }
        left += w;
        if !self.query.inside.is_empty() {
            if icon(
                ui,
                cell(left, r.center().y - 15., 30., 30.),
                "管理堆叠",
                Icon::Ellipsis,
                false,
            ) {
                self.stack_menu(self.query.inside.clone());
            }
            left += 32.;
        }
        if right - left > 43. {
            ui.painter().vline(
                left + 1.,
                r.center().y - 6.5..=r.center().y + 6.5,
                Stroke::new(1., c.edge),
            );
            label(
                ui,
                cell(left + 10., r.top(), right - left - 10., r.height()),
                Align2::LEFT_CENTER,
                12.,
                c.sub,
                &format!("{} 项", self.page.items.len()),
            );
        }
    }

    fn empty(&mut self, ui: &mut Ui, desk: &mut Desk, r: Rect) {
        let c = color(ui);
        let mid = r.center();
        if !self.ready
            || self.work.tasks.scan.is_some()
            || self.work.tasks.filter.is_some()
            || self.work.filter
        {
            label(ui, r, Align2::CENTER_CENTER, 15., c.sub, "正在读取工程…");
            return;
        }
        let search = !self.query.search.is_empty();
        let title = if search {
            "没有匹配的工程或素材"
        } else {
            match self.query.mode {
                Mode::Star => "还没有收藏",
                Mode::Recent => "还没有打开过工程",
                Mode::Assets => "这里可以存放参考图和素材",
                _ => "开始一幅新作品",
            }
        };
        if r.height() > 205. {
            emblem(ui, mid - vec2(0., 76.), 34.);
        }
        label(
            ui,
            cell(r.left(), mid.y - 31., r.width(), 32.),
            Align2::CENTER_CENTER,
            22.,
            c.text,
            title,
        );
        let note = if search {
            "试试其他文件名或文件夹名称"
        } else if self.query.mode == Mode::Star {
            "点击工程旁的星标即可收藏"
        } else {
            "导入图片或 MouseDraw 工程，也可以从空白画布开始。"
        };
        label(
            ui,
            cell(r.left(), mid.y + 5., r.width(), 22.),
            Align2::CENTER_CENTER,
            13.,
            c.sub,
            note,
        );
        if search {
            if text_button(
                ui,
                cell(mid.x - 52., mid.y + 45., 104., 41.),
                "清除搜索结果",
                "清除搜索",
                true,
            ) {
                self.query.search.clear();
                self.reset();
            }
        } else {
            if btn(
                ui,
                cell(mid.x - 117., mid.y + 46., 112., 40.),
                "从空白画布开始",
                Icon::Plus,
                "新建工程",
                true,
                false,
            )
            .clicked()
            {
                desk.new_project_dialog();
            }
            if btn(
                ui,
                cell(mid.x + 6., mid.y + 46., 112., 40.),
                "浏览示例",
                Icon::Images,
                "浏览示例",
                false,
                false,
            )
            .clicked()
            {
                self.switch(Mode::Samples);
            }
        }
    }
    fn footer(&mut self, ui: &Ui, desk: &mut Desk, r: Rect) {
        let c = color(ui);
        ui.painter().rect_filled(r, 0., bar_color(ui));
        ui.painter()
            .hline(r.x_range(), r.top(), Stroke::new(1., c.edge));
        let pad = if r.width() < 920. {
            15.
        } else {
            (r.width() * 0.0435).clamp(20., 85.)
        };
        let x = r.left() + pad;
        let y = r.center().y;
        emblem(ui, pos2(x + 12., y), 11.);
        let root = cell(x + 31., r.top(), (r.width() * 0.21).min(240.), r.height());
        label(
            ui,
            root,
            Align2::LEFT_CENTER,
            12.,
            c.sub,
            self.root_name(desk),
        );
        if hit(ui, root, "选择工程目录").clicked() {
            self.choose_root(desk);
        }
        let mut right = r.right() - pad;
        if btn(
            ui,
            cell(right - 82., y - 15., 82., 30.),
            "回收站",
            Icon::Trash2,
            "回收站",
            false,
            false,
        )
        .clicked()
        {
            self.dialog = Some(dialogs::Dialog::Bin);
            self.refresh();
        }
        right -= 84.;
        if !desk.projects.recovery.is_empty() {
            let compact = right - root.right() < 175.;
            let width = if compact { 33. } else { 86. };
            if btn(
                ui,
                cell(right - width, y - 15., width, 30.),
                "恢复副本",
                Icon::History,
                if compact { "" } else { "恢复副本" },
                false,
                false,
            )
            .clicked()
            {
                desk.projects.restore_open = true;
            }
            right -= width + 4.;
        }
        if !self.projects.is_empty() || desk.android {
            let compact = right - root.right() < 155.;
            let width = if compact { 33. } else { 83. };
            if btn(
                ui,
                cell(right - width, y - 15., width, 30.),
                "浏览本机历史版本",
                Icon::History,
                if compact { "" } else { "历史版本" },
                false,
                false,
            )
            .clicked()
            {
                self.versions_dialog(self.current());
            }
            right -= width + 4.;
        }
        let desktop = !desk.android && desk.shell.options.layout == crate::shell::Mode::Desktop;
        if desktop && r.width() >= 960. {
            if text_button(
                ui,
                cell(right - 62., y - 15., 62., 30.),
                "快捷键",
                "快捷键",
                false,
            ) {
                desk.shortcuts.settings();
            }
            right -= 65.;
        }
        let remaining = self
            .status_at
            .map(|t| Duration::from_secs(7).saturating_sub(t.elapsed()))
            .unwrap_or_default();
        let active = !remaining.is_zero();
        if active {
            ui.ctx().request_repaint_after(remaining);
        }
        let progress = desk.projects.gallery_progress();
        let combined;
        let note = if let Some(task) = progress {
            if active {
                combined = format!("{task} · {}", self.message);
                &combined
            } else {
                task
            }
        } else if active {
            self.message.as_str()
        } else if self.work.tasks.scan.is_some() {
            "正在刷新工程库…"
        } else if self.work.read_only {
            "布局只读 · 刷新以重试"
        } else if self.state.view == View::Gallery && desktop {
            "←  →  浏览　Enter 打开"
        } else if self.state.view == View::Gallery {
            "左右滑动浏览 · 轻点封面打开"
        } else if self.query.organized() {
            "长按多选 · 拖动排序与堆叠 · 空格预览"
        } else {
            "空格快速预览"
        };
        let gap = right - root.right() - 10.;
        let p = ui.painter();
        let ink = if progress.is_some() { c.text } else { c.sub };
        let line = p.layout_no_wrap(note.to_owned(), FontId::proportional(12.), ink);
        if line.size().x <= gap && line.size().y <= r.height() {
            p.galley(
                pos2(right - line.size().x, y - line.size().y * 0.5),
                line,
                ink,
            );
        } else if active || progress.is_some() {
            let message = p.layout(
                note.to_owned(),
                FontId::proportional(13.),
                c.text,
                (r.width() - 56.).clamp(60., 475.),
            );
            let size = message.size() + vec2(30., 20.);
            let panel = Rect::from_min_size(
                pos2(r.center().x - size.x * 0.5, r.top() - size.y - 9.),
                size,
            );
            p.rect_filled(panel, 6., c.sheet);
            p.rect_stroke(panel, 6., Stroke::new(1., c.edge), StrokeKind::Inside);
            p.vline(
                panel.left() + 6.,
                (panel.top() + 9.)..=(panel.bottom() - 9.),
                Stroke::new(2., c.accent),
            );
            p.galley(panel.min + vec2(15., 10.), message, c.text);
        }
    }
}
