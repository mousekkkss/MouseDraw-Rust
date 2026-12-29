//! Desktop colour, properties and layer panes. All dimensions are logical
//! points, leaving the native renderer in control of display scaling.
pub(crate) mod chrome;
pub(crate) mod colors;
mod inspector;
mod layers;
mod overlay;

use crate::desk::Desk;
use chrome::*;
use egui::{
    Color32 as C, Context, CursorIcon, Frame, Key, Rect, Sense, SidePanel, Stroke, Ui, pos2, vec2,
};
use lucide_icons::Icon;
use serde::{Deserialize, Serialize};

const RAIL: f32 = 37.0;
const HEADER: f32 = 30.0;
const SPLIT: f32 = 5.0;

#[derive(Default, Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub(crate) struct Layout {
    // Width of the whole panel, colour height, property and info heights.
    lengths: [Option<f32>; 4],
    hidden: [bool; 2],
    swatches: bool,
    info: bool,
    solo: bool,
    colors: Vec<[u8; 3]>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
enum Group {
    Color,
    Properties,
    #[default]
    Layers,
}

#[derive(Debug, Clone, Copy)]
struct Track {
    height: f32,
    low: f32,
    high: f32,
    open: bool,
}

impl Track {
    fn closed() -> Self {
        Self {
            height: HEADER,
            low: HEADER,
            high: HEADER,
            open: false,
        }
    }
}

impl Layout {
    pub fn validated(mut self) -> Self {
        self.colors.truncate(512);
        for v in self.lengths.iter_mut().flatten() {
            *v = v.clamp(0., 1440.);
        }
        self
    }
    fn width(&self, screen: f32, available: f32) -> (f32, f32, f32) {
        let high = (available - 185.0).clamp(RAIL, 560.0);
        let low = 256.0_f32.min(high);
        let default = (screen * 0.21).clamp(298.0, 342.0);
        let current = self.lengths[0].unwrap_or(default).round().clamp(low, high);
        (current, low, high)
    }

    fn tracks(&self, h: f32, focus: Group) -> [Track; 2] {
        let tiny = h < 380.0;
        let one = h < 485.0;
        let layers_only = self.solo || (tiny && focus == Group::Layers);
        let color = !layers_only
            && !self.hidden[0]
            && (!one || focus != Group::Properties || self.hidden[1]);
        let properties = !layers_only && !self.hidden[1] && (!one || !color);
        let mut tracks = [Track::closed(); 2];
        if tiny {
            if color || properties {
                let i = usize::from(properties);
                let height = (h - HEADER * 2.0).max(0.0);
                tracks[i] = Track {
                    height,
                    open: true,
                    low: height,
                    high: height,
                };
            }
            return tracks;
        }
        let low_a = if color { 125.0 } else { HEADER };
        let low_b = if properties { 108.0 } else { HEADER };
        let layers = (h * 0.38).round().clamp(209.0, 354.0);
        let budget = (h - 2.0 * SPLIT - layers).max(low_a + low_b);
        let a = self.lengths[1].unwrap_or_else(|| (h * 0.215).round().clamp(128.0, 256.0));
        let b = if self.info {
            self.lengths[3].unwrap_or_else(|| (h * 0.19).round().clamp(169.0, 174.0))
        } else {
            self.lengths[2].unwrap_or_else(|| (h * 0.30).round().clamp(135.0, 336.0))
        };
        let mut a = if color {
            a.clamp(low_a, budget - low_b)
        } else {
            HEADER
        };
        let mut b = if properties {
            b.clamp(low_b, budget - low_a)
        } else {
            HEADER
        };
        if a + b > budget {
            if focus == Group::Properties {
                a = budget - b;
            } else {
                b = budget - a;
            }
        }
        [
            Track {
                height: a,
                low: low_a,
                high: (budget - b).max(low_a),
                open: color,
            },
            Track {
                height: b,
                low: low_b,
                high: (budget - a).max(low_b),
                open: properties,
            },
        ]
    }
}

struct Resize {
    track: usize,
    original: Option<f32>,
    start: f32,
    pointer: f32,
}

#[derive(Default)]
pub struct Dock {
    panel_rect: Option<Rect>,
    pub(crate) layout: Layout,
    reversed: bool,
    focus: Group,
    resize: Option<Resize>,
    colors: colors::Colors,
    properties: inspector::Properties,
    layers: layers::LayerPanel,
}

impl Desk {
    pub fn tick_colors(&mut self) {
        let mut dock = std::mem::take(&mut self.dock);
        dock.colors.tick_files(self, &mut dock.layout.colors);
        self.dock = dock;
    }
    pub fn layer_command(&mut self, code: u16) -> bool {
        let mut layers = std::mem::take(&mut self.dock.layers);
        let handled = layers.invoke(self, code);
        self.dock.layers = layers;
        handled
    }
    pub fn set_action_layers(&mut self,ids:&[u64]){
        self.dock.layers.replace_selection(self.editor.doc(),ids);
    }
    pub fn selected_layers(&self)->Vec<u64>{
        self.dock.layers.selected_layers(self.editor.doc())
    }
    pub fn layer_menu(&mut self, ui: &mut Ui) {
        let mut layers = std::mem::take(&mut self.dock.layers);
        layers.menu(ui, self);
        self.dock.layers = layers;
    }
    pub fn desktop_dock(&mut self, ctx: &Context) {
        let mut dock = std::mem::take(&mut self.dock);
        dock.show(self, ctx);
        self.dock = dock;
    }
}

impl Dock {
    pub fn color_pinned(&self) -> bool {
        self.colors.pinned()
    }
    pub fn importing(&self) -> bool {
        self.colors.importing()
    }
    pub fn exporting(&self) -> bool {
        self.colors.exporting()
    }
    pub fn color_file(&mut self, path: Option<std::path::PathBuf>) {
        self.colors.file(path);
    }
    pub fn colors_busy(&self) -> bool {
        self.colors.busy()
    }
    pub fn clear_layer_state(&mut self) {
        self.layers = Default::default();
        self.properties = Default::default();
    }
    pub fn swatches(&mut self) {
        self.layout.hidden[0] = false;
        self.layout.solo = false;
        self.layout.swatches = true;
        self.focus = Group::Color;
    }
    pub fn toggle_color_editor(&mut self) {
        self.colors.precise = !self.colors.precise;
    }
    pub fn color_page(&mut self, id: u16) {
        self.colors.page(id);
    }

    pub fn reset_layout(&mut self) {
        self.layout = Layout {
            colors: std::mem::take(&mut self.layout.colors),
            ..Default::default()
        };
        self.focus = Group::Layers;
        self.resize = None;
    }

    pub fn release_textures(&mut self) {
        self.layers.clear_thumbnails();
        self.colors.release_textures();
    }

    fn show(&mut self, desk: &mut Desk, ctx: &Context) {
        self.reversed = desk.controls.left_handed;
        let (width, low, high) = self
            .layout
            .width(ctx.screen_rect().width(), ctx.available_rect().width());
        let expanded = desk.panel && !desk.shell.options.overlay && width >= 230.0;
        let w = if expanded { width } else { RAIL };
        let c = Chrome::from_visuals(&ctx.style().visuals);
        let panel = if self.reversed {
            SidePanel::left("desktop-dock")
        } else {
            SidePanel::right("desktop-dock")
        }
        .resizable(false)
        .show_separator_line(false)
        .exact_width(w)
        .frame(Frame::NONE.fill(c.mist))
        .show(ctx, |ui| {
            let r = ui.max_rect();
            let rail = cell(
                if self.reversed {
                    r.right() - RAIL
                } else {
                    r.left()
                },
                r.top(),
                RAIL,
                r.height(),
            );
            self.rail(ui, desk, rail, desk.panel, c);
            if expanded {
                let body = if self.reversed {
                    cell(r.left(), r.top(), r.width() - RAIL, r.height())
                } else {
                    Rect::from_min_max(pos2(rail.right(), r.top()), r.max)
                };
                self.groups(ui, desk, body, c);
                let vertical = cell(
                    if self.reversed {
                        r.right() - 4.
                    } else {
                        r.left()
                    },
                    r.top(),
                    4.0,
                    r.height(),
                );
                self.divider(ui, vertical, 0, width, (low, high), c);
            }
        });
        self.panel_rect = Some(panel.response.rect);
    }

    fn rail(&mut self, ui: &mut Ui, desk: &mut Desk, r: Rect, open: bool, c: Chrome) {
        let x = r.left() + 3.0;
        let top = r.top();
        let bar = |y: f32| cell(x, top + y, 31.0, 31.0);
        let rule = |y| {
            ui.painter()
                .rect_filled(cell(x + 2.0, top + y, 27.0, 1.0), 0.0, c.edge)
        };
        ui.painter()
            .rect_filled(cell(r.right() - 1.0, top, 1.0, r.height()), 0.0, c.edge);
        let (action, mut arrow) = if open {
            ("收起面板", Icon::ChevronsRight)
        } else {
            ("展开面板", Icon::ChevronsLeft)
        };
        if self.reversed {
            arrow = if open {
                Icon::ChevronsLeft
            } else {
                Icon::ChevronsRight
            };
        }
        if c.icon(ui, bar(0.0), action, arrow, 15.0, false).clicked() {
            desk.panel = !open;
            desk.history_open = false;
            desk.brush_open = false;
            self.colors.precise = false;
        }
        rule(29.0);
        let offset = if open {
            0.0
        } else {
            if c.icon(ui, bar(34.0), "图层  F7", Icon::Layers, 17.0, false)
                .clicked()
            {
                desk.panel = true;
                self.focus = Group::Layers;
            }
            rule(70.0);
            42.0
        };
        if c.icon(
            ui,
            bar(34.0 + offset),
            "历史记录",
            Icon::History,
            17.0,
            desk.history_open,
        )
        .clicked()
        {
            desk.history_open = !desk.history_open;
            self.colors.precise = false;
            desk.brush_open = false;
        }
        if c.icon(ui, bar(65. + offset), "快捷操作", Icon::Wrench, 16., false)
            .clicked()
        {
            desk.shortcuts.search();
        }
        rule(101.0 + offset);
        if c.icon(
            ui,
            bar(107.0 + offset),
            "笔刷",
            Icon::Brush,
            17.0,
            desk.brush_open,
        )
        .clicked()
        {
            desk.brush_open = !desk.brush_open;
            desk.history_open = false;
            self.colors.precise = false;
        }
        if c.icon(
            ui,
            bar(138.0 + offset),
            "画笔设置",
            Icon::SlidersHorizontal,
            17.0,
            false,
        )
        .clicked()
        {
            desk.run_command(313);
            desk.history_open = false;
            self.colors.precise = false;
        }
        if c.icon(
            ui,
            bar(169.0 + offset),
            "精确调色  F6",
            Icon::Palette,
            17.0,
            self.colors.precise,
        )
        .clicked()
        {
            desk.history_open = false;
            desk.brush_open = false;
            self.toggle_color_editor();
        }
        rule(205.0 + offset);
        if c.icon(
            ui,
            bar(211. + offset),
            "素材库",
            Icon::Library,
            17.,
            desk.materials.open,
        )
        .clicked()
        {
            desk.materials.open = true;
        }
        if c.icon(
            ui,
            bar(242. + offset),
            "悬浮参考图",
            Icon::ImagePlus,
            17.,
            false,
        )
        .clicked()
        {
            desk.reference_from_file();
        }
    }

    fn groups(&mut self, ui: &mut Ui, desk: &mut Desk, r: Rect, c: Chrome) {
        let mut y = r.top();
        let tracks = self.layout.tracks(r.height(), self.focus);
        if !self.layout.solo {
            for (i, track) in tracks.iter().enumerate() {
                let group = if i == 0 {
                    Group::Color
                } else {
                    Group::Properties
                };
                let block = cell(r.left(), y, r.width(), track.height);
                ui.painter().rect_filled(block, 0.0, c.sheet);
                self.header(ui, desk, block, group, track.open, c);
                let body = Rect::from_min_max(pos2(block.left(), y + HEADER), block.max);
                if track.open && body.is_positive() {
                    if i == 0 {
                        self.colors.show(
                            ui,
                            desk,
                            body,
                            c,
                            self.layout.swatches,
                            &mut self.layout.colors,
                        );
                    } else {
                        self.properties
                            .show(ui, desk, body, c, self.layout.info, &mut self.layers);
                    }
                }
                y += track.height;
                if track.open && r.height() >= 380.0 {
                    let separator = cell(r.left(), y, r.width(), SPLIT);
                    let key = if i == 0 {
                        1
                    } else if self.layout.info {
                        3
                    } else {
                        2
                    };
                    self.divider(ui, separator, key, track.height, (track.low, track.high), c);
                    y += SPLIT;
                }
            }
        }
        let lower = Rect::from_min_max(pos2(r.left(), y), r.max);
        let open = lower.height() > HEADER + 1.0;
        self.header(ui, desk, lower, Group::Layers, open, c);
        if open {
            let body = Rect::from_min_max(pos2(lower.left(), y + HEADER), lower.max);
            self.layers.show(ui, desk, body, c);
        }
    }

    fn toggle(&mut self, group: Group, current: bool) {
        if group == Group::Layers {
            self.layout.solo = !self.layout.solo;
            self.focus = Group::Layers;
        } else {
            let i = usize::from(group == Group::Properties);
            self.layout.hidden[i] = current;
            self.focus = if current { Group::Layers } else { group };
        }
    }

    fn header(
        &mut self,
        ui: &mut Ui,
        desk: &mut Desk,
        r: Rect,
        group: Group,
        open: bool,
        c: Chrome,
    ) {
        let key = match group {
            Group::Color => "colors",
            Group::Properties => "props",
            Group::Layers => "layers",
        };
        let header = cell(r.left(), r.top(), r.width(), HEADER);
        let mut child = section(ui, key, header);
        let ui = &mut child;
        let (mut x, y) = (r.left(), r.top());
        ui.painter().rect_filled(header, 0.0, c.mist);
        ui.painter()
            .rect_filled(cell(x, y + HEADER - 1.0, r.width(), 1.0), 0.0, c.edge);
        if group != Group::Layers {
            let arrow = if open {
                Icon::ChevronDown
            } else {
                Icon::ChevronRight
            };
            if c.icon(
                ui,
                cell(x, y, 18.0, HEADER),
                if open { "折叠" } else { "展开" },
                arrow,
                13.0,
                false,
            )
            .clicked()
            {
                self.toggle(group, open);
            }
            x += 18.0;
        } else {
            let icon = if self.layout.solo {
                Icon::ChevronsDown
            } else {
                Icon::ChevronsUp
            };
            if c.icon(
                ui,
                cell(r.right() - 51.0, y, 24.0, HEADER),
                "最大化或恢复图层面板",
                icon,
                15.0,
                false,
            )
            .clicked()
            {
                self.toggle(group, open);
            }
        }
        let tabs: &[(&str, bool)] = match group {
            Group::Color => &[
                ("颜色", !self.layout.swatches),
                ("色板", self.layout.swatches),
            ],
            Group::Properties => &[("信息", self.layout.info), ("属性", !self.layout.info)],
            Group::Layers => &[("图层", true)],
        };
        for &(name, active) in tabs {
            let tab = cell(x, y, 44.0, HEADER);
            let hit = ui.interact(tab, ui.make_persistent_id(name), Sense::click());
            if active && open {
                ui.painter().rect_filled(tab, 0.0, c.edge);
                ui.painter()
                    .rect_filled(cell(x + 1.0, y + 1.0, 42.0, HEADER - 1.0), 0.0, c.sheet);
                ui.painter()
                    .rect_filled(cell(x + 1.0, y, 42.0, 2.0), 0.0, c.accent);
            } else if hit.hovered() {
                ui.painter().rect_filled(tab, 0.0, c.hover);
            }
            center(ui, tab, name, 12.0, if active { c.text } else { c.sub });
            if hit.double_clicked() {
                self.toggle(group, open);
            } else if hit.clicked() {
                self.focus = group;
                match group {
                    Group::Color => {
                        self.layout.hidden[0] = false;
                        self.layout.swatches = name == "色板";
                    }
                    Group::Properties => {
                        self.layout.hidden[1] = false;
                        self.layout.info = name == "信息";
                    }
                    Group::Layers => {}
                }
            }
            x += 44.0;
        }
        let free = cell(
            x,
            y,
            r.right() - x - if group == Group::Layers { 51.0 } else { 27.0 },
            HEADER,
        );
        let grip = ui
            .interact(free, ui.make_persistent_id("free"), Sense::click_and_drag())
            .on_hover_cursor(CursorIcon::Grab);
        if grip.double_clicked() {
            self.toggle(group, open);
        }
        if grip.drag_started()
            && !desk.shell.options.overlay
            && let Some(at) = grip.interact_pointer_pos()
        {
            let screen = ui.ctx().screen_rect();
            let size = vec2(
                r.width().clamp(245., 565.),
                (screen.height() - 165.).clamp(230., 720.),
            );
            desk.shell.options.overlay = true;
            desk.shell.options.dock_size = size.into();
            desk.shell.options.dock = Some(crate::shell::anchor(
                at - vec2(size.x / 2., 16.),
                screen,
                size,
            ));
        }
        let resp = c.icon(
            ui,
            cell(r.right() - 27.0, y, 24.0, HEADER),
            "面板菜单",
            Icon::Menu,
            14.0,
            false,
        );
        popup(ui, "menu", &resp, |ui| {
            if group == Group::Layers {
                self.layers.menu(ui, desk);
                ui.separator();
            } else {
                if group == Group::Color && command(ui, "精确调色    F6", true) {
                    self.toggle_color_editor();
                }
                if command(ui, if open { "折叠此组" } else { "展开此组" }, true) {
                    self.toggle(group, open);
                }
            }
            if command(
                ui,
                if self.layout.solo {
                    "恢复面板分组"
                } else {
                    "仅显示下方面板"
                },
                true,
            ) {
                self.layout.solo = !self.layout.solo;
            }
            if command(
                ui,
                if desk.shell.options.overlay {
                    "停靠面板"
                } else {
                    "浮动面板"
                },
                true,
            ) {
                desk.shell.options.overlay = !desk.shell.options.overlay;
            }
            if command(ui, "还原右栏布局", true) {
                desk.shell.options.overlay = false;
                self.reset_layout();
            }
        });
    }

    fn divider(
        &mut self,
        ui: &Ui,
        rect: Rect,
        track: usize,
        value: f32,
        (min, max): (f32, f32),
        c: Chrome,
    ) {
        let vertical = track == 0;
        let hit = ui
            .interact(
                rect,
                ui.make_persistent_id(("resize", track)),
                Sense::click_and_drag(),
            )
            .on_hover_cursor(if vertical {
                CursorIcon::ResizeHorizontal
            } else {
                CursorIcon::ResizeVertical
            });
        let position = |p: egui::Pos2| {
            if vertical {
                if self.reversed { p.x } else { -p.x }
            } else {
                p.y
            }
        };
        if hit.drag_started()
            && let Some(origin) = ui.input(|i| i.pointer.press_origin())
        {
            self.resize = Some(Resize {
                track,
                original: self.layout.lengths[track],
                start: value,
                pointer: position(origin),
            });
            hit.request_focus();
        }
        if let Some(drag) = &self.resize
            && drag.track == track
        {
            if ui.input(|i| i.key_pressed(Key::Escape) || !i.focused) {
                self.layout.lengths[track] = drag.original;
                self.resize = None;
            } else {
                if let Some(at) = hit.interact_pointer_pos() {
                    self.layout.lengths[track] = Some(
                        (drag.start + position(at) - drag.pointer)
                            .round()
                            .clamp(min, max),
                    );
                }
                if hit.drag_stopped() || !ui.input(|i| i.pointer.any_down()) {
                    self.resize = None;
                }
            }
        }
        if hit.double_clicked()
            || hit.has_focus()
                && ui.input(|i| i.key_pressed(Key::Home) || i.key_pressed(Key::Enter))
        {
            self.layout.lengths[track] = None;
        } else if hit.has_focus() {
            let step = (if vertical && self.reversed { -1. } else { 1. })
                * ui.input(|i| {
                    let dec = if vertical {
                        Key::ArrowRight
                    } else {
                        Key::ArrowUp
                    };
                    let inc = if vertical {
                        Key::ArrowLeft
                    } else {
                        Key::ArrowDown
                    };
                    (i32::from(i.key_pressed(inc)) - i32::from(i.key_pressed(dec))) as f32
                        * if i.modifiers.shift { 10.0 } else { 1.0 }
                });
            if step != 0.0 {
                self.layout.lengths[track] = Some((value + step).clamp(min, max));
            }
        }
        let hot = hit.dragged() || hit.hovered();
        let p = ui.painter();
        if vertical {
            p.rect_filled(
                cell(rect.left(), rect.top(), 1.0, rect.height()),
                0.0,
                c.edge,
            );
            p.rect_filled(
                cell(rect.left(), rect.center().y - 16.0, 2.0, 32.0),
                1.0,
                c.grip,
            );
            if hot {
                p.rect_filled(
                    cell(rect.left(), rect.top(), 2.0, rect.height()),
                    0.0,
                    c.accent,
                );
            }
        } else {
            p.rect_filled(rect, 0.0, c.grip);
            let mid = rect.center();
            p.line_segment(
                [mid - vec2(12.0, 0.0), mid + vec2(12.0, 0.0)],
                Stroke::new(1.0, C::from_white_alpha(50)),
            );
            if hot {
                p.rect_filled(
                    cell(rect.left(), rect.top() + 1.0, rect.width(), 2.0),
                    0.0,
                    c.accent,
                );
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn standard_window_tracks_match_desktop_reference() {
        let layout = Layout::default();
        assert_eq!(layout.width(1660.0, 1580.0).0, 342.0);
        assert_eq!(layout.width(1280.0, 1200.0).0, 298.0);
        let [a, b] = layout.tracks(810.0, Group::Layers);
        assert_eq!([a.height, b.height], [174.0, 243.0]);
        assert_eq!(810.0 - a.height - b.height - SPLIT * 2.0, 383.0);
    }

    #[test]
    fn short_windows_keep_tabs_and_prioritize_focus() {
        let layout = Layout::default();
        let [a, b] = layout.tracks(440.0, Group::Properties);
        assert!(!a.open && b.open);
        let [a, b] = layout.tracks(350.0, Group::Layers);
        assert!(!a.open && !b.open);
    }
}
