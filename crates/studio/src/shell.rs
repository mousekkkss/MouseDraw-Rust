//! Device preferences, client-side title bar and four editor workspaces.
mod frame;
pub(crate) mod pickup;
mod settings;
mod import;

use crate::desk::Desk;
use egui::{Color32 as C, CursorIcon, Rect, Vec2};
use serde::{Deserialize, Serialize};

#[derive(Default, Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Theme {
    #[default]
    Dark,
    Graphite,
    Light,
}
#[derive(Default, Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Mode {
    #[default]
    Desktop,
    Tablet,
    Float,
    Sketch,
}
impl Mode {
    pub const ALL: [Mode; 4] = [Self::Tablet, Self::Float, Self::Sketch, Self::Desktop];
    pub fn title(self) -> &'static str {
        match self {
            Self::Desktop => "桌面",
            Self::Tablet => "平板",
            Self::Float => "悬浮",
            Self::Sketch => "轻绘",
        }
    }
}
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Options {
    pub symmetry: mousedraw_ink::Symmetry,
    pub theme: Theme,
    pub dark: Theme,
    pub layout: Mode,
    pub scale: f32,
    pub reduced: bool,
    pub footer: bool,
    pub compact: bool,
    /// None follows handedness until the user explicitly moves the thumb rail.
    pub slider_right: Option<bool>,
    pub precise: bool,
    pub brush_outline: Option<bool>,
    pub brush_flash: bool,
    pub sample_all: bool,
    pub sample_side: u32,
    pub tablet_cluster: Option<[f32; 2]>,
    pub overlay: bool,
    pub pinned: bool,
    /// Ordered action shortcuts for the touch menu. Empty uses the defaults.
    pub pad_favorites: Vec<u16>,
    /// Tablet and floating workspace layer-panel width. The sketch rail
    /// has separate visibility, so expanding this never hides that rail.
    pub pad_layer_strip: bool,
    pub floating: Option<[f32; 2]>,
    pub header: Option<[f32; 2]>,
    pub dock: Option<[f32; 2]>,
    pub dock_size: [f32; 2],
    pub bottom: Option<[f32; 2]>,
    pub rail: bool,
    pub tools: bool,
    pub creative: bool,
    pub creative_rows: [u8;6],
    pub creative_anchor:Option<[f32;2]>,
}
impl Default for Options {
    fn default() -> Self {
        Self {
            symmetry: Default::default(),
            theme: Theme::Dark,
            dark: Theme::Dark,
            layout: Mode::Desktop,
            scale: 1.,
            reduced: false,
            footer: true,
            compact: false,
            slider_right: None,
            precise: false,
            brush_outline: None,
            brush_flash: true,
            sample_all: true,
            sample_side: 1,
            tablet_cluster: None,
            overlay: false,
            floating: None,
            header: None,
            dock: None,
            dock_size: [310., 570.],
            bottom: None,
            rail: true,
            tools: true,
            creative:false,
            creative_rows:[0;6],
            creative_anchor:None,
            pinned: false,
            pad_favorites: Vec::new(),
            pad_layer_strip: false,
        }
    }
}
impl Options {
    pub fn validated(mut self) -> Self {
        self.pad_favorites.truncate(64);
        self.scale = self.scale.clamp(0.75, 1.75);
        self.symmetry=self.symmetry.normalized();
        self.creative_anchor=self.creative_anchor.filter(|a|a.iter().all(|v|v.is_finite()))
            .map(|a|a.map(|v|v.clamp(0.,1.)));
        self.dock_size = [
            self.dock_size[0].clamp(230., 620.),
            self.dock_size[1].clamp(185., 1320.),
        ];
        if self.dark == Theme::Light {
            self.dark = Theme::Dark;
        }
        if ![1, 3, 5, 11, 31, 51, 101].contains(&self.sample_side) {
            self.sample_side = 1;
        }
        for pos in [
            &mut self.floating,
            &mut self.header,
            &mut self.dock,
            &mut self.bottom,
            &mut self.tablet_cluster,
        ]
        .into_iter()
        .flatten()
        {
            *pos = pos.map(|v| v.clamp(0., 1.));
        }
        self
    }
}
pub struct Shell {
    import:import::Import,
    pub adjust: crate::ui::adjust::Adjust,
    pub options: Options,
    pub native_scale: f32,
    pub settings: bool,
    pub settings_tab: usize,
    pub custom_window: bool,
    pub maximized: bool,
    pub fullscreen: bool,
    pub cursor: Option<CursorIcon>,
    pub tool_window: bool,
    pub(crate) tray:crate::ui::tray::Trays,
    pub foreground: Option<bool>,
    pub hot: Option<pickup::Target>,
    pub layer_strip: bool,
    pub chooser: bool,
    pub palette: bool,
    pub compact_bar: bool,
    pub active_layout: Mode,
    pub last_selection: Option<mousedraw_canvas::Selection>,
    pub transparent: bool,
    pub action_title: String,
    pub action_dialog: Option<u16>,
}
impl Shell {
    pub fn new(android: bool) -> Self {
        let layout = if android { Mode::Tablet } else { Mode::Desktop };
        Self {
            options: Options {
                layout,
                ..Options::default()
            },
            native_scale: 1.,
            import:Default::default(),
            settings: false,
            settings_tab: 0,
            adjust: Default::default(),
            custom_window: !android,
            maximized: false,
            fullscreen: false,
            cursor: None,
            tool_window: false,
            tray:Default::default(),
            foreground: None,
            hot: None,
            layer_strip: true,
            chooser: false,
            palette: false,
            compact_bar: false,
            active_layout: layout,
            last_selection: None,
            transparent: false,
            action_title: String::new(),
            action_dialog: None,
        }
    }
    pub fn window_width(&self) -> f32 {
        if self.custom_window && !self.fullscreen {
            102.
        } else {
            0.
        }
    }
    pub fn light(&self) -> bool {
        self.options.theme == Theme::Light
    }
    pub fn board(&self) -> C {
        match self.options.theme {
            Theme::Dark if self.active_layout == Mode::Sketch => C::from_rgb(33, 34, 36),
            Theme::Dark => C::from_rgb(25, 25, 27),
            Theme::Graphite => C::from_rgb(42, 43, 46),
            Theme::Light => C::from_rgb(219, 216, 213),
        }
    }
    pub fn panel(&self) -> C {
        match self.options.theme {
            Theme::Dark => C::from_rgb(43, 43, 46),
            Theme::Graphite => C::from_rgb(62, 63, 66),
            Theme::Light => C::from_rgb(252, 251, 250),
        }
    }
    pub fn bar(&self) -> C {
        match self.options.theme {
            Theme::Dark => C::from_rgb(33, 33, 36),
            Theme::Graphite => C::from_rgb(52, 53, 56),
            Theme::Light => C::from_rgb(246, 245, 243),
        }
    }
    pub fn dismiss(&mut self) -> bool {
        if self.tray.close(){return true;}
        if self.settings&&self.import.cancel(){return true;}
        if self.action_dialog.take().is_some()
            || self.adjust.close()
            || self.foreground.take().is_some()
        {
            return true;
        }
        for flag in [
            &mut self.chooser,
            &mut self.palette,
            &mut self.tool_window,
            &mut self.settings,
        ] {
            if std::mem::take(flag) {
                return true;
            }
        }
        false
    }
}

impl Desk {
    pub(crate) fn apply_ui_scale(&mut self) {
        self.ppp = (self.shell.native_scale * self.shell.options.scale).clamp(0.5, 8.);
    }
    pub fn set_theme(&mut self, theme: Theme) {
        if theme != Theme::Light {
            self.shell.options.dark = theme;
        }
        self.shell.options.theme = theme;
        self.configure_ui();
        self.context.request_repaint();
    }
    pub fn toggle_light(&mut self) {
        self.set_theme(if self.shell.light() {
            self.shell.options.dark
        } else {
            Theme::Light
        });
    }
    pub fn choose_layout(&mut self, mode: Mode) {
        if self.shell.options.layout == mode {
            return;
        }
        if self.creative_active()&&!matches!(mode,Mode::Tablet|Mode::Sketch){
            if self.creative_selecting()&&!self.creative_selection_close(true){return}
            self.creative_detach();
        }
        self.shell.tray.close();
        self.shell.options.layout = mode;
        self.shell.chooser = false;
        self.shell.tool_window = false;
        self.shell.palette = false;
        self.panel = mode == Mode::Desktop;
        self.focus = false;
        self.context.request_repaint();
    }
    pub(crate) fn slider_right(&self) -> bool {
        self.shell.options.floating.map(|p| p[0] > 0.5)
            .or(self.shell.options.slider_right).unwrap_or(self.controls.left_handed)
    }
    pub(crate) fn flip_slider_side(&mut self) {
        self.shell.options.slider_right = Some(!self.slider_right());
        self.shell.options.floating = None;
        self.context.request_repaint();
    }
    pub fn reset_panels(&mut self) {
        let opts = &mut self.shell.options;
        opts.floating = None;
        opts.slider_right = None;
        opts.header = None;
        opts.dock = None;
        opts.bottom = None;
        opts.tablet_cluster = None;
        opts.creative_anchor=None;
        opts.dock_size = Options::default().dock_size;
        opts.overlay = false;
        opts.pad_layer_strip = false;
        opts.compact = false;
        opts.rail = true;
        opts.tools = true;
        opts.footer = true;
        self.panel = opts.layout == Mode::Desktop;
        self.shell.layer_strip = true;
        self.dock.reset_layout();
    }
    pub fn configure_ui(&self) {
        use crate::dock::chrome::Chrome;
        let mut style = (*self.context.style()).clone();
        let v = &mut style.visuals;
        *v = if self.shell.light() {
            egui::Visuals::light()
        } else {
            egui::Visuals::dark()
        };
        v.panel_fill = self.shell.panel();
        let c = Chrome::from_visuals(v);
        v.window_fill = c.sheet;
        v.faint_bg_color = c.field;
        v.extreme_bg_color = c.field;
        v.override_text_color = Some(c.text);
        v.selection.bg_fill = c.pink;
        v.selection.stroke = egui::Stroke::new(1.2, c.accent);
        v.widgets.inactive.bg_fill = c.hover;
        v.widgets.inactive.weak_bg_fill = c.sheet;
        v.widgets.hovered.bg_fill = c.selected;
        v.widgets.hovered.weak_bg_fill = c.hover;
        v.widgets.active.bg_fill = c.pink;
        v.widgets.active.weak_bg_fill = c.pink;
        v.widgets.noninteractive.bg_stroke = egui::Stroke::new(1., c.edge);
        v.window_stroke = egui::Stroke::new(1., c.edge);
        v.window_corner_radius = 9.into();
        style.animation_time = if self.shell.options.reduced { 0. } else { 0.14 };
        style.spacing.item_spacing = egui::vec2(6., 6.);
        style.spacing.interact_size = egui::vec2(32., if self.android { 31. } else { 25. });
        style.spacing.button_padding = egui::vec2(8., 4.);
        style.spacing.slider_width = 118.;
        self.context.set_style(style);
    }
}
pub fn position(
    anchor: Option<[f32; 2]>,
    default: egui::Pos2,
    screen: Rect,
    size: Vec2,
) -> egui::Pos2 {
    let span = (screen.size() - size).max(Vec2::ZERO);
    match anchor {
        Some([x, y]) => screen.min + span * egui::vec2(x, y),
        None => default.clamp(screen.min, screen.min + span),
    }
}
pub fn anchor(origin: egui::Pos2, screen: Rect, size: Vec2) -> [f32; 2] {
    let span = (screen.size() - size).max(Vec2::splat(1.));
    ((origin - screen.min) / span)
        .clamp(Vec2::ZERO, Vec2::splat(1.))
        .into()
}
