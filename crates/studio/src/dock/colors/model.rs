//! Color calculations use unrounded coordinates until the selected color
//! enters the studio's RGB toolbar. An achromatic sample retains its hue.
use super::{Rgb, hsv, rgb};
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub(super) enum Page {
    #[default]
    Wheel,
    Square,
    Book,
    Between,
    Near,
    History,
    Mix,
}
impl Page {
    pub const ALL: [Self; 7] = [
        Self::Wheel,
        Self::Square,
        Self::Book,
        Self::Between,
        Self::Near,
        Self::History,
        Self::Mix,
    ];
    pub fn code(id: u16) -> Option<Self> {
        Self::ALL.get(usize::from(id.checked_sub(373)?)).copied()
    }
    pub fn name(self) -> &'static str {
        match self {
            Self::Wheel => "色环",
            Self::Square => "方形",
            Self::Book => "色板",
            Self::Between => "中间色",
            Self::Near => "近似色",
            Self::History => "历史色",
            Self::Mix => "混色",
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub(super) enum Model {
    #[default]
    Hsv,
    Hls,
}
impl Model {
    pub fn label(self) -> &'static str {
        if self == Self::Hsv { "HSV" } else { "HLS" }
    }
    pub fn read(self, c: Rgb, prev: [f32; 3]) -> [f32; 3] {
        let [h, s, v] = hsv(c, prev);
        if self == Self::Hsv {
            return [h, s, v];
        }
        let light = v * (1. - s * 0.5);
        let width = light.min(1. - light);
        let sat = if width <= 0. {
            prev[1]
        } else {
            ((v - light) / width).clamp(0., 1.)
        };
        [h, sat, light]
    }
    pub fn color(self, [h, s, v]: [f32; 3]) -> Rgb {
        if self == Self::Hsv {
            return rgb([h, s, v]);
        }
        let value = v + s * v.min(1. - v);
        let saturation = if value > 0. {
            2. * (1. - v / value)
        } else {
            0.
        };
        rgb([h, saturation, value])
    }
}

pub(super) fn cmyk(c: Rgb) -> [f32; 4] {
    let v = f32::from(*c.iter().max().unwrap());
    if v == 0. {
        return [0., 0., 0., 1.];
    }
    let [a, b, c] = c.map(|n| 1. - f32::from(n) / v);
    [a, b, c, 1. - v / 255.]
}
pub(super) fn process([c, m, y, k]: [f32; 4]) -> Rgb {
    [c, m, y].map(|v| ((1. - v) * (1. - k) * 255.).round() as u8)
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub(super) enum Space {
    #[default]
    Rgb,
    Linear,
    Lab,
}
fn linear(c: Rgb) -> [f32; 3] {
    c.map(|n| {
        let v = f32::from(n) / 255.;
        if v <= 0.04045 {
            v / 12.92
        } else {
            ((v + 0.055) / 1.055).powf(2.4)
        }
    })
}
fn display(ch: [f32; 3]) -> Rgb {
    ch.map(|n| {
        let v = if n <= 0.0031308 {
            12.92 * n
        } else {
            1.055 * n.powf(1. / 2.4) - 0.055
        };
        (255. * v).round() as u8
    })
}
impl Space {
    pub fn label(self) -> &'static str {
        match self {
            Self::Rgb => "sRGB",
            Self::Linear => "线性 RGB",
            Self::Lab => "感知 OKLab",
        }
    }
    fn forward(self, c: Rgb) -> [f32; 3] {
        if self == Self::Rgb {
            return c.map(f32::from);
        }
        let [r, g, b] = linear(c);
        if self == Self::Linear {
            return [r, g, b];
        }
        // Standard D65 OKLab. Evaluate the cube roots only for the four corners.
        let l = (0.41222146 * r + 0.53633255 * g + 0.051445995 * b).cbrt();
        let m = (0.2119035 * r + 0.6806995 * g + 0.10739696 * b).cbrt();
        let s = (0.08830246 * r + 0.28171885 * g + 0.6299787 * b).cbrt();
        [
            0.21045426 * l + 0.7936178 * m - 0.004072047 * s,
            1.9779985 * l - 2.4285922 * m + 0.4505937 * s,
            0.025904037 * l + 0.78277177 * m - 0.80867577 * s,
        ]
    }
    fn back(self, q: [f32; 3]) -> Rgb {
        match self {
            Self::Rgb => q.map(|v| v.round() as u8),
            Self::Linear => display(q),
            Self::Lab => {
                let [l, a, b] = q;
                let x = (l + 0.39633778 * a + 0.21580376 * b).powi(3);
                let y = (l - 0.105561346 * a - 0.06385417 * b).powi(3);
                let z = (l - 0.08948418 * a - 1.2914855 * b).powi(3);
                display([
                    4.0767417 * x - 3.3077116 * y + 0.23096994 * z,
                    -1.268438 * x + 2.6097574 * y - 0.3413194 * z,
                    -0.0041960863 * x - 0.7034186 * y + 1.7076147 * z,
                ])
            }
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(super) enum Axis {
    Hue,
    Sat,
    Value,
    Light,
    Red,
    Green,
    Blue,
}
impl Axis {
    pub const ALL: [Self; 7] = [
        Self::Hue,
        Self::Sat,
        Self::Value,
        Self::Light,
        Self::Red,
        Self::Green,
        Self::Blue,
    ];
    pub fn label(self) -> &'static str {
        match self {
            Self::Hue => "H 色相",
            Self::Sat => "S 饱和度",
            Self::Value => "V 明度",
            Self::Light => "L 亮度",
            Self::Red => "R 红",
            Self::Green => "G 绿",
            Self::Blue => "B 蓝",
        }
    }
}

#[derive(Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub(super) struct Grid {
    pub side: usize,
    pub pixel: usize,
    pub lines: bool,
    pub corners: Option<[Rgb; 4]>,
    pub space: Space,
    pub axes: [Axis; 2],
    pub spread: [u8; 2],
}
impl Default for Grid {
    fn default() -> Self {
        Self {
            side: 9,
            pixel: 0,
            lines: true,
            corners: None,
            space: Space::Rgb,
            axes: [Axis::Sat, Axis::Value],
            spread: [36, 36],
        }
    }
}
impl Grid {
    pub fn count(&self, width: f32) -> usize {
        if self.pixel > 0 {
            ((width / self.pixel as f32) as usize).clamp(2, 48)
        } else {
            self.side.clamp(2, 48)
        }
    }
    pub fn entries(&self, n: usize, middle: bool, base: Rgb, mode: Model) -> Vec<Rgb> {
        let n = n.clamp(2, 48);
        let corners = self
            .corners
            .unwrap_or([base; 4])
            .map(|c| self.space.forward(c));
        let model = if self.axes.contains(&Axis::Light) {
            Model::Hls
        } else if self.axes.contains(&Axis::Value) {
            Model::Hsv
        } else {
            mode
        };
        let [h, s, v] = model.read(base, [0.; 3]);
        let mut colors = Vec::with_capacity(n * n);
        for y in 0..n {
            let t = y as f32 / (n - 1) as f32;
            for x in 0..n {
                let u = x as f32 / (n - 1) as f32;
                let value = if middle {
                    let lerp = |a: f32, b: f32, m: f32| a + (b - a) * m;
                    self.space.back(std::array::from_fn(|i| {
                        let top = lerp(corners[0][i], corners[1][i], u);
                        let bottom = lerp(corners[2][i], corners[3][i], u);
                        lerp(top, bottom, t)
                    }))
                } else {
                    let delta = |axis: Axis| {
                        let mut amount = 0.;
                        if self.axes[0] == axis {
                            amount += (2. * u - 1.) * f32::from(self.spread[0]);
                        }
                        if self.axes[1] == axis {
                            amount += (1. - 2. * t) * f32::from(self.spread[1]);
                        }
                        amount / 100.
                    };
                    let vary = |q: f32, a| (q + delta(a)).clamp(0., 1.);
                    let mut c = model.color([
                        (h + delta(Axis::Hue) * 0.5).rem_euclid(1.),
                        vary(s, Axis::Sat),
                        vary(
                            v,
                            if model == Model::Hls {
                                Axis::Light
                            } else {
                                Axis::Value
                            },
                        ),
                    ]);
                    if model == Model::Hls && self.axes.contains(&Axis::Value) {
                        let [h, s, v] = hsv(c, [h, s, 0.]);
                        c = rgb([h, s, vary(v, Axis::Value)]);
                    }
                    for (n, a) in c.iter_mut().zip([Axis::Red, Axis::Green, Axis::Blue]) {
                        *n = (f32::from(*n) + 255. * delta(a)).round() as u8;
                    }
                    c
                };
                colors.push(value);
            }
        }
        colors
    }
}

#[derive(Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub(super) struct Settings {
    pub page: Page,
    pub model: Model,
    pub grid: Grid,
    pub history: Vec<Rgb>,
    pub mix: super::mixer::Options,
}
impl Settings {
    pub fn validate(mut self) -> Self {
        self.grid.side = self.grid.side.clamp(2, 48);
        self.grid.pixel = if matches!(self.grid.pixel, 7 | 10 | 15) {
            self.grid.pixel
        } else {
            0
        };
        self.grid.spread = self.grid.spread.map(|n| n.min(100));
        self.history.truncate(256);
        let mut seen = std::collections::HashSet::new();
        self.history.retain(|c| seen.insert(*c));
        self.mix.validate();
        self
    }
    pub fn remember(&mut self, c: Rgb) {
        if self.history.first() == Some(&c) {
            return;
        }
        self.history.retain(|v| *v != c);
        self.history.insert(0, c);
        self.history.truncate(256);
    }
}

/// Track both selected colors, including outside changes such as shortcuts.
/// During a drag this only replaces a pending sample; it never grows a log.
#[derive(Default)]
pub(super) struct Recent {
    pub last: Option<[Rgb; 2]>,
    pending: [Option<Rgb>; 2],
    deadline: f64,
    drawing: bool,
}
impl Recent {
    pub fn flush(&mut self, prefs: &mut Settings) {
        for slot in self.pending.iter_mut().rev() {
            if let Some(c) = slot.take() {
                prefs.remember(c);
            }
        }
    }
    pub fn clear(&mut self, prefs: &mut Settings) {
        self.pending = [None; 2];
        prefs.history.clear();
    }
    pub fn track(
        &mut self,
        prefs: &mut Settings,
        c: [Rgb; 2],
        now: f64,
        down: bool,
        drawing: bool,
    ) -> Option<f64> {
        if let Some(old) = self.last.replace(c) {
            for i in 0..2 {
                if c[i] != old[i] {
                    self.pending[i] = Some(c[i]);
                    self.deadline = now + 0.135;
                }
            }
        }
        if drawing && !self.drawing {
            self.flush(prefs);
            prefs.remember(c[0]);
        }
        self.drawing = drawing;
        if !down && self.pending.iter().any(Option::is_some) {
            if now < self.deadline {
                return Some(self.deadline - now);
            }
            self.flush(prefs);
        }
        None
    }
}
