use super::*;

pub(super) fn shorthand(text: &str) -> Option<Rgb> {
    let raw = text.trim();
    let raw = raw.strip_prefix('#').unwrap_or(raw);
    if raw.len() != 3 {
        return None;
    }
    let mut result = [0; 3];
    for (slot, v) in result.iter_mut().zip(raw.chars()) {
        *slot = v.to_digit(16)? as u8 * 17;
    }
    Some(result)
}

/// A real numeric control shares its unrounded value with the gradient.
/// Keep its touch target taller than the track that represents the range.
fn channel(
    ui: &mut Ui,
    key: &str,
    q: &mut f32,
    max: f32,
    gradient_color: impl Fn(f32) -> Rgb,
) -> bool {
    let c = Chrome::from_visuals(ui.visuals());
    let (row, _) = ui.allocate_exact_size(vec2(ui.available_width(), 30.), Sense::hover());
    let left = row.left();
    let top = row.top();
    let text_w = if row.width() < 230. { 52. } else { 61. };
    let hit = cell(left + 23., top, row.width() - text_w - 31., row.height());
    let track = hit.shrink2(vec2(2., 7.));
    let input = cell(row.right() - text_w, top + 1., text_w, 28.);
    let old = *q;
    if track.is_positive() {
        let drag = ui.interact(
            hit,
            ui.make_persistent_id(("component", key)),
            Sense::click_and_drag(),
        );
        if (drag.clicked()
            || drag.dragged()
            || drag.drag_stopped()
            || drag.is_pointer_button_down_on())
            && let Some(p) = drag.interact_pointer_pos()
        {
            *q = ((p.x - track.left()) / track.width()).clamp(0., 1.);
        }
        let mut mesh = Mesh::default();
        for i in 0..=24u32 {
            let v = i as f32 / 24.;
            let ink = color(gradient_color(v));
            let x = track.left() + track.width() * v;
            mesh.colored_vertex(pos2(x, track.top()), ink);
            mesh.colored_vertex(pos2(x, track.bottom()), ink);
            if i > 0 {
                let j = i * 2;
                mesh.add_triangle(j - 2, j - 1, j);
                mesh.add_triangle(j - 1, j + 1, j);
            }
        }
        ui.painter().add(mesh);
        let x = track.left() + track.width() * *q;
        ui.painter().line_segment(
            [pos2(x, track.top() - 2.), pos2(x, track.bottom() + 2.)],
            Stroke::new(4., C::BLACK),
        );
        ui.painter().line_segment(
            [pos2(x, track.top() - 1.), pos2(x, track.bottom() + 1.)],
            Stroke::new(2., C::WHITE),
        );
    }
    label(ui, cell(left + 2., top, 20., 30.), key, 12., c.sub);
    let mut value = *q * max;
    let (step, decimals, symbol) = if max == 255. {
        (1., 0, "")
    } else if max == 360. {
        (0.5, 1, "°")
    } else {
        (0.2, 1, "%")
    };
    let mut slot = section(ui, key, input);
    if slot
        .add_sized(
            input.size(),
            egui::DragValue::new(&mut value)
                .range(0.0..=max)
                .speed(step)
                .suffix(symbol)
                .max_decimals(decimals),
        )
        .changed()
    {
        *q = (value / max).clamp(0., 1.);
    }
    *q != old
}

impl Colors {
    pub(super) fn hex_edit(&mut self, ui: &mut Ui, desk: &mut Desk, width: f32) {
        let value = self.get(desk);
        if self.hex_source != Some(value) {
            self.hex_source = Some(value);
            self.hex_text = hex(value);
        }
        let compact = width < 99.;
        let mut input = egui::TextEdit::singleline(&mut self.hex_text)
            .font(egui::FontId::monospace(if width < 79. { 11. } else { 13. }))
            .desired_width(width)
            .char_limit(7);
        if compact {
            let pad = ((ui.available_height() - 15.) * 0.5).clamp(2., 10.) as i8;
            input = input.frame(false).margin(egui::Margin::symmetric(6, pad));
        }
        let edit = ui.add(input);
        let confirm = edit.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
        if edit.changed() || confirm {
            let candidate = parse_hex(&self.hex_text).or_else(|| {
                if confirm {
                    shorthand(&self.hex_text)
                } else {
                    None
                }
            });
            if let Some(c) = candidate {
                self.set(desk, c);
                self.hex_source = Some(c);
            }
        }
        if edit.lost_focus() {
            self.hex_text = hex(self.get(desk));
        }
        edit.on_hover_text("输入六位 HEX，或输入三位后按回车");
    }

    pub(super) fn model(&mut self, mode: Model) {
        if mode != self.settings.model {
            self.settings.model = mode;
            self.last = [None, None];
        }
        self.panel.channels = if mode == Model::Hsv { 1 } else { 2 };
    }

    pub(super) fn sliders(&mut self, ui: &mut Ui, desk: &mut Desk) {
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().interact_size.y = 27.;
            for (i, name) in ["RGB", "HSV", "HLS", "CMYK"].into_iter().enumerate() {
                if ui
                    .selectable_label(self.panel.channels == i, name)
                    .clicked()
                {
                    self.panel.channels = i;
                    if i == 1 || i == 2 {
                        self.model(if i == 1 { Model::Hsv } else { Model::Hls });
                    }
                }
            }
        });
        let c = self.get(desk);
        match self.panel.channels {
            0 => {
                let mut channels = c;
                for (i, key) in ["R", "G", "B"].into_iter().enumerate() {
                    let mut q = f32::from(channels[i]) / 255.;
                    if channel(ui, key, &mut q, 255., |f| {
                        let mut v = channels;
                        v[i] = (255. * f).round() as u8;
                        v
                    }) {
                        channels[i] = (255. * q).round() as u8;
                    }
                }
                if channels != c {
                    self.set(desk, channels);
                }
            }
            3 => {
                let mut q = self
                    .panel
                    .coordinates
                    .filter(|(v, _)| *v == c)
                    .map_or_else(|| model::cmyk(c), |(_, v)| v);
                let mut changed = false;
                for (i, key) in ["C", "M", "Y", "K"].into_iter().enumerate() {
                    let start = q;
                    changed |= channel(ui, key, &mut q[i], 100., |f| {
                        let mut v = start;
                        v[i] = f;
                        model::process(v)
                    });
                }
                if changed {
                    let new = model::process(q);
                    self.panel.coordinates = Some((new, q));
                    self.set(desk, new);
                }
            }
            _ => {
                let mode = self.settings.model;
                let mut q = self.bind(desk);
                let keys = if mode == Model::Hsv {
                    [(0, "H"), (1, "S"), (2, "V")]
                } else {
                    [(0, "H"), (2, "L"), (1, "S")]
                };
                let mut changed = false;
                for (i, key) in keys {
                    let start = q;
                    changed |= channel(ui, key, &mut q[i], if i == 0 { 360. } else { 100. }, |f| {
                        let mut v = start;
                        v[i] = f;
                        mode.color(v)
                    });
                }
                if changed {
                    self.apply_coords(desk, q);
                }
            }
        }
    }
}
