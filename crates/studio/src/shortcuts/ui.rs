use super::*;
use crate::{
    dock::chrome::{Chrome, cell, center, end, glyph, label, section},
    widgets::{color, icon, stroke_diamond},
};
use egui::{
    Align, Color32 as C, Frame, Layout, Margin, Rect, ScrollArea, Sense, Stroke, StrokeKind, Ui,
    pos2, vec2,
};
use lucide_icons::Icon;

mod editor;
mod list;

pub(crate) fn symbol(code: u16) -> Icon {
    match code {
        1 | 109 | 110 => Icon::Plus,
        2 | 11 => Icon::FolderOpen,
        3 | 4 | 5 | 59 | 60 => Icon::Image,
        6..=8 => Icon::Save,
        9 | 10 => Icon::Download,
        22 => Icon::MonitorSmartphone,
        24 => Icon::Keyboard,
        26 | 28 => Icon::Undo2,
        27 => Icon::Redo2,
        30 | 31 | 113 | 115 => Icon::Copy,
        116 => Icon::BrushCleaning,
        117 => Icon::Trash2,
        125..=135 => Icon::Lock,
        163..=167 => Icon::Merge,
        95..=170 | 316 => Icon::Layers,
        176 => Icon::Square,
        209 => Icon::Maximize,
        210 | 211 | 266 => Icon::ZoomIn,
        212 => Icon::ZoomOut,
        213 => Icon::FlipHorizontal2,
        214 | 263 => Icon::RotateCcw,
        215 | 216 => Icon::Grid2X2,
        217..=234 => Icon::Ruler,
        235 | 238 => Icon::Maximize2,
        259 | 314 => Icon::Paintbrush,
        260 => Icon::Eraser,
        261 => Icon::Pipette,
        262 => Icon::Hand,
        276 => Icon::Droplets,
        288 | 292 | 295 => Icon::PenTool,
        303 => Icon::ArrowLeftRight,
        306..=309 | 311 | 312 => Icon::Brush,
        348..=353 => Icon::ScanLine,
        319..=321 => Icon::Wand2,
        354..=372 => Icon::Layers,
        315 | 373..=379 => Icon::Palette,
        317 => Icon::History,
        322 => Icon::Fingerprint,
        441..=469 => Icon::Blend,
        _ => Icon::SlidersHorizontal,
    }
}

impl Desk {
    /// Put this in an existing horizontal toolbar. A single entry is enough
    /// on a tablet. Optional pinned items only occupy space when requested.
    pub fn shortcut_bar(&mut self, ui: &mut Ui, pad: bool) {
        let side = if pad { 38. } else { 30. };
        let r = icon(
            ui,
            Icon::Wrench,
            "快捷操作",
            self.shortcuts.page == Page::Quick,
            side,
        );
        if r.clicked() {
            self.shortcuts.quick(r.rect.left_bottom() + vec2(-6., 10.));
        }
        if !self.shortcuts.active.extras.show_pins {
            return;
        }
        let mut clicked = None;
        for &code in &self.shortcuts.active.extras.pins {
            if !self.supports_command(code) {
                continue;
            }
            if ui.available_width() < side + ui.spacing().item_spacing.x {
                break;
            }
            let Some(c) = get(code) else {
                continue;
            };
            let key = self.shortcuts.label(code);
            let group = self.shortcuts.category(code);
            let hint = if key.is_empty() {
                format!("{group} · {}", c.title)
            } else {
                format!("{group} · {}    {key}", c.title)
            };
            if icon(ui, symbol(code), &hint, false, side).clicked() {
                clicked = Some(code);
            }
        }
        if let Some(code) = clicked {
            self.run_command(code);
        }
    }
}

fn divider(ui: &Ui, r: Rect) {
    ui.painter().hline(
        r.x_range(),
        r.bottom() - 0.5,
        Stroke::new(1., color(ui).edge),
    );
}
fn btn(ui: &mut Ui, title: &str, active: bool) -> egui::Response {
    let c = color(ui);
    let mut b = egui::Button::new(egui::RichText::new(title).size(12.5).color(if active {
        c.accent
    } else {
        c.text
    }))
    .min_size(vec2(30., 30.))
    .corner_radius(4.);
    if active {
        b = b
            .fill(c.pink)
            .stroke(Stroke::new(1., c.accent.gamma_multiply(0.42)));
    }
    ui.add(b)
}
fn row(ui: &mut Ui, h: f32) -> Rect {
    ui.allocate_exact_size(vec2(ui.available_width(), h), Sense::hover())
        .0
}
fn line(ui: &mut Ui, id: &str, r: Rect, render: impl FnOnce(&mut Ui)) {
    let mut body = section(ui, id, r);
    body.spacing_mut().item_spacing.x = 6.;
    body.horizontal_centered(render);
}
fn right(ui: &mut Ui, render: impl FnOnce(&mut Ui)) {
    ui.with_layout(Layout::right_to_left(Align::Center), render);
}
fn note(ui: &mut Ui, text: &str, warn: bool) {
    ui.add(
        egui::Label::new(egui::RichText::new(text).size(12.5).color(if warn {
            color(ui).accent
        } else {
            color(ui).sub
        }))
        .wrap(),
    );
}

impl Shortcuts {
    pub(super) fn show(&mut self, ctx: &Context, available: &[&'static Command]) -> Action {
        let mut action = Action::None;
        let screen = ctx.screen_rect();
        let small = screen.width() < 660. || screen.height() < 520.;
        let quick = self.page == Page::Quick;
        let (title, tag, width, height) = match self.page {
            Page::Settings => (
                "快捷键设置",
                "K E Y B O A R D",
                930.,
                (screen.height() * 0.67).min(640.) + 138.,
            ),
            Page::Commands => ("命令搜索", "C O M M A N D S", 620., 564.),
            Page::Manual => ("操作指南", "S H O R T C U T S", 730., 716.),
            Page::Quick => ("操作", "", 366., 600.),
            Page::Closed => return Action::None,
        };
        let margin = if small { 8. } else { 16. };
        let width = f32::min(width, (screen.width() - margin * 2.).max(160.));
        let height = f32::min(height, (screen.height() - margin * 2.).max(148.));
        let touch = self.touch;
        let busy = self.busy();
        let c = Chrome::new(ctx.style().visuals.dark_mode);
        let frame = Frame::new()
            .fill(if quick { C::TRANSPARENT } else { c.sheet })
            .inner_margin(Margin::ZERO)
            .corner_radius(8.);
        egui::Modal::new("shortcut-workspace".into())
            .frame(frame)
            .show(ctx, |ui| {
                let r = if quick {
                    let bounds = ui
                        .allocate_exact_size(
                            vec2(
                                (screen.width() - 8.).max(1.),
                                (screen.height() - 8.).max(1.),
                            ),
                            Sense::hover(),
                        )
                        .0;
                    let at = pos2(
                        self.anchor
                            .x
                            .clamp(bounds.left(), (bounds.right() - width).max(bounds.left())),
                        self.anchor
                            .y
                            .clamp(bounds.top(), (bounds.bottom() - height).max(bounds.top())),
                    );
                    let r = Rect::from_min_size(at, vec2(width, height));
                    let fill = if ui.visuals().dark_mode {
                        C::from_rgba_unmultiplied(41, 42, 46, 246)
                    } else {
                        c.sheet
                    };
                    ui.painter()
                        .rect(r, 10., fill, Stroke::new(1., c.edge), StrokeKind::Inside);
                    if ui.input(|i| {
                        i.pointer.any_pressed()
                            && i.pointer.interact_pos().is_some_and(|p| !r.contains(p))
                    }) {
                        action = Action::Cancel;
                    }
                    r
                } else {
                    ui.allocate_exact_size(vec2(width, height), Sense::hover())
                        .0
                };
                let inset = if quick || small { 12. } else { 20. };
                let header = cell(
                    r.left(),
                    r.top(),
                    width,
                    if small || quick { 42. } else { 54. },
                );
                if !quick {
                    ui.painter().hline(
                        r.left()..=r.left() + width * 0.25,
                        r.top() + 1.5,
                        Stroke::new(3., C::from_rgb(172, 28, 48)),
                    );
                    divider(ui, header);
                }
                let center_y = header.center().y;
                let left = r.left() + inset;
                let right_x = r.right() - inset;
                stroke_diamond(
                    ui,
                    pos2(left + 7., center_y),
                    if quick { 5. } else { 7. },
                    c.accent,
                    C::from_rgb(155, 31, 50),
                );
                label(
                    ui,
                    cell(left + 21., header.top(), 108., header.height()),
                    title,
                    if quick { 13.5 } else { 16. },
                    c.text,
                );
                if width > 470. {
                    label(
                        ui,
                        cell(left + 131., header.top(), 170., header.height()),
                        tag,
                        11.,
                        c.sub,
                    );
                }
                let mut x = right_x;
                let mut control = |icon: Icon, tip: &str| {
                    x -= 34.;
                    c.icon(ui, cell(x, center_y - 16., 32., 32.), tip, icon, 17., false)
                        .clicked()
                };
                if control(Icon::X, "关闭") {
                    action = Action::Cancel;
                }
                if quick {
                    if control(Icon::Search, "搜索命令") {
                        action = Action::Search;
                    }
                    if control(Icon::Keyboard, "快捷键设置") {
                        action = Action::Settings(None);
                    }
                }
                let footer_h = if quick {
                    0.
                } else if small {
                    45.
                } else {
                    56.
                };
                let footer = cell(left, r.bottom() - footer_h, width - 2. * inset, footer_h);
                let status_h = if self.status.is_empty() { 0. } else { 27. };
                let body = Rect::from_min_max(
                    pos2(left, header.bottom() + 4.),
                    pos2(
                        right_x,
                        (footer.top() - status_h - 6.).max(header.bottom() + 5.),
                    ),
                );
                let mut content = section(ui, "shortcut-content", body);
                if busy {
                    content.disable();
                }
                match self.page {
                    Page::Settings => {
                        let Some(edit) = self.draft.as_mut() else {
                            return;
                        };
                        editor::settings(
                            &mut content,
                            edit,
                            &mut self.filter,
                            available,
                            touch,
                            &mut self.status,
                        );
                    }
                    Page::Quick => list::quick(
                        &mut content,
                        &self.active,
                        &mut self.filter,
                        available,
                        &mut action,
                    ),
                    Page::Manual => list::manual(
                        &mut content,
                        &self.active,
                        &mut self.filter,
                        available,
                        &mut action,
                    ),
                    Page::Commands => list::search(
                        &mut content,
                        &self.active,
                        &mut self.filter,
                        available,
                        &mut action,
                    ),
                    Page::Closed => {}
                }
                if !self.status.is_empty() {
                    let hint = cell(left, footer.top() - 27., footer.width(), 26.);
                    label(ui, hint, &self.status, 12.5, c.accent);
                    ui.interact(hint, ui.id().with("shortcut-notice"), Sense::hover())
                        .on_hover_text(&self.status);
                }
                if !quick {
                    divider(ui, footer.translate(vec2(0., -footer.height())));
                    line(ui, "shortcut-footer", footer, |ui| {
                        if busy {
                            ui.disable();
                        }
                        match self.page {
                            Page::Settings => {
                                let edit = self.draft.as_mut().unwrap();
                                editor::footer(
                                    ui,
                                    edit,
                                    &mut action,
                                    &mut self.filter,
                                    &mut self.status,
                                );
                            }
                            Page::Commands | Page::Manual => {
                                if btn(ui, "快捷键设置", false).clicked() {
                                    action = Action::Settings(None);
                                }
                                if width > 375. {
                                    if self.page == Page::Manual {
                                        if btn(ui, "命令搜索", false).clicked() {
                                            action = Action::Search;
                                        }
                                    } else if btn(ui, "操作指南", false).clicked() {
                                        action = Action::Manual;
                                    }
                                }
                                right(ui, |ui| {
                                    if btn(ui, "完成", true).clicked() {
                                        action = Action::Cancel;
                                    }
                                });
                            }
                            _ => {}
                        }
                    });
                }
            });
        action
    }
}
