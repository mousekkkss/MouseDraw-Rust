//! Canvas-space input and the authoritative, straight RGBA16 brush renderer.
//!
//! One stroke owns its spacing, input filter and raster scratch buffers.
//! Document ownership and undo transactions remain with the caller.
//!
//! ## 与 0.10.18 画笔手感的对照
//!
//! - 旧版以屏幕像素估算原始速度，新版在落笔时固定文档像素比例。
//!   8 ms 采样、50% 防抖、慢速移动 1 屏幕像素，滤波后前进 0.545 像素。
//!   快速横移时跟随距离上限收紧至 0.21 像素。压力和倾角单独滤波。
//! - 曲线按响应值向上插值。文件导入器须先处理纵坐标方向。笔距跨输入包
//!   保留，最小 0.42 文档像素。触点时间决定喷枪累积，预测不参与落墨。
//! - 固定长度收笔可利用最近两段的局部快照，按整笔进度变化的曲线仍需
//!   重放实际轨迹。压力、角度、颜料、随机流和间距余量随检查点恢复。
//! - 涂抹从当前印章写入前的邻域插值，可读取可见下层。湿笔从落笔前
//!   的不可变像素拾色。合成对照检查 16 位低字节、半透明和图块边界。
//!
//! 历史版本中的连续矢量轮廓、特定设备上的圆笔胶囊扫描、独立第二笔距
//! 与旧笔头的程序生成纹理尚未逐像素对齐。当前普通盖章补最终接触点，
//! 对稀疏散布或超宽笔距保留原间距。合成用例见 src/tests/contracts.rs。
//! 仍需在旧版与新版使用相同实体输入、画布、笔刷及缩放进行离线对比。

#![forbid(unsafe_code)]

mod color;
mod dynamics;
mod head;
mod liquid;
mod motion;
mod path;
mod raster;
mod texture;
#[cfg(test)]
mod tests;

pub use dynamics::{Curve, Dynamics};
pub use path::Stroke;
pub use texture::Texture;
use serde::{Deserialize, Serialize};

/// Unassociated sRGB channels. Display projections must never be written back.
pub type Color = [u16; 4];

/// Rows may end at the next tile boundary. Every returned slice starts at
/// (x, y), contains at least one pixel, and ends no later than the right edge.
/// Coordinates supplied by the renderer are within size(). Missing tiles can
/// return a shared transparent row. A write may detach a copy-on-write page.
pub trait Surface {
    fn size(&self) -> [u32; 2];
    fn row(&self, x: u32, y: u32) -> &[Color];
    fn row_mut(&mut self, x: u32, y: u32) -> &mut [Color];

    /// A selection may have different tile boundaries from the color plane.
    fn mask(&self, _x: u32, _y: u32) -> Option<&[u16]> {
        None
    }

    fn alpha_lock(&self) -> bool {
        false
    }

    /// An editor with a persistent tile snapshot can restore the unpainted
    /// document in constant time. The fallback journals only modified regions.
    fn has_baseline(&self) -> bool {
        false
    }

    /// Optional access to immutable pre-stroke color for wet pigment pickup.
    fn baseline_row(&self, _x: u32, _y: u32) -> Option<&[Color]> {
        None
    }

    /// Visible substrate for smudge pickup only, excluding paper and the
    /// active layer. A missing span is transparent. Never written by ink.
    fn lower_row(&self, _x: u32, _y: u32) -> Option<&[Color]> {
        None
    }

    /// Only called when has_baseline returned true. Invalidate all previously
    /// dirty tiles, including pixels that vanish in the final-length rendering.
    fn reset_to_baseline(&mut self) {
        unreachable!("a snapshot provider must also implement restoration")
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Tool {
    Brush,
    Eraser,
    Smudge,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum TipShape {
    #[default]
    Round,
    Rectangle,
    Diamond,
    Pixel,
}

/// The secondary head modulates the primary coverage. Scale and offsets are
/// expressed as fractions of the instantaneous primary diameter.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct DualTip {
    pub shape: TipShape,
    pub tip: Option<Texture>,
    pub scale: f32,
    pub ratio: f32,
    pub angle: f32,
    pub strength: f32,
    pub hardness: f32,
    pub offset_x: f32,
    pub offset_y: f32,
}

impl Default for DualTip {
    fn default() -> Self {
        Self {
            shape: TipShape::Round,
            tip: None,
            scale: 0.72,
            ratio: 0.65,
            angle: 0.0,
            strength: 1.0,
            hardness: 0.95,
            offset_x: 0.0,
            offset_y: 0.0,
        }
    }
}

/// Document coordinates in pixels, normalized pressure, tilt and azimuth in
/// radians, and a monotonic device timestamp in microseconds. Positive y is down.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct InkPoint {
    pub x: f32,
    pub y: f32,
    pub pressure: f32,
    pub tilt_x: f32,
    pub tilt_y: f32,
    pub azimuth: f32,
    pub time_us: u64,
}

impl InkPoint {
    pub fn new(x: f32, y: f32, pressure: f32, time_us: u64) -> Self {
        Self {
            x,
            y,
            pressure,
            time_us,
            ..Self::default()
        }
    }
}

/// Size is the full diameter in document pixels. Spacing is a fraction of
/// that diameter. Flow affects each impression, opacity limits the stroke.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Brush {
    pub size: f32,
    pub opacity: f32,
    pub flow: f32,
    pub hardness: f32,
    pub spacing: f32,
    pub stabilization: f32,
    pub minimum_size: f32,
    pub pressure_curve: f32,
    pub ratio: f32,
    pub angle: f32,
    pub smudge_strength: f32,
    pub smudge_blur: f32,
    pub sample_lower: bool,
    pub pressure_size: bool,
    pub pressure_opacity: bool,
    pub follow_azimuth: bool,
    pub follow_direction: bool,
    pub shape: TipShape,
    pub tip: Option<Texture>,
    pub texture: Option<Texture>,
    pub dual: Option<DualTip>,
    pub dynamics: Dynamics,
    pub texture_strength: f32,
    pub texture_scale: f32,
    pub texture_angle: f32,
    pub grain: f32,
    pub scatter: f32,
    pub size_jitter: f32,
    pub angle_jitter: f32,
    pub flow_jitter: f32,
    /// Select the early, single-stream tool format for imported classic ink.
    pub classic_random: bool,
    pub hue_jitter: f32,
    pub saturation_jitter: f32,
    pub value_jitter: f32,
    pub wetness: f32,
    pub color_pickup: f32,
    pub wet_alpha: bool,
    pub dilution: f32,
    pub pigment_load: f32,
    pub drag: f32,
    pub taper_start: f32,
    pub taper_end: f32,
    pub taper_minimum: f32,
    pub speed_limit: f32,
    pub airbrush_hz: f32,
    pub spray_flow: f32,
    pub tilt: bool,
    pub profile_span: f32,
    pub head_depth: f32,
    pub pickup_blur: f32,
    pub taper_ease: f32,
    pub taper_flow: f32,
    /// Captured at pointer-down and included in deterministic replay.
    pub document_per_pixel: f32,
    pub adaptive_stabilization: bool,
}

impl Default for Brush {
    fn default() -> Self {
        Self {
            size: 12.0,
            opacity: 1.0,
            flow: 1.0,
            hardness: 0.94,
            spacing: 0.12,
            stabilization: 0.0,
            minimum_size: 0.12,
            pressure_curve: 1.0,
            ratio: 1.0,
            angle: 0.0,
            smudge_strength: 0.75,
            smudge_blur: 0.0,
            sample_lower: false,
            pressure_size: true,
            pressure_opacity: false,
            follow_azimuth: false,
            follow_direction: false,
            shape: TipShape::Round,
            tip: None,
            texture: None,
            dual: None,
            dynamics: Dynamics::default(),
            texture_strength: 0.0,
            texture_scale: 1.0,
            texture_angle: 0.0,
            grain: 0.0,
            scatter: 0.0,
            size_jitter: 0.0,
            angle_jitter: 0.0,
            flow_jitter: 0.0,
            classic_random: false,
            hue_jitter: 0.0,
            saturation_jitter: 0.0,
            value_jitter: 0.0,
            wetness: 0.0,
            color_pickup: 0.0,
            wet_alpha: false,
            dilution: 0.0,
            pigment_load: 1.0,
            drag: 0.5,
            taper_start: 0.0,
            taper_end: 0.0,
            taper_minimum: 0.0,
            speed_limit: 2.7,
            airbrush_hz: 0.0,
            spray_flow: 1.0,
            tilt: false,
            profile_span: 0.0,
            head_depth: 0.0,
            pickup_blur: 0.2,
            taper_ease: 1.0,
            taper_flow: 1.0,
            document_per_pixel: 1.0,
            adaptive_stabilization: true,
        }
    }
}

fn finite(value: f32, fallback: f32) -> f32 {
    if value.is_finite() { value } else { fallback }
}

impl Brush {
    pub fn normalized(mut self) -> Self {
        self.size = finite(self.size, 12.0).clamp(0.0625, 4096.0);
        self.opacity = finite(self.opacity, 1.0).clamp(0.0, 1.0);
        self.flow = finite(self.flow, 1.0).clamp(0.0, 1.0);
        self.hardness = finite(self.hardness, 1.0).clamp(0.0, 1.0);
        self.spacing = finite(self.spacing, 0.12).clamp(0.005, 5.0);
        self.stabilization = finite(self.stabilization, 0.0).clamp(0.0, 1.0);
        self.minimum_size = finite(self.minimum_size, 0.12).clamp(0.0, 1.0);
        self.pressure_curve = finite(self.pressure_curve, 1.0).clamp(0.05, 20.0);
        self.ratio = finite(self.ratio, 1.0).clamp(0.01, 1.0);
        self.angle = finite(self.angle, 0.0).rem_euclid(std::f32::consts::TAU);
        self.smudge_strength = finite(self.smudge_strength, 0.75).clamp(0.0, 1.0);
        self.smudge_blur = fraction(self.smudge_blur);
        self.dynamics.normalize();
        self.pressure_size |= !self.dynamics.size.0.is_empty();
        self.pressure_opacity |= !self.dynamics.flow.0.is_empty();
        self.texture_strength = fraction(self.texture_strength);
        self.texture_scale = finite(self.texture_scale, 1.0).clamp(1.0 / 512.0, 256.0);
        self.texture_angle = finite(self.texture_angle, 0.0).rem_euclid(std::f32::consts::TAU);
        self.grain = fraction(self.grain);
        self.scatter = finite(self.scatter, 0.0).clamp(0.0, 4.0);
        self.size_jitter = fraction(self.size_jitter);
        self.angle_jitter = finite(self.angle_jitter, 0.0).clamp(0.0, std::f32::consts::PI);
        self.flow_jitter = fraction(self.flow_jitter);
        self.hue_jitter = finite(self.hue_jitter, 0.0).clamp(0.0, std::f32::consts::PI);
        self.saturation_jitter = fraction(self.saturation_jitter);
        self.value_jitter = fraction(self.value_jitter);
        self.wetness = fraction(self.wetness);
        self.color_pickup = fraction(self.color_pickup);
        self.dilution = fraction(self.dilution);
        self.pigment_load = finite(self.pigment_load, 1.0).clamp(0.0, 1.0);
        self.drag = fraction(self.drag);
        self.taper_start = finite(self.taper_start, 0.0).clamp(0.0, 65536.0);
        self.taper_end = finite(self.taper_end, 0.0).clamp(0.0, 65536.0);
        self.taper_minimum = fraction(self.taper_minimum);
        self.speed_limit = finite(self.speed_limit, 2.7).clamp(0.001, 256.0);
        self.airbrush_hz = finite(self.airbrush_hz, 0.0).clamp(0.0, 240.0);
        self.spray_flow = fraction(self.spray_flow);
        self.profile_span = finite(self.profile_span, 0.0).clamp(0.0, 24.0);
        self.head_depth = fraction(self.head_depth);
        self.pickup_blur = fraction(self.pickup_blur);
        self.taper_ease = finite(self.taper_ease, 1.0).clamp(0.05, 20.0);
        self.taper_flow = fraction(self.taper_flow);
        self.document_per_pixel = finite(self.document_per_pixel, 1.0).clamp(0.0001, 65536.0);
        if let Some(dual) = self.dual.as_mut() {
            dual.scale = finite(dual.scale, 1.0).clamp(0.01, 8.0);
            dual.ratio = finite(dual.ratio, 1.0).clamp(0.01, 1.0);
            dual.angle = finite(dual.angle, 0.0).rem_euclid(std::f32::consts::TAU);
            dual.strength = fraction(dual.strength);
            dual.hardness = fraction(dual.hardness);
            dual.offset_x = finite(dual.offset_x, 0.0).clamp(-4.0, 4.0);
            dual.offset_y = finite(dual.offset_y, 0.0).clamp(-4.0, 4.0);
        }
        self
    }
}

fn fraction(value: f32) -> f32 {
    finite(value, 0.0).clamp(0.0, 1.0)
}

/// One real, unpredicted impression. Angle is clockwise in radians. Opacity
/// includes flow and pressure, while color retains its original alpha.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Dab {
    pub x: f32,
    pub y: f32,
    pub radius: f32,
    pub ratio: f32,
    pub angle: f32,
    pub opacity: f32,
    pub hardness: f32,
    pub color: Color,
}
