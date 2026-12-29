use egui::{
    Align2, Color32 as C, FontFamily, FontId, Rect, Response, Sense, Stroke, StrokeKind, Ui,
    UiBuilder, pos2, vec2,
};
use lucide_icons::Icon;

#[derive(Clone, Copy)]
pub(crate) struct Chrome {
    pub sheet: C,
    pub mist: C,
    pub edge: C,
    pub field: C,
    pub hover: C,
    pub text: C,
    pub sub: C,
    pub accent: C,
    pub selected: C,
    pub pink: C,
    pub grip: C,
}

impl Chrome {
    pub fn from_visuals(v: &egui::Visuals) -> Self {
        let mut c = Self::new(v.dark_mode);
        if v.dark_mode && v.panel_fill == C::from_rgb(62, 63, 66) {
            let gray = |n: u8| C::from_rgb(n, n + 1, n + 4);
            c.sheet = gray(69);
            c.mist = gray(60);
            c.edge = gray(90);
            c.field = gray(46);
            c.hover = gray(85);
            c.selected = gray(92);
            c.grip = gray(104);
            c.pink = C::from_rgb(95, 52, 64);
        }
        c
    }
    pub fn new(dark: bool) -> Self {
        let rgb = C::from_rgb;
        if dark {
            Self {
                sheet: rgb(49, 50, 54),
                mist: rgb(41, 42, 46),
                edge: rgb(73, 73, 76),
                field: rgb(30, 30, 32),
                hover: rgb(64, 64, 68),
                text: rgb(241, 239, 238),
                sub: rgb(194, 192, 193),
                accent: rgb(250, 156, 166),
                selected: rgb(74, 74, 77),
                pink: rgb(85, 45, 57),
                grip: rgb(88, 88, 91),
            }
        } else {
            Self {
                sheet: C::WHITE,
                mist: rgb(238, 237, 235),
                edge: rgb(215, 211, 209),
                field: rgb(235, 233, 231),
                hover: rgb(241, 237, 237),
                text: rgb(41, 37, 42),
                sub: rgb(107, 103, 102),
                accent: rgb(157, 23, 39),
                selected: rgb(247, 231, 232),
                pink: rgb(247, 231, 232),
                grip: rgb(203, 201, 200),
            }
        }
    }

    pub fn field(self, ui: &Ui, r: Rect) {
        ui.painter().rect(
            r,
            3.0,
            self.field,
            Stroke::new(1.0, self.edge),
            StrokeKind::Inside,
        );
    }

    pub fn icon(
        self,
        ui: &Ui,
        r: Rect,
        key: &str,
        symbol: Icon,
        size: f32,
        active: bool,
    ) -> Response {
        let response = ui.interact(r, ui.make_persistent_id(key), Sense::click());
        let color = if active {
            ui.painter().rect_filled(r, 3.0, self.pink);
            self.accent
        } else if response.hovered() {
            ui.painter().rect_filled(r, 3.0, self.hover);
            self.text
        } else {
            self.sub
        };
        glyph(ui, r, symbol, size, color);
        response.on_hover_text(key)
    }

    pub fn action(self, ui: &Ui, r: Rect, text: &str, symbol: Icon, enabled: bool) -> bool {
        let response = ui.interact(
            r,
            ui.make_persistent_id(text),
            if enabled {
                Sense::click()
            } else {
                Sense::hover()
            },
        );
        let hot = enabled && response.hovered();
        let fill = if hot { self.hover } else { self.field };
        let ink = if !enabled {
            self.sub.gamma_multiply(0.5)
        } else if hot {
            self.accent
        } else {
            self.text
        };
        ui.painter().rect(
            r,
            4.0,
            fill,
            Stroke::new(1.0, self.edge),
            StrokeKind::Inside,
        );
        let start = r.center().x - 8.0 - 5.75 * text.chars().count() as f32;
        glyph(
            ui,
            cell(start, r.top(), 14.0, r.height()),
            symbol,
            14.0,
            ink,
        );
        label(
            ui,
            Rect::from_min_max(pos2(start + 18.0, r.top()), r.max),
            text,
            11.5,
            ink,
        );
        enabled && response.clicked()
    }
}

pub(crate) fn cell(x: f32, y: f32, width: f32, height: f32) -> Rect {
    Rect::from_min_size(pos2(x, y), vec2(width.max(0.0), height.max(0.0)))
}

pub(crate) fn section(ui: &mut Ui, key: &str, r: Rect) -> Ui {
    let mut body = ui.new_child(
        UiBuilder::new()
            .id_salt(key)
            .max_rect(r)
            .layout(egui::Layout::top_down(egui::Align::Min)),
    );
    body.set_clip_rect(ui.clip_rect().intersect(r));
    body.spacing_mut().item_spacing = vec2(0.0, 0.0);
    body
}

pub(crate) fn glyph(ui: &Ui, r: Rect, symbol: Icon, size: f32, color: C) {
    ui.painter().text(
        r.center(),
        Align2::CENTER_CENTER,
        char::from(symbol),
        FontId::new(size, FontFamily::Name("lucide".into())),
        color,
    );
}

pub(crate) fn label(ui: &Ui, r: Rect, text: &str, size: f32, color: C) {
    ui.painter().with_clip_rect(r).text(
        r.left_center(),
        Align2::LEFT_CENTER,
        text,
        FontId::proportional(size),
        color,
    );
}

pub(crate) fn center(ui: &Ui, r: Rect, text: &str, size: f32, color: C) {
    ui.painter().with_clip_rect(r).text(
        r.center(),
        Align2::CENTER_CENTER,
        text,
        FontId::proportional(size),
        color,
    );
}

pub(crate) fn end(ui: &Ui, r: Rect, text: &str, size: f32, color: C) {
    ui.painter().with_clip_rect(r).text(
        r.right_center(),
        Align2::RIGHT_CENTER,
        text,
        FontId::proportional(size),
        color,
    );
}

pub(crate) fn popup(ui: &mut Ui, key: &str, trigger: &Response, contents: impl FnOnce(&mut Ui)) {
    let id = ui.make_persistent_id(key);
    if trigger.clicked() {
        ui.memory_mut(|memory| memory.toggle_popup(id));
    }
    egui::popup_below_widget(
        ui,
        id,
        trigger,
        egui::PopupCloseBehavior::CloseOnClickOutside,
        |ui| {
            ui.spacing_mut().item_spacing = vec2(4.0, 3.0);
            ui.set_min_width(156.0);
            contents(ui);
        },
    );
}

pub(crate) fn command(ui: &mut Ui, text: &str, enabled: bool) -> bool {
    let (r, clicked) = ui.allocate_exact_size(
        vec2(ui.available_width().max(156.0), 23.0),
        if enabled {
            Sense::click()
        } else {
            Sense::hover()
        },
    );
    if enabled && clicked.hovered() {
        ui.painter()
            .rect_filled(r, 3.0, ui.visuals().widgets.hovered.bg_fill);
    }
    let text_col = ui.visuals().text_color();
    label(
        ui,
        r.shrink2(vec2(8.0, 0.0)),
        text,
        12.0,
        if enabled {
            text_col
        } else {
            text_col.gamma_multiply(0.46)
        },
    );
    if enabled && clicked.clicked() {
        ui.close_menu();
        ui.memory_mut(|m| m.close_popup());
        true
    } else {
        false
    }
}
