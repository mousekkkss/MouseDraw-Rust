use crate::{desk::Desk, widgets::color};
use egui::{Align2, Color32, FontId, Rect, Stroke, Ui, pos2, vec2};

fn scale_for(pixels: f32) -> f32 {
    let scale = 10_f32.powf(pixels.log10().floor());
    for m in [1., 2., 5.] {
        if scale * m >= pixels {
            return scale * m;
        }
    }
    scale * 10.
}
impl Desk {
    pub fn guides(&self, ui: &Ui) {
        let v = &self.view;
        let r = v.rect;
        if r.width() < 5. || r.height() < 5. {
            return;
        }
        let corners = [
            r.left_top(),
            r.right_top(),
            r.right_bottom(),
            r.left_bottom(),
        ]
        .map(|p| v.document(p));
        let visible = Rect::from_points(&corners);
        if self.grid {
            let target = visible.intersect(Rect::from_min_size(egui::Pos2::ZERO, v.size));
            let stroke = Stroke::new(0.8, Color32::from_rgba_unmultiplied(79, 141, 194, 126));
            let paint = ui.painter().with_clip_rect(r);
            let step = if v.zoom >= 10. {
                1.
            } else {
                scale_for(28. / v.zoom).max(1.)
            };
            if target.is_positive() {
                for k in
                    (target.left() / step).ceil() as i32..=(target.right() / step).floor() as i32
                {
                    let x = k as f32 * step;
                    paint.line_segment(
                        [
                            v.screen(pos2(x, target.top())),
                            v.screen(pos2(x, target.bottom())),
                        ],
                        stroke,
                    );
                }
                for k in
                    (target.top() / step).ceil() as i32..=(target.bottom() / step).floor() as i32
                {
                    let y = k as f32 * step;
                    paint.line_segment(
                        [
                            v.screen(pos2(target.left(), y)),
                            v.screen(pos2(target.right(), y)),
                        ],
                        stroke,
                    );
                }
            }
        }
        if !self.rulers {
            return;
        }
        let c = color(ui);
        let min = r.min - vec2(20., 20.);
        let tick = Stroke::new(0.8, c.sub);
        ui.painter().rect_filled(
            Rect::from_min_size(min, vec2(r.width() + 20., 20.)),
            0.,
            c.mist,
        );
        ui.painter().rect_filled(
            Rect::from_min_size(min, vec2(20., r.height() + 20.)),
            0.,
            c.mist,
        );
        let start = v.document(r.min);
        for horizontal in [true, false] {
            let a = if horizontal {
                vec2(1., 0.)
            } else {
                vec2(0., 1.)
            };
            let b = v.document(r.min + a) - start;
            let (origin, unit) = if b.x.abs() > b.y.abs() {
                (start.x, b.x)
            } else {
                (start.y, b.y)
            };
            if unit.abs() < 1e-6 {
                continue;
            }
            let span = if horizontal { r.width() } else { r.height() };
            let major = scale_for(unit.abs() * 68.).max(1.);
            let step = major / 5.;
            let end = origin + span * unit;
            for n in ((origin.min(end) / step).ceil() as i64
                ..=(origin.max(end) / step).floor() as i64)
                .take(4096)
            {
                let value = n as f32 * step;
                let p = r.min + a * ((value - origin) / unit);
                let long = n.rem_euclid(5) == 0;
                let extent = if long { 12. } else { 5. };
                let q = if horizontal {
                    p - vec2(0., extent)
                } else {
                    p - vec2(extent, 0.)
                };
                ui.painter().line_segment([p, q], tick);
                if long {
                    let label = format!("{value:.0}");
                    if horizontal {
                        ui.painter().text(
                            p + vec2(3., -12.),
                            Align2::LEFT_CENTER,
                            label,
                            FontId::proportional(10.5),
                            c.sub,
                        );
                    } else {
                        let galley =
                            ui.painter()
                                .layout_no_wrap(label, FontId::proportional(10.5), c.sub);
                        ui.painter().add(
                            egui::epaint::TextShape::new(p - vec2(18., 3.), galley, c.sub)
                                .with_angle(-std::f32::consts::FRAC_PI_2),
                        );
                    }
                }
            }
        }
        if let Some(at) = self.input.hover
            && r.contains(at)
        {
            ui.painter()
                .vline(at.x, min.y..=r.top(), Stroke::new(1., c.accent));
            ui.painter()
                .hline(min.x..=r.left(), at.y, Stroke::new(1., c.accent));
        }
        ui.painter().text(
            min + vec2(10., 10.),
            Align2::CENTER_CENTER,
            "px",
            FontId::proportional(10.5),
            c.sub,
        );
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn grid_density_stays_bounded() {
        for z in [0.005, 0.05, 0.1, 0.15, 0.25, 0.5, 1., 2., 5., 64.] {
            let pitch = scale_for(28. / z) * z;
            assert!((27.99..=70.01).contains(&pitch));
        }
    }
}
