//! Native touch controls. Track each physical packet independently of the
//! presentation rate. An overrun beyond either end cannot consume the reverse
//! movement, even if many packets arrive before the next frame.
use super::*;
use crate::{Phase, Pointer, Source};
use egui::{Id, Key, LayerId, Order, Pos2};
use std::f32::consts::{FRAC_PI_2, TAU};
use std::time::Instant;

mod tools;
mod sketch;
mod number;
#[cfg(test)]
mod active_tests;
use tools::Binding;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum Param {
    Size,
    Power,
    Flow,
    Smooth,
    Hardness,
}
use Param::*;

#[derive(Clone, Copy)]
struct Target {
    area: Rect,
    layer: LayerId,
    kind: Binding,
    rail: bool,
}
#[derive(Clone, Copy)]
struct Drag {
    owner: (Source, u64),
    sketch: Option<(u64, Instant)>,
    at: Pos2,
    target: Target,
    origin: f32,
    value: f32,
    travel: f32,
    horizontal: Option<bool>,
    fine: bool,
    // Keep a tool adjustment provisional until release. Some setters
    // enable an outline or edit a live layer in a single undo step.
    preview: Option<f32>,
    retired: bool,
}
impl Drag {
    fn update(&mut self, pt: Pos2, shift: bool) -> Option<f32> {
        let t = self.target;
        if t.rail {
            let r = t.area;
            self.value = t
                .kind
                .value((r.bottom() - 13. - pt.y) / (r.height() - 26.).max(1.), true);
            return Some(t.kind.quantize(self.value, false));
        }
        let delta = pt - self.at;
        if self.horizontal.is_none() {
            if delta.x.abs().max(delta.y.abs())
                < if self.owner.0 == Source::Finger {
                    7.
                } else {
                    4.
                }
            {
                return None;
            }
            self.horizontal = Some(delta.x.abs() > delta.y.abs());
        }
        let (along, across) = if self.horizontal == Some(true) {
            (delta.x, delta.y.abs())
        } else {
            (-delta.y, delta.x.abs())
        };
        let step = along - self.travel;
        self.travel = along;
        self.fine = shift || across >= if self.fine { 52. } else { 68. };
        let (a, b) = t.kind.bounds();
        self.value = if self.fine {
            (self.value + step * if t.kind.whole_step() { 0.2 } else { 0.05 }).clamp(a, b)
        } else {
            t.kind
                .value(t.kind.ratio(self.value, false) + step / 270., false)
        };
        Some(t.kind.quantize(self.value, self.fine))
    }
}

#[derive(Default)]
pub(crate) struct Adjust {
    hits: [Option<Target>; 2],
    active: Option<Drag>,
    slide: Option<sketch::range::Slide>,
    edit: Option<Binding>,
    number: Option<String>,
    fresh: bool,
}
impl Adjust {
    pub(crate) fn sketch_dial_hint(&self) -> Option<(Instant, &'static str)> {
        let drag = self.active.as_ref()?;
        let (_, since) = drag.sketch?;
        (!drag.retired && drag.horizontal.is_none()).then_some((since, drag.target.kind.label()))
    }

    pub(crate) fn gradient_preview(&self, desk: &Desk) -> Option<u16> {
        let drag = self.active?;
        let binding = drag.target.kind;
        if drag.retired || binding.gradient_layer.is_none() || !binding.current(desk) { return None; }
        Some(to_word(drag.preview?))
    }
    #[cfg(any(test, feature = "device-trial"))]
    pub fn size_center(&self) -> Option<Pos2> {
        self.hits[0].map(|t| t.area.center())
    }
    #[cfg(test)]
    pub fn strength_center(&self) -> Option<Pos2> {
        self.hits[1].map(|t| t.area.center())
    }
    pub fn begin(&mut self) {
        self.hits = [None; 2];
    }
    pub fn dragging(&self) -> bool {
        self.active.is_some()
    }
    pub(crate) fn numeric_readout(&self) -> bool {
        self.active.is_some_and(|drag| !drag.retired && (drag.fine || drag.target.kind.numeric()))
    }
    pub fn modal(&self) -> bool {
        self.edit.is_some()
    }
    pub fn close(&mut self) -> bool {
        self.number = None;
        self.slide = None;
        self.edit.take().is_some()
    }
}

impl Desk {
    pub(super) fn adjust_enabled(&self, param: Param) -> bool {
        Binding::for_desk(self, param).is_some()
    }

    pub fn cancel_adjust(&mut self) -> bool {
        let Some(d) = self.shell.adjust.active.take() else {
            return false;
        };
        if !d.retired && !d.target.kind.special() { d.target.kind.set(self, d.origin); }
        self.context.request_repaint();
        true
    }
    pub fn adjust_pointer(&mut self, p: Pointer, pt: Pos2) -> bool {
        let owner = (p.source, p.id);
        if self.shell.adjust.active.is_none() {
            if p.phase != Phase::Down
                || p.buttons & 6 != 0
                || self.input.ui.is_some()
                || self.input.contact.is_some()
                || self.input.gesture.active()
                || self.input.sampling.is_some()
                || self.input.pan.is_some()
                || self.focus
                || self.gallery.open
                || self.projects.modal()
                || self.shell.settings
                || self.shell.adjust.modal()
                || self.shortcuts.modal()
                || self.lan.open
                || self.close
                || self.shell.action_dialog.is_some()
                || self.catalogue.studio
                || self.catalogue.pen_open
                || self.materials.modal()
            {
                return false;
            }
            let Some(&t) = self
                .shell
                .adjust
                .hits
                .iter()
                .flatten()
                .find(|t| t.area.contains(pt))
            else {
                return false;
            };
            if !t.kind.current(self) || !self.workbench_available(pt) { return false; }
            if self
                .context
                .layer_id_at(pt)
                .is_some_and(|l| l != t.layer && l.order > Order::Background)
            {
                return false;
            }
            let initial = t.kind.get(self);
            self.shell.adjust.active = Some(Drag {
                owner,
                sketch: (self.shell.active_layout == Mode::Sketch && !t.rail)
                    .then(|| (p.time_us, Instant::now())),
                at: pt,
                target: t,
                origin: initial,
                value: initial,
                travel: 0.,
                horizontal: None,
                fine: false,
                preview: None,
                retired: false,
            });
            self.input.hover = None;
            self.raw.events.push(egui::Event::PointerGone);
        }
        let Some(mut drag) = self.shell.adjust.active else {
            return false;
        };
        if drag.owner != owner {
            return true;
        }
        if drag.retired || !drag.target.kind.current(self) {
            // Keep ownership until lift even if the user switches back to
            // the old tool. No moved or released sample may enter its UI.
            drag.retired = true;
            self.shell.adjust.active =
                (!matches!(p.phase, Phase::Up | Phase::Cancel | Phase::Leave)).then_some(drag);
            return true;
        }
        if matches!(p.phase, Phase::Cancel | Phase::Leave) {
            self.cancel_adjust();
            return true;
        }
        if p.phase == Phase::Hover {
            return true;
        }
        if let Some((down, _)) = drag.sketch
            && drag.horizontal.is_none()
            && self.take_sketch_drag(p, pt, drag.at, p.time_us.saturating_sub(down), drag.target.layer)
        {
            self.shell.adjust.active = None;
            return true;
        }
        self.timing.control();
        let kind = drag.target.kind;
        if let Some(v) = drag.update(pt, self.raw.modifiers.shift) {
            if kind.special() && p.phase != Phase::Up {
                drag.preview = Some(v);
            } else {
                kind.set(self, v);
            }
        } else if p.phase == Phase::Up {
            if kind.gradient_layer.is_some() {
                self.shell.adjust.number = Some(decimal(kind.get(self)));
                self.shell.adjust.fresh = true;
            }
            self.shell.adjust.edit = Some(kind);
        }
        self.shell.adjust.active = (p.phase != Phase::Up).then_some(drag);
        self.context.request_repaint();
        true
    }
    pub(super) fn slider_touch(&mut self, ui: &Ui, r: Rect, kind: Param, rail: bool) {
        let Some(kind) = Binding::for_desk(self, kind) else { return; };
        let c = color(ui);
        self.shell.adjust.hits[usize::from(!kind.is_size())] = Some(Target {
            kind,
            area: r,
            rail,
            layer: ui.layer_id(),
        });
        let value = kind.get(self);
        let ratio = kind.ratio(value, rail);
        let active = self
            .shell
            .adjust
            .active
            .is_some_and(|a| !a.retired && a.target.kind == kind);
        let h = ui.interact(r, ui.id().with(("instrument", kind.is_size(), kind.code)), Sense::hover());
        let text = kind.label();
        if rail {
            let x = r.center().x;
            let h0 = r.height() - 26.;
            let bottom = r.bottom() - 13.;
            let y = bottom - h0 * ratio;
            ui.painter()
                .rect_filled(cell(x - 2.5, r.top() + 13., 5., h0), 3., c.edge);
            ui.painter().rect_filled(
                cell(x - 2.5, y, 5., bottom - y),
                3.,
                c.accent.gamma_multiply(0.84),
            );
            let thumb = cell(x - 15., y - 9., 30., 18.);
            ui.painter().rect(
                thumb,
                5.,
                if active { c.pink } else { c.sheet },
                Stroke::new(1., if active { c.accent } else { c.grip }),
                StrokeKind::Inside,
            );
            ui.painter()
                .hline(x - 7.5..=x + 7.5, y, Stroke::new(1., c.sub));
        } else {
            let sketch = self.shell.active_layout == Mode::Sketch;
            let radius =
                (r.width().min(r.height()) / 2. - 3.8).clamp(8., if sketch { 14.6 } else { 18.5 });
            if sketch || active || h.hovered() {
                ui.painter().circle_filled(
                    r.center(),
                    radius + if active || h.hovered() { 2. } else { 0. },
                    if active || h.hovered() {
                        c.hover
                    } else {
                        c.sheet
                    },
                );
            }
            ui.painter()
                .circle_stroke(r.center(), radius, Stroke::new(2.6, c.edge));
            if ratio > 0. {
                let count = (ratio * 48.).ceil().max(2.) as usize;
                let points = (0..=count)
                    .map(|i| {
                        r.center()
                            + Vec2::angled(-FRAC_PI_2 + ratio * TAU * i as f32 / count as f32)
                                * radius
                    })
                    .collect();
                ui.painter().add(Shape::line(
                    points,
                    Stroke::new(
                        2.4,
                        if self.shell.active_layout == Mode::Sketch {
                            c.sub
                        } else {
                            c.accent
                        },
                    ),
                ));
            }
            let digits = if (value - value.round()).abs() > 0.01 {
                format!("{value:.1}")
            } else {
                format!("{value:.0}")
            };
            let suffix = if kind.is_size() { "" } else { "%" };
            center(
                ui,
                r,
                &format!("{digits}{suffix}"),
                (2. * radius / (digits.len() + suffix.len()) as f32 * 1.52)
                    .clamp(8., if sketch { 10. } else { 11. }),
                c.text,
            );
        }
        if !active && h.hovered() {
            let scroll = ui.input(|i| i.raw_scroll_delta.y);
            if scroll.abs() > 0.01 {
                let (a, b) = kind.bounds();
                kind.set(
                    self,
                    (value + scroll.signum() * (value * 0.04).round().max(1.)).clamp(a, b),
                );
            }
            h.on_hover_text(if rail {
                text.to_owned()
            } else {
                format!("{text} · 横拖或竖拖调整，偏离拖动轴或按 Shift 精调")
            });
        }
    }
    pub(super) fn slider_value(&mut self, ui: &Ui, r: Rect, kind: Param) {
        let Some(kind) = Binding::for_desk(self, kind) else { return; };
        let c = color(ui);
        let hit = ui.interact(r, ui.id().with(("count", kind.is_size(), kind.code)), Sense::click());
        if hit.hovered() {
            ui.painter().rect_filled(r, 4., c.hover);
        }
        let text = kind.rail_text(kind.get(self));
        center(
            ui,
            r,
            &text,
            (r.width() * 1.56 / text.len() as f32).clamp(9., 12.),
            c.sub,
        );
        if hit.clicked() {
            self.shell.adjust.edit = Some(kind);
            self.shell.adjust.number = Some(decimal(kind.get(self)));
            self.shell.adjust.fresh = true;
        }
    }
    pub fn adjust_panel(&mut self, ctx: &Context) {
        if let Some(drag) = self.shell.adjust.active
            && !drag.retired && drag.target.kind.current(self)
            && (drag.target.rail || drag.horizontal.is_some())
            && !self.projection.shows_brush_trial(self.frame_count)
        {
            let a = drag.target;
            let c = Chrome::from_visuals(&ctx.style().visuals);
            let painter =
                ctx.layer_painter(LayerId::new(Order::Tooltip, Id::new("tip-size-readout")));
            let screen = ctx.screen_rect();
            let size = vec2(150., 136.);
            let x = if a.area.center().x > screen.center().x {
                a.area.left() - size.x - 15.
            } else {
                a.area.right() + 15.
            };
            let p = crate::shell::position(
                None,
                pos2(x, a.area.center().y - 68.),
                screen.shrink(4.),
                size,
            );
            let box_ = Rect::from_min_size(p, size);
            painter.rect(
                box_,
                11.,
                c.mist,
                Stroke::new(1., c.edge),
                StrokeKind::Inside,
            );
            let [r, g, b] = self.color;
            let center = p + vec2(75., 54.);
            let radius = Binding::for_desk(self, Size).map_or(29., |b|
                (b.get(self) * self.view.zoom / 2.).clamp(1., 42.));
            let a8 = Binding::for_desk(self, Power).map_or(255, |b| (b.get(self) * 2.55).round() as u8);
            painter.circle_filled(center, radius, C::from_rgba_unmultiplied(r, g, b, a8));
            painter.circle_stroke(center, radius, Stroke::new(0.7, c.sub));
            let prefix = if drag.fine { "精调 · " } else { "" };
            let msg = format!(
                "{prefix}{}　{} {}",
                a.kind.label(),
                decimal(a.kind.get(self)),
                a.kind.unit()
            );
            painter.text(
                p + vec2(75., 114.),
                egui::Align2::CENTER_CENTER,
                msg,
                egui::FontId::proportional(12.),
                c.text,
            );
        }
        let Some(kind) = self.shell.adjust.edit else {
            return;
        };
        if !kind.current(self) {
            self.shell.adjust.close();
            return;
        }
        if self.shell.active_layout == Mode::Sketch && self.shell.adjust.number.is_none()
            && matches!(kind.kind, Size | Power) && kind.gradient_layer.is_none()
        {
            self.sketch_adjust_panel(ctx, kind);
            return;
        }
        let mut done = false;
        let response = egui::Modal::new("pen-dials".into()).show(ctx, |ui| {
            let c = color(ui);
            let w = (ctx.screen_rect().width() - 52.).clamp(175., 328.);
            ui.set_width(w);
            ui.horizontal(|ui| {
                ui.label(
                    RichText::new(kind.title(self))
                        .size(15.)
                        .color(c.text),
                );
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if icon(ui, Icon::X, "关闭", false, 30.).clicked() {
                        done = true;
                    }
                });
            });
            egui::ScrollArea::vertical()
                .id_salt("dial-content")
                .max_height((ctx.screen_rect().height() - 113.).max(80.))
                .show(ui, |ui| {
                    if let Some(mut text) = self.shell.adjust.number.take() {
                        let (a, b) = kind.bounds();
                        let mut apply = ui.input(|i| i.key_pressed(Key::Enter));
                        ui.horizontal(|ui| {
                            ui.label(kind.label());
                            let field = ui
                                .add(
                                    egui::TextEdit::singleline(&mut text)
                                        .desired_width(w - 130.)
                                        .char_limit(8),
                                );
                            if field.changed() {
                                self.shell.adjust.fresh = false;
                            }
                            if !field.has_focus() && !field.lost_focus() && !self.ime.active() {
                                number::physical(ui, &mut text, &mut self.shell.adjust.fresh);
                            }
                            ui.label(kind.unit());
                        });
                        let valid = text
                            .replace(',', ".")
                            .parse::<f32>()
                            .ok()
                            .filter(|v| v.is_finite() && *v >= a && *v <= b);
                        ui.colored_label(
                            if valid.is_some() { c.sub } else { c.accent },
                            format!("范围  {a} – {b} {}", kind.unit()),
                        );
                        let mut back = false;
                        for row in [
                            ["7", "8", "9", "退格"],
                            ["4", "5", "6", "清空"],
                            ["1", "2", "3", "取消"],
                            ["0", ".", "确定", ""],
                        ] {
                            ui.horizontal(|ui| {
                                let side = (w - 18.) * 0.25;
                                for key in row {
                                    if key.is_empty() {
                                        continue;
                                    }
                                    let width = if key == "确定" {
                                        side * 2. + 6.
                                    } else {
                                        side
                                    };
                                    let btn = egui::Button::new(key)
                                        .min_size(vec2(width, 40.))
                                        .selected(key == "确定");
                                    if ui
                                        .add_enabled(key != "确定" || valid.is_some(), btn)
                                        .clicked()
                                    {
                                        match key {
                                            "确定" => apply = true,
                                            "取消" => back = true,
                                            _ => number::press(&mut text, &mut self.shell.adjust.fresh, key),
                                        }
                                    }
                                }
                            });
                        }
                        if apply && let Some(v) = valid {
                            kind.set(self, v);
                            done = true;
                        }
                        if !back {
                            self.shell.adjust.number = Some(text);
                        } else if kind.gradient_layer.is_some() {
                            done = true;
                        }
                    } else {
                        for k in [Size, Power, Flow, Smooth] {
                            let Some(k) = Binding::for_desk(self, k) else { continue; };
                            let (a, b) = k.bounds();
                            let mut value = k.get(self);
                            let (r, _) = ui.allocate_exact_size(vec2(w, 42.), Sense::hover());
                            if k == kind {
                                ui.painter().rect_filled(r, 6., c.pink);
                            }
                            let fx = if k.kind == Size { 1. } else { 100. };
                            value /= fx;
                            if control(
                                ui,
                                cell(r.left() + 4., r.top(), w - 46., r.height()),
                                k.label(),
                                &mut value,
                                (a / fx, b / fx),
                                k.unit(),
                                k.kind == Size,
                            )
                            .changed()
                            {
                                k.set(self, value * fx);
                            }
                            if c.icon(
                                ui,
                                cell(r.right() - 37., r.top() + 3., 34., 34.),
                                k.label(),
                                Icon::Calculator,
                                16.,
                                false,
                            )
                            .clicked()
                            {
                                self.shell.adjust.edit = Some(k);
                                self.shell.adjust.number = Some(decimal(k.get(self)));
                                self.shell.adjust.fresh = true;
                            }
                        }
                        if !kind.special() { ui.horizontal_wrapped(|ui| {
                            if ui.button("笔刷设置").clicked() {
                                self.run_command(313);
                                done = true;
                            }
                            ui.checkbox(&mut self.controls.pressure_enabled, "启用笔压");
                            self.symmetry(ui);
                        }); }
                    }
                });
        });
        if done || response.should_close() {
            self.shell.adjust.close();
        }
    }
}
fn decimal(n: f32) -> String {
    format!("{n:.2}")
        .trim_end_matches('0')
        .trim_end_matches('.')
        .to_string()
}

fn to_word(percent: f32) -> u16 {
    (f64::from(percent.clamp(0., 100.)) * 65535. / 100.).round() as u16
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn rail_curve_and_rotary_mapping_round_trip() {
        let size = Binding::ordinary(Size);
        for n in [1., 3., 17., 27., 50., 126., 255., 512., 800., 1200.] {
            for rail in [true, false] {
                assert!((size.value(size.ratio(n, rail), rail) - n).abs() < 0.001);
            }
        }
        assert!((size.ratio(27., true) - 0.229).abs() < 0.002);
        assert!((Binding::ordinary(Power).value(0.79, true) - 79.).abs() < 1e-4);
    }
    #[test]
    fn dial_chooses_one_axis_and_reverses_after_overshoot() {
        let t = Target {
            area: Rect::NOTHING,
            kind: Binding::ordinary(Power),
            rail: false,
            layer: LayerId::background(),
        };
        let mut d = Drag {
            owner: (Source::Finger, 42),
            sketch: None,
            at: Pos2::ZERO,
            target: t,
            origin: 40.,
            value: 40.,
            travel: 0.,
            horizontal: None,
            fine: false,
            preview: None,
            retired: false,
        };
        assert_eq!(d.update(pos2(5., 4.), false), None);
        assert_eq!(d.update(pos2(0., -270.), false), Some(100.));
        assert_eq!(d.update(pos2(0., -243.), false), Some(90.));
        assert_eq!(d.update(pos2(80., -253.), false), Some(90.5));
        assert_eq!(d.update(pos2(60., -263.), false), Some(91.));
        assert_eq!(d.update(pos2(40., -236.), false), Some(81.));
    }
}
