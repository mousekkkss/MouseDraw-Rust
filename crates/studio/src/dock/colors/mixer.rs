//! Local scratch surface. It has no document ID, layer selection, sync route
//! or reference to a live project. A completed save contains only paint.
use super::*;
use crate::{Phase, Pointer, Source};
use egui::{TextureHandle, TextureOptions, Vec2};
use mousedraw_canvas::{Brush, Color, EDGE, InkPoint, Tiles, Tool, rgba8};
use mousedraw_ink::{Stroke as Pen, Surface, Symmetry};
use serde::{Deserialize, Serialize};
use std::collections::VecDeque;

pub(super) const W: u32 = 768;
pub(super) const H: u32 = 512;
const COLS: u32 = W / EDGE;
const ALL: u32 = (1 << (COLS * (H / EDGE))) - 1;
const OPTIONS: [(&str, Option<Rgb>); 5] = [
    ("无背景", None),
    ("白色", Some([255; 3])),
    ("灰色", Some([136; 3])),
    ("黑色", Some([18; 3])),
    ("米色", Some([232, 221, 201])),
];

#[derive(Clone, Copy, PartialEq, Default, Serialize, Deserialize)]
enum Mode {
    #[default]
    Paint,
    Drag,
    Current,
    Erase,
    Pick,
    Move,
}
#[derive(Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub(super) struct Options {
    mode: Mode,
    size: f32,
    opacity: f32,
    back: usize,
    pressure: bool,
    pigment: bool,
}
impl Default for Options {
    fn default() -> Self {
        Self {
            mode: Mode::Paint,
            size: 54.,
            opacity: 0.85,
            back: 4,
            pressure: true,
            pigment: true,
        }
    }
}
impl Options {
    pub fn validate(&mut self) {
        self.size = self.size.clamp(1., 320.);
        self.opacity = self.opacity.clamp(0., 1.);
        self.back = self.back.min(OPTIONS.len() - 1);
    }
}

#[derive(Default)]
struct Plane {
    pixels: Tiles,
    original: Tiles,
    changed: u32,
    upload: u32,
}
impl Surface for Plane {
    fn size(&self) -> [u32; 2] {
        [W, H]
    }
    fn row(&self, x: u32, y: u32) -> &[Color] {
        self.pixels.row(x, y, W)
    }
    fn row_mut(&mut self, x: u32, y: u32) -> &mut [Color] {
        let bit = 1 << ((y / EDGE) * COLS + x / EDGE);
        self.changed |= bit;
        self.upload |= bit;
        self.pixels.row_mut(x, y, W)
    }
    fn has_baseline(&self) -> bool {
        true
    }
    fn baseline_row(&self, x: u32, y: u32) -> Option<&[Color]> {
        Some(self.original.row(x, y, W))
    }
    fn reset_to_baseline(&mut self) {
        self.upload |= self.changed;
        self.pixels = self.original.clone();
    }
}

fn key(i: u32) -> [u32; 2] {
    [i % COLS, i / COLS]
}
fn bits(mut mask: u32) -> impl Iterator<Item = u32> {
    std::iter::from_fn(move || {
        if mask == 0 {
            return None;
        }
        let i = mask.trailing_zeros();
        mask &= mask - 1;
        Some(i)
    })
}
fn image(tiles: &Tiles, x: u32, y: u32, w: u32, h: u32) -> egui::ColorImage {
    let mut image = egui::ColorImage::new([w as usize, h as usize], C::TRANSPARENT);
    for row in 0..h {
        for column in (0..w).step_by(EDGE as usize) {
            let offset = (w * row + column) as usize;
            for (dest, &v) in
                image.pixels[offset..]
                    .iter_mut()
                    .zip(tiles.row(x + column, y + row, W))
            {
                let [r, g, b, a] = rgba8(v);
                *dest = C::from_rgba_unmultiplied(r, g, b, a);
            }
        }
    }
    image
}

// Approximate artist primaries. Keep the common white component separate,
// then redistribute the chromatic fraction between yellow and blue so their
// overlap produces green. This is an artistic model, not spectral color.
fn pigment([r, g, b, _]: Color) -> [f32; 4] {
    let white = r.min(g).min(b);
    let [r, g, b] = [r, g, b].map(|v| f32::from(v - white));
    let blue = b + (g - r).max(0.);
    let red = (r - g).max(0.);
    let scale = r.max(g).max(b) / red.max(g).max(blue).max(1.);
    [red * scale, g * scale, blue * scale, f32::from(white)]
}
fn from_pigment([red, yellow, blue, white]: [f32; 4]) -> [u16; 3] {
    let r = red + (yellow - blue).max(0.);
    let b = (blue - yellow).max(0.);
    let scale = red.max(yellow).max(blue) / r.max(yellow).max(b).max(1.);
    [r, yellow, b].map(|v| (white + scale * v).round() as u16)
}
fn combine(base: Color, coat: Color) -> Color {
    if base[3] == 0 || coat[3] == 65535 {
        return coat;
    }
    if coat[3] == 0 {
        return base;
    }
    let top = f32::from(coat[3]);
    let alpha = top + f32::from(base[3]) * (1. - top / 65535.);
    let t = top / alpha;
    let a = pigment(base);
    let b = pigment(coat);
    let [r, g, b] = from_pigment(std::array::from_fn(|i| a[i] + (b[i] - a[i]) * t));
    [r, g, b, alpha.round() as u16]
}

struct Contact {
    pen: Pen,
    last: InkPoint,
    coat: Option<Plane>,
    dabs: Vec<mousedraw_ink::Dab>,
}
impl Contact {
    fn compose(plane: &mut Plane, coat: &mut Plane) {
        // Recompose only tiles touched since the previous input, against a
        // stable baseline. Repeated updates cannot amplify stroke opacity.
        for index in bits(std::mem::take(&mut coat.upload)) {
            let [x, y] = key(index);
            let origin = plane.original.tile([x, y]);
            let paint = coat.pixels.tile([x, y]);
            if origin.is_none() || paint.is_none() {
                plane.pixels.set([x, y], paint.or(origin).cloned());
            } else {
                let original = origin.unwrap().pixels();
                let applied = paint.unwrap().pixels();
                for j in 0..EDGE {
                    let offset = (EDGE * j) as usize;
                    let out = plane.pixels.row_mut(x * EDGE, y * EDGE + j, W);
                    for (i, dst) in out.iter_mut().enumerate() {
                        *dst = combine(original[offset + i], applied[offset + i]);
                    }
                }
            }
            plane.changed |= 1 << index;
            plane.upload |= 1 << index;
        }
    }
    fn push(&mut self, point: InkPoint, plane: &mut Plane) {
        self.last = point;
        self.dabs.clear();
        self.pen
            .push_into(point, self.coat.as_mut().unwrap_or(plane), &mut self.dabs);
    }
    fn finish(self, plane: &mut Plane) {
        if let Some(mut coat) = self.coat {
            self.pen.finish_at(self.last, &mut coat);
            Self::compose(plane, &mut coat);
        } else {
            self.pen.finish_at(self.last, plane);
        }
    }
}

#[derive(Default)]
pub(super) struct Mixer {
    surface: Plane,
    undo: VecDeque<(Tiles, u32)>,
    redo: Vec<(Tiles, u32)>,
    serial: u64,
    contact: Option<Box<Contact>>,
    owner: Option<(Source, u64)>,
    packet_frame: Option<(u64, bool)>,
    texture: Option<TextureHandle>,
    zoom: f32,
    pan: Vec2,
    pub changed: bool,
}
impl Mixer {
    pub fn release_texture(&mut self) {
        self.texture = None;
    }
    pub fn snapshot(&self) -> Tiles {
        if self.contact.is_some() {
            self.surface.original.clone()
        } else {
            self.surface.pixels.clone()
        }
    }
    pub fn load(&mut self, pixels: Tiles) {
        self.surface = Plane {
            pixels,
            upload: ALL,
            ..Plane::default()
        };
        self.undo.clear();
        self.redo.clear();
        self.changed = false;
    }
    fn start(
        &mut self,
        options: &Options,
        active: &Brush,
        foreground: Rgb,
        background: Rgb,
        ratio: f32,
        point: InkPoint,
    ) {
        self.end();
        let mut brush = if options.mode == Mode::Current {
            active.clone()
        } else {
            Brush {
                size: options.size,
                opacity: options.opacity,
                spacing: 0.08,
                hardness: if options.mode == Mode::Drag {
                    0.36
                } else {
                    0.7
                },
                smudge_strength: 1.,
                smudge_blur: 0.18,
                pressure_size: options.pressure,
                minimum_size: 0.22,
                ..Brush::default()
            }
        };
        brush.background = background.map(|v| u16::from(v) * 257);
        brush.symmetry = Symmetry::None;
        brush.document_per_pixel = ratio;
        brush.size = brush.size.min(768.);
        self.surface.original = self.surface.pixels.clone();
        self.surface.changed = 0;
        self.serial = self.serial.wrapping_add(1);
        let [r, g, b] = foreground.map(|v| u16::from(v) * 257);
        let tool = match options.mode {
            Mode::Erase => Tool::Eraser,
            Mode::Drag => Tool::Smudge,
            _ => Tool::Brush,
        };
        let mut contact = Contact {
            pen: Pen::new(brush, tool, [r, g, b, 65535], self.serial),
            last: point,
            dabs: Vec::new(),
            coat: (options.mode == Mode::Paint
                && options.pigment
                && !self.surface.original.is_empty())
            .then(Plane::default),
        };
        contact.push(point, &mut self.surface);
        self.contact = Some(Box::new(contact));
    }
    fn commit(&mut self) {
        let changed = std::mem::take(&mut self.surface.changed);
        let before = std::mem::take(&mut self.surface.original);
        if changed == 0 {
            return;
        }
        self.redo.clear();
        self.undo.push_back((before, changed));
        // 96 resident 128² RGBA16 pages correspond to 12 MiB of changed paint.
        while self.undo.len() > 32
            || self
                .undo
                .iter()
                .map(|(_, bits)| bits.count_ones())
                .sum::<u32>()
                > 96
        {
            self.undo.pop_front();
        }
        self.changed = true;
    }
    pub fn end(&mut self) {
        self.owner = None;
        if let Some(contact) = self.contact.take() {
            (*contact).finish(&mut self.surface);
            self.commit();
        }
    }
    fn cancel(&mut self) {
        self.owner = None;
        if self.contact.take().is_some() {
            self.surface.pixels = std::mem::take(&mut self.surface.original);
            self.surface.upload |= std::mem::take(&mut self.surface.changed);
        }
    }

    fn sample_point(&self, desk: &Desk, o: &Options, p: Pointer, area: Rect) -> InkPoint {
        let pos = pos2(p.x, p.y) / desk.ppp.max(0.01);
        let at = (pos - area.min) * (W as f32 / area.width());
        let pressure = if !o.pressure || matches!(p.source, Source::Finger | Source::Mouse) {
            1.
        } else if p.pressure.is_finite() && p.pressure > 0. {
            desk.controls.pressure(p.pressure)
        } else if p.phase == Phase::Up {
            0.
        } else {
            self.contact.as_ref().map_or(0.005, |c| c.last.pressure)
        };
        InkPoint {
            x: at.x,
            y: at.y,
            pressure,
            time_us: p.time_us,
            tilt_x: p.tilt_x,
            tilt_y: p.tilt_y,
            azimuth: p.azimuth,
        }
    }

    /// Pointer history is populated by the platform bridge in physical pixels.
    /// The surface is independent of the zoom and rotation of the main document.
    fn packets(
        &mut self,
        desk: &Desk,
        o: &Options,
        foreground: Rgb,
        visible: Rect,
        area: Rect,
        layer: Option<egui::LayerId>,
    ) -> bool {
        if matches!(o.mode, Mode::Move | Mode::Pick) || desk.input.palette_packets.is_empty() {
            return false;
        }
        // egui may run a second layout pass over the same native frame.
        if let Some((frame, handled)) = self.packet_frame
            && frame == desk.frame_count
        {
            return handled;
        }
        let mut handled = false;
        for &p in &desk.input.palette_packets {
            let id = (p.source, p.id);
            if p.phase == Phase::Down {
                let pos = pos2(p.x, p.y) / desk.ppp.max(0.01);
                if self.owner.is_some()
                    || p.buttons & 6 != 0
                    || !visible.contains(pos)
                    || layer.is_some_and(|l| {
                        desk.context
                            .layer_id_at(pos)
                            .is_some_and(|current| current != l)
                    })
                {
                    continue;
                }
                let point = self.sample_point(desk, o, p, area);
                let mut options = o.clone();
                if p.source == Source::Eraser {
                    options.mode = Mode::Erase;
                }
                self.start(
                    &options,
                    &desk.brushes[0],
                    foreground,
                    desk.background,
                    W as f32 / area.width(),
                    point,
                );
                self.owner = Some(id);
                handled = true;
                continue;
            }
            if self.owner != Some(id) {
                continue;
            }
            handled = true;
            if matches!(p.phase, Phase::Cancel | Phase::Leave) {
                self.cancel();
                continue;
            }
            let point = self.sample_point(desk, o, p, area);
            if let Some(contact) = self.contact.as_mut() {
                if p.phase == Phase::Up {
                    contact.last = point;
                    self.end();
                } else if p.phase == Phase::Move {
                    contact.push(point, &mut self.surface);
                }
            }
        }
        self.packet_frame = Some((desk.frame_count, handled));
        handled
    }
    fn history(&mut self, forward: bool) {
        self.end();
        let entry = if forward {
            self.redo.pop()
        } else {
            self.undo.pop_back()
        };
        if let Some((pixels, mask)) = entry {
            let current = (std::mem::replace(&mut self.surface.pixels, pixels), mask);
            if forward {
                self.undo.push_back(current);
            } else {
                self.redo.push(current);
            }
            self.surface.upload |= mask;
            self.changed = true;
        }
    }
    fn clear(&mut self) {
        self.end();
        let mut mask = 0;
        for ([x, y], _) in self.surface.pixels.iter() {
            mask |= 1 << (y * COLS + x);
        }
        self.surface.original = std::mem::take(&mut self.surface.pixels);
        self.surface.changed = mask;
        self.surface.upload |= mask;
        self.commit();
    }
    fn color(&self, p: InkPoint, back: Option<Rgb>) -> Option<Rgb> {
        if p.x < 0. || p.y < 0. || p.x >= W as f32 || p.y >= H as f32 {
            return None;
        }
        let c = self.surface.pixels.pixel(p.x as u32, p.y as u32);
        if c[3] == 0 {
            return back;
        }
        let alpha = f32::from(c[3]) / 65535.;
        Some(std::array::from_fn(|i| {
            let ink = f32::from(c[i]) / 257.;
            let out = back.map_or(ink, |b| ink * alpha + f32::from(b[i]) * (1. - alpha));
            out.round() as u8
        }))
    }
    fn draw(&mut self, ui: &Ui, r: Rect, view: Rect, background: Option<Rgb>) {
        let pixels = &self.surface.pixels;
        let update = std::mem::take(&mut self.surface.upload);
        let update = if self.texture.is_none() { 0 } else { update };
        let tex = self.texture.get_or_insert_with(|| {
            ui.ctx().load_texture(
                "local-mixing-area",
                image(pixels, 0, 0, W, H),
                TextureOptions::LINEAR,
            )
        });
        if update == ALL {
            tex.set(image(pixels, 0, 0, W, H), TextureOptions::LINEAR);
        } else {
            for index in bits(update) {
                let [a, b] = key(index);
                let (x, y) = (a * EDGE, b * EDGE);
                tex.set_partial(
                    [x as usize, y as usize],
                    image(pixels, x, y, EDGE, EDGE),
                    TextureOptions::LINEAR,
                );
            }
        }
        let painter = ui.painter().with_clip_rect(r);
        if let Some(back) = background {
            painter.rect_filled(r, 0., color(back));
        } else {
            painter.rect_filled(r, 0., C::from_gray(195));
            for y in 0..(r.height() / 12.).ceil() as usize {
                for x in (y % 2..(r.width() / 12.).ceil() as usize).step_by(2) {
                    painter.rect_filled(
                        cell(
                            r.left() + 12. * x as f32,
                            r.top() + 12. * y as f32,
                            12.,
                            12.,
                        ),
                        0.,
                        C::from_gray(225),
                    );
                }
            }
        }
        painter.image(
            tex.id(),
            view,
            Rect::from_min_max(Pos2::ZERO, pos2(1., 1.)),
            C::WHITE,
        );
    }

    pub fn ui(
        &mut self,
        ui: &mut Ui,
        desk: &Desk,
        o: &mut Options,
        value: Rgb,
        c: Chrome,
    ) -> Option<Rgb> {
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().interact_size.y = 29.;
            for (m, name) in [
                (Mode::Paint, "画笔"),
                (Mode::Drag, "混色"),
                (Mode::Current, "当前笔刷"),
                (Mode::Erase, "橡皮"),
                (Mode::Pick, "吸管"),
                (Mode::Move, "移动"),
            ] {
                if ui.selectable_value(&mut o.mode, m, name).changed() {
                    self.end();
                }
            }
        });
        let width = ui.available_width();
        let (board, hit) = ui.allocate_exact_size(
            vec2(width, width * H as f32 / W as f32),
            Sense::click_and_drag(),
        );
        self.zoom = self.zoom.clamp(1., 6.);
        if hit.dragged() && o.mode == Mode::Move {
            self.pan += hit.drag_delta();
        }
        let size = board.size() * self.zoom;
        let margin = (size - board.size()) * 0.5;
        self.pan = vec2(
            self.pan.x.clamp(-margin.x, margin.x),
            self.pan.y.clamp(-margin.y, margin.y),
        );
        let area = Rect::from_center_size(board.center() + self.pan, size);
        let scale = W as f32 / area.width();
        let mut result = None;
        let dragged = hit.dragged() || hit.is_pointer_button_down_on();
        let up = hit.drag_stopped() || hit.clicked();
        let raw = self.packets(
            desk,
            o,
            value,
            board.intersect(ui.clip_rect()),
            area,
            Some(ui.layer_id()),
        );
        if !raw
            && (dragged || up)
            && let Some(pos) = hit.interact_pointer_pos()
        {
            let delta = (pos - area.min) * scale;
            let pressure = if up && self.contact.is_some() {
                0.
            } else if o.pressure
                && desk.input.last_pressure > 0.
                && matches!(desk.input.ui, Some((crate::Source::Pen, _, _)))
            {
                desk.controls.pressure(desk.input.last_pressure)
            } else {
                1.
            };
            let point = InkPoint::new(delta.x, delta.y, pressure, (desk.now * 1e6) as u64);
            match o.mode {
                Mode::Pick => {
                    result = self.color(point, OPTIONS[o.back].1);
                }
                Mode::Move => {}
                _ => {
                    if let Some(contact) = self.contact.as_mut() {
                        if up {
                            contact.last = point;
                        } else if contact.last.x != point.x
                            || contact.last.y != point.y
                            || contact.last.pressure != point.pressure
                        {
                            contact.push(point, &mut self.surface);
                        }
                    } else {
                        self.start(o, &desk.brushes[0], value, desk.background, scale, point);
                    }
                }
            }
        }
        if !raw && (up || !ui.input(|i| i.pointer.primary_down())) {
            self.end();
        }
        if let Some(coat) = self.contact.as_mut().and_then(|c| c.coat.as_mut()) {
            Contact::compose(&mut self.surface, coat);
        }
        self.draw(ui, board, area, OPTIONS[o.back].1);
        ui.painter()
            .rect_stroke(board, 0., Stroke::new(1., c.edge), StrokeKind::Inside);
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().interact_size.y = 28.;
            if ui
                .add_enabled(!self.undo.is_empty(), egui::Button::new("撤销"))
                .clicked()
            {
                self.history(false);
            }
            if ui
                .add_enabled(!self.redo.is_empty(), egui::Button::new("重做"))
                .clicked()
            {
                self.history(true);
            }
            if ui.button("清空").clicked() {
                self.clear();
            }
            egui::ComboBox::from_id_salt("mix-paper")
                .width(75.)
                .selected_text(OPTIONS[o.back].0)
                .show_ui(ui, |ui| {
                    for (i, (name, _)) in OPTIONS.iter().enumerate() {
                        ui.selectable_value(&mut o.back, i, *name);
                    }
                });
        });
        match o.mode {
            Mode::Move => {
                ui.add(
                    egui::Slider::new(&mut self.zoom, 1.0..=6.)
                        .text("缩放")
                        .suffix("×"),
                );
                if ui.button("还原位置").clicked() {
                    self.zoom = 1.;
                    self.pan = Vec2::ZERO;
                }
            }
            Mode::Pick => {
                ui.label("在混色盘上拖动吸取颜色。");
            }
            Mode::Current => {
                ui.label("使用当前画笔的笔尖、双笔尖、纹理和动态。");
            }
            _ => {
                ui.spacing_mut().slider_width = (width - 125.).max(70.);
                ui.add(
                    egui::Slider::new(&mut o.size, 1.0..=320.)
                        .text("大小")
                        .suffix(" px"),
                );
                let mut amount = o.opacity * 100.;
                if ui
                    .add(
                        egui::Slider::new(&mut amount, 0.0..=100.)
                            .text("不透明度")
                            .suffix("%"),
                    )
                    .changed()
                {
                    o.opacity = amount / 100.;
                }
                ui.horizontal_wrapped(|ui| {
                    ui.checkbox(&mut o.pressure, "压感");
                    if o.mode == Mode::Paint {
                        ui.checkbox(&mut o.pigment, "颜料混色");
                    }
                });
            }
        }
        result
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample(id: u64, phase: Phase, x: f32, y: f32, pressure: f32, time_us: u64) -> Pointer {
        Pointer {
            id,
            source: Source::Pen,
            phase,
            x: x * 2.,
            y: y * 2.,
            pressure,
            time_us,
            tilt_x: 0.2,
            tilt_y: -0.3,
            azimuth: 0.7,
            buttons: if phase == Phase::Down || phase == Phase::Move {
                1
            } else {
                0
            },
        }
    }

    #[test]
    fn native_packet_batch_replays_pressure_tilt_and_lift_exactly_once() {
        let mut desk = Desk::new(Default::default(), false, None);
        desk.ppp = 2.;
        desk.brushes[0] = Brush {
            size: 23.,
            shape: mousedraw_ink::TipShape::Rectangle,
            ratio: 0.46,
            follow_azimuth: true,
            tilt: true,
            taper_end: 8.,
            pressure_opacity: true,
            stabilization: 0.2,
            ..Brush::default()
        };
        let mut mix = Mixer::default();
        let opts = Options {
            mode: Mode::Current,
            ..Options::default()
        };
        let r = cell(10., 20., 384., 256.);
        desk.input.palette_packets = vec![
            sample(41, Phase::Down, 100., 51., 0.32, 1000),
            sample(41, Phase::Move, 115., 45., 0.89, 12000),
            sample(76, Phase::Up, 98., 210., 0., 13000),
            sample(41, Phase::Move, 143., 61., 0.34, 23000),
            sample(41, Phase::Up, 160., 75., 0., 27500),
        ];
        assert!(mix.packets(&desk, &opts, desk.color, r, r, None));
        assert!(mix.packets(&desk, &opts, desk.color, r, r, None));
        assert_eq!(mix.undo.len(), 1);
        assert!(mix.contact.is_none());
        let mut brush = desk.brushes[0].clone();
        brush.document_per_pixel = 2.;
        brush.background = desk.background.map(|v| u16::from(v) * 257);
        let mut pen = Pen::new(brush, Tool::Brush, desk.color16(), 1);
        let mut reference = Plane::default();
        let packet = |x, y, pressure, time_us| InkPoint {
            x,
            y,
            pressure,
            tilt_x: 0.2,
            tilt_y: -0.3,
            azimuth: 0.7,
            time_us,
        };
        for (x, y, p, t) in [
            (180., 62., 0.32, 1000),
            (210., 50., 0.89, 12000),
            (266., 82., 0.34, 23000),
        ] {
            pen.push_into(
                packet(x, y, desk.controls.pressure(p), t),
                &mut reference,
                &mut Vec::new(),
            );
        }
        pen.finish_at(packet(300., 110., 0., 27500), &mut reference);
        assert!(!reference.pixels.is_empty());
        let actual = mix.snapshot();
        assert_eq!(actual.len(), reference.pixels.len());
        for (key, tile) in reference.pixels.iter() {
            assert_eq!(actual.tile(key).unwrap().pixels(), tile.pixels());
        }
        desk.frame_count += 1;
        desk.input.palette_packets = vec![
            sample(41, Phase::Down, 132., 104., 0.75, 30000),
            sample(41, Phase::Cancel, 136., 114., 0., 34000),
        ];
        mix.packets(&desk, &opts, desk.color, r, r, None);
        assert!(mix.snapshot().same(&actual));
        assert_eq!(mix.undo.len(), 1);
        assert!(!desk.editor.unsaved());
    }

    #[test]
    fn pigment_primary_mixtures_preserve_white_and_neutral_tints() {
        for c in [
            [65535, 32767, 0, 65535],
            [7000, 51111, 63312, 100],
            [122, 123, 124, 800],
            [651, 651, 651, 177],
        ] {
            let [r, g, b, _] = c;
            assert_eq!(from_pigment(pigment(c)), [r, g, b]);
        }
        let green = combine([65535, 65535, 0, 65535], [0, 0, 65535, 32768]);
        assert!(green[1] > 30000 && green[0] < 4 && green[2] < 4);
        assert_eq!(green[3], 65535);
        let pink = combine([65535; 4], [65535, 0, 0, 32768]);
        assert!(pink[0] == 65535 && pink[1] == pink[2] && pink[1] > 32000);
    }

    #[test]
    fn pigment_and_current_pen_have_their_own_reversible_surface() {
        let mut mix = Mixer::default();
        let pen = Brush {
            size: 15.,
            taper_end: 4.,
            symmetry: Symmetry::XY,
            ..Brush::default()
        };
        let mut options = Options {
            opacity: 1.,
            ..Options::default()
        };
        let p = InkPoint::new(127.5, 36.5, 1., 1000);
        mix.start(&options, &pen, [255, 255, 0], [255; 3], 1., p);
        assert!(mix.snapshot().is_empty());
        mix.end();
        let yellow = mix.snapshot();
        assert_eq!(yellow.pixel(127, 36), [65535, 65535, 0, 65535]);
        assert_eq!(yellow.len(), 2);
        options.opacity = 0.5;
        mix.start(&options, &pen, [0, 0, 255], [255; 3], 1., p);
        mix.end();
        let green = mix.snapshot();
        assert!(green.pixel(127, 36)[1] > 30000);
        assert!(green.pixel(127, 36)[2] < 4);
        assert_eq!(yellow.pixel(127, 36), [65535, 65535, 0, 65535]);
        mix.history(false);
        assert!(mix.snapshot().same(&yellow));
        mix.history(true);
        assert!(mix.snapshot().same(&green));
        mix.clear();
        assert!(mix.snapshot().is_empty());
        mix.history(false);
        assert!(mix.snapshot().same(&green));
        options.mode = Mode::Current;
        mix.start(
            &options,
            &pen,
            [73, 11, 49],
            [255; 3],
            1.,
            InkPoint::new(235.5, 60.5, 1., 3000),
        );
        mix.end();
        assert!(mix.snapshot().pixel(235, 60)[3] > 0);
        assert_eq!(mix.snapshot().pixel(W - 1 - 235, 60), [0; 4]);
        assert_eq!(pen.symmetry, Symmetry::XY);
        assert!(mix.redo.is_empty());
    }
}
