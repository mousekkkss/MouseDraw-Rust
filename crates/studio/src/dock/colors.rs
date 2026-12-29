use super::chrome::*;
use crate::desk::Desk;
use egui::{Color32 as C, Context, Mesh, Pos2, Rect, Sense, Stroke, StrokeKind, Ui, pos2, vec2};
use lucide_icons::Icon;

mod books;
#[cfg(test)]
mod checks;
mod exchange;
mod library;
mod mixer;
mod model;
mod pages;
mod palette;
mod precision;
mod storage;
mod swatch_binary;
use model::{Model, Page, Recent, Settings};

type Rgb = [u8; 3];

fn color([r, g, b]: Rgb) -> C {
    C::from_rgb(r, g, b)
}
fn hex([r, g, b]: Rgb) -> String {
    format!("#{r:02X}{g:02X}{b:02X}")
}

fn parse_hex(text: &str) -> Option<Rgb> {
    let raw = text.trim();
    let raw = raw.strip_prefix('#').unwrap_or(raw);
    if raw.len() != 6 || !raw.as_bytes().iter().all(u8::is_ascii_hexdigit) {
        return None;
    }
    let n = u32::from_str_radix(raw, 16).ok()?;
    Some([(n >> 16) as u8, (n >> 8) as u8, n as u8])
}

fn hsv([r, g, b]: Rgb, previous: [f32; 3]) -> [f32; 3] {
    let [r, g, b] = [r, g, b].map(|v| f32::from(v) / 255.0);
    let value = r.max(g).max(b);
    let spread = value - r.min(g).min(b);
    if value == 0.0 {
        return [previous[0], previous[1], 0.0];
    }
    if spread == 0.0 {
        return [previous[0], 0.0, value];
    }
    let sector = if value == r {
        (g - b) / spread
    } else if value == g {
        2.0 + (b - r) / spread
    } else {
        4.0 + (r - g) / spread
    };
    [sector.rem_euclid(6.0) / 6.0, spread / value, value]
}

fn rgb([h, s, v]: [f32; 3]) -> Rgb {
    let hue = h.rem_euclid(1.0) * 6.0;
    let channel = |n: f32| {
        let k = (n + hue).rem_euclid(6.0);
        let weight = k.min(4.0 - k).clamp(0.0, 1.0);
        (255.0 * v * (1.0 - s * weight)).round() as u8
    };
    [channel(5.0), channel(3.0), channel(1.0)]
}

// Two independent gradients maintain the bilinear saturation/value field
// across both triangles of the square. No texture upload on hue drags.
fn gradient(ui: &Ui, rect: Rect, colors: [C; 4]) {
    let mut mesh = Mesh::default();
    for (p, c) in [
        rect.left_top(),
        rect.right_top(),
        rect.right_bottom(),
        rect.left_bottom(),
    ]
    .into_iter()
    .zip(colors)
    {
        mesh.colored_vertex(p, c);
    }
    mesh.add_triangle(0, 1, 2);
    mesh.add_triangle(0, 2, 3);
    ui.painter().add(mesh);
}

fn position(ui: &Ui, r: Rect, key: &str) -> Option<Pos2> {
    let hit = ui
        .interact(r, ui.make_persistent_id(key), Sense::click_and_drag())
        .on_hover_cursor(egui::CursorIcon::Crosshair);
    if hit.is_pointer_button_down_on() || hit.clicked() || hit.dragged() {
        return hit.interact_pointer_pos();
    }
    None
}

#[derive(Default)]
pub(super) struct Colors {
    library: library::Library,
    books: books::Editor,
    transfer: exchange::Transfer,
    settings: Settings,
    panel: palette::Panel,
    grid_cache: pages::GridCache,
    recent: Recent,
    mix: mixer::Mixer,
    storage: storage::Storage,
    background: bool,
    pub precise: bool,
    remembered: [[f32; 3]; 2],
    last: [Option<Rgb>; 2],
    hex_text: String,
    hex_source: Option<Rgb>,
    custom_only: bool,
}

impl Colors {
    fn get(&self, desk: &Desk) -> Rgb {
        if self.background {
            desk.background
        } else {
            desk.color
        }
    }
    fn set(&self, desk: &mut Desk, value: Rgb) {
        if self.background {
            desk.background = value;
        } else {
            desk.color = value;
            desk.shell.transparent = false;
        }
    }
    fn bind(&mut self, desk: &Desk) -> [f32; 3] {
        let i = usize::from(self.background);
        let value = self.get(desk);
        if self.last[i] != Some(value) {
            self.remembered[i] = self.settings.model.read(value, self.remembered[i]);
            self.last[i] = Some(value);
        }
        self.remembered[i]
    }

    fn apply_coords(&mut self, desk: &mut Desk, value: [f32; 3]) {
        let i = usize::from(self.background);
        self.remembered[i] = value;
        let new = self.settings.model.color(value);
        self.last[i] = Some(new);
        self.set(desk, new);
    }
    fn swap(&mut self, desk: &mut Desk) {
        std::mem::swap(&mut desk.color, &mut desk.background);
        self.remembered.swap(0, 1);
        self.last.swap(0, 1);
        desk.shell.transparent = false;
    }
    pub fn show(
        &mut self,
        ui: &mut Ui,
        desk: &mut Desk,
        r: Rect,
        c: Chrome,
        palette: bool,
        custom: &mut Vec<Rgb>,
    ) {
        let mut body = section(ui, "color-body", r);
        if palette {
            self.swatches(&mut body, desk, r, c, custom);
            return;
        }
        let small = r.height() < 129.0;
        let x = r.left() + 8.0;
        let top = r.top() + if small { 6.0 } else { 9.0 };
        let bottom = r.bottom() - if small { 8.0 } else { 12.0 };
        let hue_x = r.right() - 29.0;
        let field_x = if small { x + 48.0 } else { x + 42.0 };
        let field = Rect::from_min_max(
            pos2(field_x, top),
            pos2(hue_x - if small { 8.0 } else { 11.0 }, bottom),
        );
        let hue = cell(hue_x, top, 17.0, bottom - top);
        if field.is_positive() {
            self.picker(&mut body, desk, field, hue);
        }
        let ui = &mut body;
        let pair_x = if small { x + 4.0 } else { x };
        for bg in [!self.background, self.background] {
            let at = if bg {
                cell(pair_x + 12.0, top + 13.0, 19.0, 19.0)
            } else {
                cell(pair_x + 1.0, top + 1.0, 19.0, 19.0)
            };
            let value = if bg { desk.background } else { desk.color };
            let name = if bg { "背景色" } else { "前景色" };
            ui.painter()
                .rect_filled(at.expand(1.0), 0.0, C::from_rgb(25, 25, 28));
            ui.painter().rect(
                at,
                0.0,
                color(value),
                Stroke::new(1.0, C::from_gray(222)),
                StrokeKind::Inside,
            );
            let hit = ui
                .interact(at, ui.make_persistent_id(name), Sense::click())
                .on_hover_text(format!("{name} {} · 双击精确调色", hex(value)));
            if hit.hovered() {
                ui.painter().rect_stroke(
                    at.expand(1.0),
                    0.0,
                    Stroke::new(1.0, c.accent),
                    StrokeKind::Inside,
                );
            }
            if hit.clicked() {
                self.background = bg;
            }
            if crate::widgets::double(&hit) {
                self.precise = true;
            }
        }
        let (swap, defaults, pick) = if small {
            (
                cell(x, top + 34.0, 20.0, 20.0),
                cell(x + 20.0, top + 34.0, 20.0, 20.0),
                cell(x + 10.0, top + 55.0, 20.0, 20.0),
            )
        } else {
            (
                cell(x + 3.0, top + 35.0, 24.0, 24.0),
                cell(x + 3.0, top + 62.0, 24.0, 19.0),
                cell(x + 3.0, top + 84.0, 24.0, 24.0),
            )
        };
        if c.icon(
            ui,
            swap,
            "对调前景与背景  X",
            Icon::ArrowLeftRight,
            14.0,
            false,
        )
        .clicked()
        {
            self.swap(desk);
        }
        let reset = ui
            .interact(
                defaults,
                ui.make_persistent_id("default-colors"),
                Sense::click(),
            )
            .on_hover_text("恢复黑白色  D");
        if reset.hovered() {
            ui.painter().rect_filled(defaults, 2.0, c.hover);
        }
        for (v, fill, edge) in [
            (2.0, C::WHITE, C::from_gray(32)),
            (-2.0, C::BLACK, C::from_gray(190)),
        ] {
            ui.painter().rect(
                Rect::from_center_size(defaults.center() + vec2(v, v), vec2(9.0, 9.0)),
                0.0,
                fill,
                Stroke::new(1.0, edge),
                StrokeKind::Inside,
            );
        }
        if reset.clicked() {
            desk.color = [0; 3];
            desk.background = [255; 3];
            desk.shell.transparent = false;
        }
        if c.icon(
            ui,
            pick,
            "吸取画布前景色",
            Icon::Pipette,
            14.0,
            desk.input.picker,
        )
        .clicked()
        {
            self.background = false;
            let enabled = !desk.input.picker || desk.input.pick_background;
            desk.selection_tool_reset();
            desk.input.clear_tools();
            desk.input.picker = enabled;
        }
    }

    fn picker(&mut self, ui: &mut Ui, desk: &mut Desk, field: Rect, hue: Rect) {
        if !field.is_positive() || hue.height() < 4.0 || hue.width() <= 0.0 {
            return;
        }
        let mut value = self.bind(desk);
        if let Some(p) = position(ui, hue, "hue") {
            value[0] = (1.0 - (p.y - hue.top()) / hue.height()).clamp(0.0, 1.0);
        }
        if let Some(p) = position(ui, field, "sv") {
            value[1] = ((p.x - field.left()) / field.width()).clamp(0.0, 1.0);
            value[2] = (1.0 - (p.y - field.top()) / field.height()).clamp(0.0, 1.0);
        }
        let i = usize::from(self.background);
        if value != self.remembered[i] {
            self.apply_coords(desk, value);
        }
        let [h, s, v] = value;
        palette::shade_field(ui, field, h, self.settings.model);
        for j in 0..6 {
            let f = j as f32 / 6.0;
            let g = (j + 1) as f32 / 6.0;
            let top = color(rgb([1.0 - f, 1.0, 1.0]));
            let bottom = color(rgb([1.0 - g, 1.0, 1.0]));
            let stripe = Rect::from_min_max(
                pos2(hue.left(), hue.top() + f * hue.height()),
                pos2(hue.right(), hue.top() + g * hue.height()),
            );
            gradient(ui, stripe, [top, top, bottom, bottom]);
        }
        let p = pos2(
            field.left() + s * field.width(),
            field.bottom() - v * field.height(),
        );
        ui.painter()
            .circle_stroke(p, 6.5, Stroke::new(1.0, C::from_black_alpha(130)));
        ui.painter()
            .circle_stroke(p, 5.5, Stroke::new(2.0, C::WHITE));
        let y = (hue.bottom() - h * hue.height()).clamp(hue.top() + 2.0, hue.bottom() - 2.0);
        let marker = cell(hue.left() - 2.0, y - 2.0, hue.width() + 4.0, 4.0);
        ui.painter().rect_stroke(
            marker.expand(1.0),
            1.0,
            Stroke::new(1.0, C::from_black_alpha(190)),
            StrokeKind::Inside,
        );
        ui.painter()
            .rect_stroke(marker, 1.0, Stroke::new(1.0, C::WHITE), StrokeKind::Inside);
    }

    fn swatches(
        &mut self,
        ui: &mut Ui,
        desk: &mut Desk,
        r: Rect,
        c: Chrome,
        custom: &mut Vec<Rgb>,
    ) {
        let r = r.shrink2(vec2(8.0, 6.0));
        let value = self.get(desk);
        let choose = cell(r.left(), r.top(), r.width() - 51.0, 24.0);
        c.field(ui, choose);
        label(
            ui,
            choose.shrink2(vec2(6.0, 0.0)),
            self.active_title(),
            12.0,
            c.text,
        );
        glyph(
            ui,
            cell(choose.right() - 20.0, choose.top(), 18.0, 24.0),
            Icon::ChevronDown,
            13.0,
            c.sub,
        );
        let choice = ui.interact(choose, ui.make_persistent_id("book"), Sense::click());
        self.desktop_books(ui, desk, choice);
        if c.icon(
            ui,
            cell(r.right() - 49.0, r.top(), 24.0, 24.0),
            "加入当前色板",
            Icon::Plus,
            15.0,
            false,
        )
        .clicked()
        {
            self.add_current(desk, custom);
        }
        if c.icon(
            ui,
            cell(r.right() - 24.0, r.top(), 24.0, 24.0),
            "精确调色",
            Icon::Palette,
            15.0,
            false,
        )
        .clicked()
        {
            self.precise = true;
        }
        let content = Rect::from_min_max(r.min + vec2(0.0, 29.0), r.max);
        let mut child = section(ui, "swatches", content);
        let mut remove = None;
        egui::ScrollArea::vertical()
            .id_salt("palette-grid")
            .show(&mut child, |ui| {
                let active = self.library.current();
                let count = active
                    .map_or(custom.len() + if self.custom_only { 0 } else { 72 }, |b| {
                        b.colors.len()
                    });
                if count == 0 {
                    ui.label("点 ＋ 加入当前颜色");
                    return;
                }
                let cols = (ui.available_width() / 21.0).max(1.0) as usize;
                let size = ui.available_width() / cols as f32;
                let (box_rect, _) = ui.allocate_exact_size(
                    vec2(ui.available_width(), count.div_ceil(cols) as f32 * size),
                    Sense::hover(),
                );
                for i in 0..count {
                    let named = active.and_then(|b| b.colors.get(i));
                    let swatch = named
                        .map(|v| v.rgb)
                        .or_else(|| custom.get(i).copied())
                        .unwrap_or_else(|| {
                            let k = i - custom.len();
                            let h = (k % 12) as f32 / 12.0;
                            if k < 12 {
                                [((k * 255) / 11) as u8; 3]
                            } else {
                                let (s, v) = [
                                    (0.0, 1.0),
                                    (0.33, 1.0),
                                    (0.72, 1.0),
                                    (1.0, 1.0),
                                    (0.81, 0.72),
                                    (0.76, 0.44),
                                ][k / 12];
                                rgb([h, s, v])
                            }
                        });
                    let chip = cell(
                        box_rect.left() + (i % cols) as f32 * size,
                        box_rect.top() + (i / cols) as f32 * size,
                        size - 2.0,
                        size - 2.0,
                    );
                    if !ui.is_rect_visible(chip) {
                        continue;
                    }
                    let hit = ui
                        .interact(chip, ui.make_persistent_id(("chip", i)), Sense::click())
                        .on_hover_text(named.map_or_else(|| hex(swatch), library::Chip::describe));
                    ui.painter().rect_filled(chip, 2.0, color(swatch));
                    if value == swatch || hit.hovered() {
                        ui.painter().rect_stroke(
                            chip,
                            2.0,
                            Stroke::new(1.5, c.text),
                            StrokeKind::Inside,
                        );
                    }
                    if hit.clicked() {
                        self.choose_chip(desk, swatch, named.is_some_and(|c| c.transparent));
                    }
                    if named.is_some() || i < custom.len() {
                        hit.context_menu(|ui| {
                            if command(ui, "移除此色样", true) {
                                remove = Some(i);
                            }
                        });
                    }
                }
            });
        if let Some(i) = remove {
            if let Some(chips) = self.library.colors() {
                chips.remove(i);
            } else {
                custom.remove(i);
            }
            self.books.reset();
        }
    }

    pub fn editor(&mut self, ctx: &Context, desk: &mut Desk, panel: Rect, _c: Chrome) {
        if !self.precise {
            return;
        }
        let mut open = true;
        let position = pos2((panel.left() - 315.0).max(0.0), panel.top());
        egui::Window::new("精确调色")
            .id(egui::Id::new("dock-precise"))
            .open(&mut open)
            .default_pos(position)
            .default_width(285.0)
            .resizable(false)
            .collapsible(false)
            .show(ctx, |ui| {
                ui.horizontal(|ui| {
                    ui.selectable_value(&mut self.background, false, "前景色");
                    ui.selectable_value(&mut self.background, true, "背景色");
                    if ui.button("对调").clicked() {
                        self.swap(desk);
                    }
                });
                let (r, _) = ui.allocate_exact_size(vec2(275.0, 165.0), Sense::hover());
                self.picker(
                    ui,
                    desk,
                    cell(r.left(), r.top(), 244.0, 165.0),
                    cell(r.right() - 20.0, r.top(), 17.0, 165.0),
                );
                self.sliders(ui, desk);
                ui.horizontal(|ui| {
                    let (sample, _) = ui.allocate_exact_size(vec2(40.0, 23.0), Sense::hover());
                    ui.painter().rect_filled(sample, 2.0, color(self.get(desk)));
                    self.hex_edit(ui, desk, 100.);
                    if ui.button("复制色值").clicked() {
                        ctx.copy_text(hex(self.get(desk)));
                    }
                });
            });
        self.precise = open;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hue_field_and_hex_preserve_selected_color() {
        assert_eq!(rgb([0.0, 1.0, 1.0]), [255, 0, 0]);
        assert_eq!(rgb([1.0 / 3.0, 1.0, 1.0]), [0, 255, 0]);
        assert_eq!(rgb([2.0 / 3.0, 1.0, 1.0]), [0, 0, 255]);
        for value in [
            [0, 0, 0],
            [255, 255, 255],
            [159, 23, 39],
            [33, 200, 189],
            [2, 5, 3],
        ] {
            assert_eq!(rgb(hsv(value, [0.73, 0.6, 0.4])), value);
            assert_eq!(parse_hex(&hex(value)), Some(value));
        }
        assert_eq!(hsv([0; 3], [0.61, 0.4, 1.0]), [0.61, 0.4, 0.0]);
        assert_eq!(parse_hex("你好"), None);
    }
}
/// Inline HSV field for fill dialogs. The held hue survives edits at
/// black and zero saturation. An untouched swatch retains all 16 bits.
pub(crate) fn fill_field(ui:&mut Ui,bytes:&mut Rgb,held:&mut [f32;3],height:f32)->bool{
    let (r,_)=ui.allocate_exact_size(vec2(ui.available_width(),height+29.),Sense::hover());
    let field=cell(r.left(),r.top(),r.width(),height);
    let hue=cell(r.left(),r.bottom()-17.,r.width(),17.);
    if rgb(*held)!=*bytes{*held=hsv(*bytes,*held);}
    let prior=*held;
    if let Some(p)=position(ui,hue,"fill-hue"){held[0]=((p.x-hue.left())/hue.width()).clamp(0.,1.);}
    if let Some(p)=position(ui,field,"fill-sv"){
        held[1]=((p.x-field.left())/field.width()).clamp(0.,1.);
        held[2]=((field.bottom()-p.y)/field.height()).clamp(0.,1.);
    }
    let [h,s,v]=*held;
    palette::shade_field(ui,field,h,Model::Hsv);
    for i in 0..6{
        let a=i as f32/6.;let b=(i+1)as f32/6.;
        let start=color(rgb([a,1.,1.]));let end=color(rgb([b,1.,1.]));
        gradient(ui,cell(hue.left()+hue.width()*a,hue.top(),hue.width()/6.,hue.height()),[start,end,end,start]);
    }
    let p=pos2(field.left()+field.width()*s,field.bottom()-field.height()*v);
    let x=(hue.left()+h*hue.width()).clamp(hue.left()+2.,hue.right()-2.);
    for (offset,col)in [(1.,C::from_black_alpha(206)),(0.,C::WHITE)]{
        let stroke=Stroke::new(1.6,col);
        ui.painter().circle_stroke(p,5.5+offset,stroke);
        ui.painter().rect_stroke(cell(x-2.,hue.top()-1.,4.,hue.height()+2.).expand(offset),1.,stroke,StrokeKind::Inside);
    }
    if prior==*held{return false;}
    *bytes=rgb(*held);
    true
}
