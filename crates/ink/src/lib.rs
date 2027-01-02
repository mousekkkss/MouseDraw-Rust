//! Canvas-space input and the authoritative, straight RGBA16 brush renderer.
//!
//! One stroke owns its spacing, input filter and raster scratch buffers.
//! Document ownership and undo transactions remain with the caller.
//!
//! ## 与 0.10.19 画笔手感的对照
//!
//! - 旧版以屏幕像素估算原始速度，新版在落笔时固定文档像素比例。
//!   8 ms 采样、50% 防抖、慢速移动 1 屏幕像素，滤波后前进 0.545 像素。
//!   快速横移时跟随距离上限收紧至 0.21 像素。压力和倾角单独滤波。
//! - 曲线按响应值向上插值。文件导入器须先处理纵坐标方向。笔距跨输入包
//!   保留，最小 0.42 文档像素。触点时间决定喷枪累积，预测不参与落墨。
//! - 固定长度收笔可利用最近两段的局部快照，按整笔进度变化的曲线仍需
//!   重放实际轨迹。压力、角度、颜料、随机流和间距余量随检查点恢复。
//! - 基础柔圆涂抹按真实输入段合并覆盖，每个搬运步只取一次颜色。其余
//!   涂抹按印章从写入前的邻域插值，可读取可见下层。湿笔从落笔前
//!   的不可变像素拾色。合成对照检查 16 位低字节、半透明和图块边界。
//!
//! 硬圆笔按相邻变径圆盘的解析包络逐行绘制。旧版设备特有的抗锯齿、
//! 独立第二笔距与旧笔头的程序生成纹理尚未逐像素对齐。按间距盖章的
//! 画笔和橡皮在收到真实抬笔事件时沿用余量，避免在末端重复叠色。
//! 仍需在旧版与新版使用相同实体输入、画布、笔刷及缩放进行离线对比。

#![forbid(unsafe_code)]

pub mod blend;
pub use blend::{PaintMode,Pigment};
mod color;
mod closed;
mod contour;
mod controls;
mod deposition;
pub use deposition::Deposition;
mod wet;
pub use wet::WetEdges;
mod dual;
mod dynamics;
mod head;
mod liquid;
mod motion;
mod paper;
pub use paper::{PaperBlend, PaperKind, PaperMapping, PaperMotion, PaperRecipe, PaperSurface};
mod allocation;
pub use allocation::StrokeMemory;
mod path;
mod program;
mod raster;
pub use raster::{CoatBlock, MultiplyMask};
mod ribbon;
pub use ribbon::Ribbon;
mod pull;
mod sampling;
mod sequence;
mod symmetry;
#[cfg(test)]
mod tests;
mod texture;

pub use controls::{Controls, Driver, InputSource};
pub use dual::DualStroke;
pub use dynamics::{Curve, Dynamics};
pub use liquid::PreviewLiquid;
pub use path::{PreviewSampler, Stroke};
pub use program::{Bristles, BundleShape, Program};
pub use pull::Pickup;
pub use sampling::{Contact,Paper,Sampling};
pub use sequence::{SequenceMode, TipSequence};
use serde::{Deserialize, Serialize};
pub use symmetry::Symmetry;
pub use texture::Texture;

/// Unassociated sRGB channels. Display projections must never be written back.
pub type Color = [u16; 4];

/// Caller-owned space for a decoded tile row. Borrowed surfaces need not use it.
pub type Scanline = [Color; 128];
pub(crate) const EMPTY_SCAN: Scanline = [[0; 4]; 128];

/// A synchronous, borrowed diagnostic. Stream a first impression's projected
/// rows, if still recoverable, and return its shared recipe cost once.
#[cfg(feature = "heap-trace")]
#[doc(hidden)]
pub type MaskProbe<'a> = dyn Fn([u32; 2], &mut dyn FnMut(&[u16; 128])) -> Option<usize> + 'a;

/// Rows may end at the next tile boundary. Every returned slice starts at
/// (x, y), contains at least one pixel, and ends no later than the right edge.
/// Coordinates supplied by the renderer are within size(). Missing tiles can
/// return a shared transparent row. A write may detach a copy-on-write page.
pub trait Surface {
    fn size(&self) -> [u32; 2];
    fn row(&self, x: u32, y: u32) -> &[Color];
    fn row_mut(&mut self, x: u32, y: u32) -> &mut [Color];

    /// The final group has made its last visit to this scanline. All
    /// its earlier rows have been consumed, and no prefix is pending.
    #[inline]
    fn finish_scanline(&mut self, _y: u32) {}

    /// The first row past the final ordered pass. No later write will
    /// touch the last band, even when the pass ended inside it.
    #[inline]
    fn finish_terminal_band(&mut self, _bottom: u32) {}

    /// Optional recovery path. A final, disjoint span over the exact
    /// original image can be represented by one full-precision weight per
    /// pixel. False leaves the normal RGBA write intact.
    #[inline]
    fn recover_multiply(&self) -> bool { false }

    /// Test address availability without retaining or touching any pages.
    /// Checked only at a wide Multiply or fixed-paper packet boundary.
    #[doc(hidden)]
    fn tight_multiply(&self, bytes: usize) -> bool {
        #[cfg(any(target_os = "linux", target_os = "android"))]
        { memmap2::MmapMut::map_anon(bytes).is_err() }
        #[cfg(not(any(target_os = "linux", target_os = "android")))]
        { let _ = bytes; false }
    }

    /// For this last group only. The owner must verify its previous
    /// full tile against the exact projection before releasing any words.
    #[doc(hidden)]
    fn terminal_multiply_mask(&mut self, _mask: MultiplyMask) {}

    /// Accept complete, immutable 128 by 128 display tiles backed by the
    /// current RGB stroke's original 32 by 32 pigment blocks. Only for a
    /// single writer with a recoverable transaction and a fixed baseline.
    fn share_coats(&self) -> bool { false }
    /// The replacement is now required. The worker will not read the
    /// old display again before republishing this entire tile.
    fn retire_coat(&mut self, _tile: [u32; 2]) {}
    fn publish_coat(&mut self, _tile: [u32; 2], _blocks: [Option<CoatBlock>; 16]) -> bool { false }
    /// A single published stamp is now final. The writer still owns
    /// its registers. A surface can call CoatBlock::hold_opening on
    /// the current display before resolving it into ordinary pixels.
    /// Ignoring this hint keeps the exact delayed display available.
    fn finish_opening(&mut self) {}

    /// The final ordered pass will replace this entire span with the
    /// projection of all its pigment, including untouched prefix pixels.
    /// A tiled owner may supply the pre-stroke colors in the destination.
    /// It must retain and fill gaps up to each finish_scanline/band fence.
    fn project_coat(&mut self, _x: u32, _y: u32, _n: usize) -> Option<&mut [Color]> { None }

    #[inline]
    fn write_multiply(&mut self, _x: u32, _y: u32, _rgb: [u16; 3], _weights: &[u16]) -> bool { false }

    /// Length common to the immutable and visible rows. A tiled writer
    /// can answer from geometry alone, before expanding any encoded color.
    #[inline]
    fn coated_span(&self, _x: u32, _y: u32) -> Option<usize> { None }

    /// Optional live update. The coverage at each touched pixel replaces
    /// the prior union from this same contact. Never fill across a hole.
    /// Return true for either an exact update or a proven no-op.
    #[inline]
    fn update_multiply(&mut self, _x: u32, _y: u32, _rgb: [u16; 3],
                       _weights: &[u16], _touched: &[bool]) -> bool { false }

    #[cfg(feature = "heap-trace")]
    #[doc(hidden)]
    fn trace_terminal_multiply(&mut self, x: u32, y: u32, rgb: [u16; 3],
                               weights: &[u16], touched: &[bool], _probe: &MaskProbe<'_>) -> bool {
        self.update_multiply(x, y, rgb, weights, touched)
    }

    /// Commit a non-empty portion of the next row. A surface can use a
    /// lossless representation without lending a full mutable pixel page.
    #[inline]
    fn write_span(&mut self, x: u32, y: u32, src: &[Color]) -> usize {
        let dst = self.row_mut(x, y);
        let len = dst.len().min(src.len());
        dst[..len].copy_from_slice(&src[..len]);
        len
    }

    /// Optional direct path for an unmasked normal packet over completely
    /// blank paper. Return the consumed prefix length (zero for fallback).
    /// The visible alpha is mul(coverage, cap), with transparent black
    /// where it is zero. The original density remains owned by the stroke.
    #[inline]
    fn write_blank_coverage(&mut self, _x: u32, _y: u32, _ink: Color,
                            _cap: u16, _coverage: &[u16]) -> usize { 0 }

    /// Read a span without requiring a permanent expansion of compressed
    /// pixels. The default surface still lends its original row, of any length.
    fn scan<'a>(&'a self, x: u32, y: u32, _scratch: &'a mut Scanline) -> &'a [Color] {
        self.row(x, y)
    }
    fn scan_baseline<'a>(&'a self, x: u32, y: u32, _scratch: &'a mut Scanline) -> Option<&'a [Color]> {
        self.baseline_row(x, y)
    }
    fn pixel(&self, x: u32, y: u32) -> Color {
        self.row(x, y)[0]
    }
    fn baseline_pixel(&self, x: u32, y: u32) -> Option<Color> {
        self.baseline_row(x, y).map(|s| s[0])
    }

    /// A selection may have different tile boundaries from the color plane.
    fn mask(&self, _x: u32, _y: u32) -> Option<&[u16]> {
        None
    }

    fn alpha_lock(&self) -> bool {
        false
    }

    /// The fourth component stores A16 layer-mask values. RGB is ignored,
    /// and mask() remains available for the document selection.
    fn mask_paint(&self) -> bool {
        false
    }

    /// An editor with a persistent tile snapshot can restore the unpainted
    /// document in constant time. The fallback journals only modified regions.
    fn has_baseline(&self) -> bool {
        false
    }

    /// Optional access to immutable pre-stroke color for pigment pickup
    /// and recompositing a fixed-color pen from its accumulated coverage.
    fn baseline_row(&self, _x: u32, _y: u32) -> Option<&[Color]> {
        None
    }

    /// True only if all in-bounds coordinates, including missing tiles, have
    /// a pre-stroke baseline_row independent of any writes in this packet.
    fn immutable_pickup(&self) -> bool {
        false
    }

    /// Explicit opt-in for folding dry bitmap or paper contacts across
    /// an entire packet. No position in this surface may have a selection.
    /// Other surfaces retain individual deposits by default.
    fn unmasked_layer(&self) -> bool { false }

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
    /// Stored as a compact recipe, resolved on the raster worker at down.
    Procedural { kind: Program, flip_x: bool, flip_y: bool },
}

/// The footprint is all an impression needs. Its source program, flips
/// and custom bristle controls stay on the shared brush for the stroke.
#[repr(u8)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum DabShape {
    #[default]
    Round,
    Rectangle,
    Diamond,
    Pixel,
    Procedural,
}

impl TipShape {
    #[inline]
    pub const fn contact_shape(&self) -> DabShape {
        match self {
            Self::Round => DabShape::Round,
            Self::Rectangle => DabShape::Rectangle,
            Self::Diamond => DabShape::Diamond,
            Self::Pixel => DabShape::Pixel,
            Self::Procedural { .. } => DabShape::Procedural,
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum TaperUnit {
    #[default]
    Pixels,
    Percent,
    Fade,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[repr(u32)]
pub enum DualMode {
    #[default]
    Multiply,
    Minimum,
    Burn,
    Subtract,
    Overlay,
    Hard,
    Screen,
    Mix,
}

impl DualMode {
    pub fn combine(self, primary: f32, secondary: f32) -> f32 {
        let a = fraction(primary);
        let b = fraction(secondary);
        if a == 0.0 || b == 0.0 {
            return 0.0;
        }
        match self {
            Self::Multiply => a * b,
            Self::Minimum => a.min(b),
            Self::Burn => (a + b - 1.0).max(0.0),
            Self::Subtract => (a - b).max(0.0),
            Self::Overlay => a * (1.0 - (1.0 - b).powi(2)),
            Self::Hard => {
                a * if b < 0.5 {
                    2.0 * b * b
                } else {
                    1.0 - 2.0 * (1.0 - b).powi(2)
                }
            }
            Self::Screen => a * b.sqrt(),
            Self::Mix => {
                if a + b >= 1.0 {
                    a
                } else {
                    0.0
                }
            }
        }
    }
}

/// A second brush head. Existing presets use the instantaneous primary
/// diameter and origin. An independent stroke has its own spacing and mask.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct DualTip {
    pub mode: DualMode,
    pub shape: TipShape,
    #[serde(serialize_with = "program::serialize_tip")]
    pub tip: Option<Texture>,
    pub scale: f32,
    pub ratio: f32,
    pub angle: f32,
    pub strength: f32,
    pub hardness: f32,
    pub offset_x: f32,
    pub offset_y: f32,
    #[serde(skip_serializing_if = "Option::is_none", serialize_with = "dual::serialize_extension")]
    pub independent: Option<DualStroke>,
}

impl Default for DualTip {
    fn default() -> Self {
        Self {
            mode: DualMode::Multiply,
            shape: TipShape::Round,
            tip: None,
            scale: 0.72,
            ratio: 0.65,
            angle: 0.0,
            strength: 1.0,
            hardness: 0.95,
            offset_x: 0.0,
            offset_y: 0.0,
            independent: None,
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
    pub pressure_low: f32,
    pub pressure_high: f32,
    pub pressure_smoothing: f32,
    pub max_tilt: f32,
    pub speed_damping: f32,
    pub fixed_pressure: Option<f32>,
    pub fixed_tilt_x: Option<f32>,
    pub fixed_tilt_y: Option<f32>,
    pub fixed_angle: Option<f32>,
    pub ratio: f32,
    pub angle: f32,
    pub smudge_strength: f32,
    pub smudge_blur: f32,
    pub sample_lower: bool,
    pub pressure_size: bool,
    pub pressure_opacity: bool,
    pub follow_azimuth: bool,
    pub follow_direction: bool,
    pub follow_initial: bool,
    /// Signed amount of tangent rotation. Zero defers to follow_direction.
    pub rotation: f32,
    pub tilt_offset: f32,
    pub projection: bool,
    pub controls: Controls,
    pub fade_steps: u32,
    pub shape: TipShape,
    #[serde(serialize_with = "program::serialize_tip")]
    pub tip: Option<Texture>,
    #[serde(serialize_with = "program::serialize_tip")]
    pub texture: Option<Texture>,
    pub dual: Option<DualTip>,
    pub sequence: Option<TipSequence>,
    pub dynamics: Dynamics,
    pub texture_strength: f32,
    pub texture_scale: f32,
    pub texture_angle: f32,
    pub grain: f32,
    pub scatter: f32,
    pub count: u32,
    /// False scatters along the normal to the instantaneous trajectory.
    pub scatter_both: bool,
    pub size_jitter: f32,
    pub angle_jitter: f32,
    pub flow_jitter: f32,
    /// Select the early, single-stream tool format for imported classic ink.
    pub classic_random: bool,
    /// Segment interpolation and sensor timing, independent of jitter.
    #[serde(default)]
    pub sampling: Sampling,
    /// Choose exact 16-bit mark response at pen-down. Stored native presets
    /// lacking this setting retain their original rasterizer.
    pub contact: Contact,
    /// Use flow as a per-pixel maximum for the whole stroke.
    pub flat_deposit: bool,
    /// Paper pigment limit, independent of the sampled head's alpha.
    pub paper: Option<Paper>,
    pub hue_jitter: f32,
    pub saturation_jitter: f32,
    pub value_jitter: f32,
    pub color_per_tip: bool,
    /// Captured at pointer-down to keep cross-device replay independent of
    /// subsequent changes to the secondary color swatch.
    pub background: [u16; 3],
    pub background_mix: f32,
    pub temperature: f32,
    pub purity: f32,
    pub hue_shift: f32,
    pub start_hue_jitter: f32,
    pub start_saturation_jitter: f32,
    pub start_value_jitter: f32,
    pub start_angle_jitter: f32,
    pub dryout: f32,
    pub bleed_spread: f32,
    pub bleed_glaze: f32,
    pub wetness: f32,
    pub color_pickup: f32,
    pub wet_alpha: bool,
    pub dilution: f32,
    pub pigment_load: f32,
    pub drag: f32,
    pub taper_start: f32,
    pub taper_end: f32,
    pub taper_minimum: f32,
    pub taper_unit: TaperUnit,
    pub keep_point: bool,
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
    pub paint_mode: PaintMode,
    /// Document-space symmetry captured at pointer-down. UI layouts and
    /// view mirroring never change this transform during a stroke.
    #[serde(default)]
    pub symmetry: Symmetry,
    /// Optional axis intersection in document coordinates. A missing value
    /// keeps the original convention of centering the arms on the canvas.
    #[serde(default)]
    pub symmetry_center: Option<[f32;2]>,
    /// Clockwise rotation of the reflection axes, in radians.
    #[serde(default)]
    pub symmetry_angle:f32,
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
            pressure_low: 0.0,
            pressure_high: 1.0,
            pressure_smoothing: 0.0,
            max_tilt: 70.0_f32.to_radians(),
            speed_damping: 0.68,
            fixed_pressure: None,
            fixed_tilt_x: None,
            fixed_tilt_y: None,
            fixed_angle: None,
            ratio: 1.0,
            angle: 0.0,
            smudge_strength: 0.75,
            smudge_blur: 0.0,
            sample_lower: false,
            pressure_size: true,
            pressure_opacity: false,
            follow_azimuth: false,
            follow_direction: false,
            follow_initial: false,
            rotation: 0.0,
            tilt_offset: 0.0,
            projection: false,
            controls: Controls::default(),
            fade_steps: 120,
            shape: TipShape::Round,
            tip: None,
            texture: None,
            dual: None,
            sequence: None,
            dynamics: Dynamics::default(),
            texture_strength: 0.0,
            texture_scale: 1.0,
            texture_angle: 0.0,
            grain: 0.0,
            scatter: 0.0,
            count: 1,
            scatter_both: true,
            size_jitter: 0.0,
            angle_jitter: 0.0,
            flow_jitter: 0.0,
            classic_random: false,
            sampling: Sampling::Native,
            contact: Contact::Standard,
            flat_deposit: false,
            paper: None,
            hue_jitter: 0.0,
            saturation_jitter: 0.0,
            value_jitter: 0.0,
            color_per_tip: true,
            background: [u16::MAX; 3],
            background_mix: 0.0,
            temperature: 0.0,
            purity: 0.0,
            hue_shift: 0.0,
            start_hue_jitter: 0.0,
            start_saturation_jitter: 0.0,
            start_value_jitter: 0.0,
            start_angle_jitter: 0.0,
            dryout: 0.0,
            bleed_spread: 0.0,
            bleed_glaze: 0.0,
            wetness: 0.0,
            color_pickup: 0.0,
            wet_alpha: false,
            dilution: 0.0,
            pigment_load: 1.0,
            drag: 0.5,
            taper_start: 0.0,
            taper_end: 0.0,
            taper_minimum: 0.0,
            taper_unit: TaperUnit::Pixels,
            keep_point: false,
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
            paint_mode: PaintMode::default(),
            symmetry: Symmetry::None,
            symmetry_center:None,
            symmetry_angle:0.,
        }
    }
}

fn finite(value: f32, fallback: f32) -> f32 {
    if value.is_finite() { value } else { fallback }
}

impl Brush {
    /// Geometry is drawn on the paint worker. Do not put circular stamps or
    /// a prediction on top during the handoff to the authoritative surface.
    pub fn path_geometry(&self, tool: Tool) -> bool {
        tool != Tool::Smudge && (self.controls.closed_fill || self.has_ribbon())
    }

    /// A dry deposit with a single constant colour. The display can safely
    /// solve the opacity increment against its earlier prefix without reading
    /// layer pixels. Do not use this for a contact whose prefix may be redrawn
    /// at lift, or whose first orientation can change after the next sample.
    pub fn stable_transfer(&self) -> bool {
        (self.dynamic_ceiling() || !self.controls.flow.is_empty())
            && self.controls.deposition.is_none()
            && self.controls.wet_edges.is_none()
            && !self.has_head_profile()
            && !self.controls.closed_fill
            && !self.has_ribbon()
            && !self.needs_length()
            && !self.uses_liquid()
            && self.ink_mode() == PaintMode::default()
            && self.shape == TipShape::Round
            && self.size <= 512.
            && self.ratio == 1.
            && self.count == 1
            && self.tip.is_none()
            && self.sequence.is_none()
            && !self.has_paper_source()
            && self.dual.is_none()
            && self.scatter == 0.
            && self.dynamics.tilt_scatter.0.is_empty()
            && self.grain == 0.
            && !self.tilt
            && !self.projection
            && self.controls.roundness.is_empty()
            && self.background_mix == 0.
            && self.hue_jitter == 0.
            && self.saturation_jitter == 0.
            && self.value_jitter == 0.
            && self.controls.pigment_jitter == [0.; 2]
    }

    /// Hard round strokes are continuous cones of pressure-varying discs.
    /// Keep bitmap dynamics and individual low-flow impressions separate.
    pub fn continuous(&self, tool: Tool) -> bool {
        tool != Tool::Smudge
            && self.controls.deposition.is_none()
            && self.controls.wet_edges.is_none()
            && !self.has_head_profile()
            && !self.controls.closed_fill
            && !self.has_ribbon()
            && self.shape == TipShape::Round
            && self.tip.is_none()
            && !self.has_paper_source()
            && self.sequence.is_none()
            && self.dual.is_none()
            && self.ratio == 1.0
            && self.hardness >= 0.995
            && self.flow == 1.0
            && self.pigment_load == 1.0
            && !self.pressure_opacity
            && self.taper_flow == 1.0
            && self.flow_jitter == 0.0
            && self.head_depth == 0.0
            && self.size_jitter == 0.0
            && self.scatter == 0.0
            && self.grain == 0.0
            && self.count == 1
            && !self.projection
            && self.background_mix == 0.0
            && self.controls.spacing.is_empty()
            && self.controls.roundness.is_empty()
            && self.controls.flow.is_empty()
            && self.controls.opacity.is_empty()
            && !self.controls.size.iter().any(|d| d.jitter > 0.)
            && self.temperature == 0.0
            && self.purity == 0.0
            && self.hue_shift == 0.0
            && self.start_hue_jitter == 0.0
            && self.start_saturation_jitter == 0.0
            && self.start_value_jitter == 0.0
            && self.dryout == 0.0
            && self.bleed_spread == 0.0
            && self.bleed_glaze == 0.0
            && !self.tilt
            && self.hue_jitter == 0.0
            && self.saturation_jitter == 0.0
            && self.value_jitter == 0.0
            && self.controls.pigment_jitter == [0.; 2]
            && self.airbrush_hz == 0.0
            && self.spacing <= 0.26
            && !self.uses_liquid()
            && self.dynamics.flow.0.is_empty()
            && self.dynamics.tilt_flow.0.is_empty()
            && self.dynamics.velocity_flow.0.is_empty()
            && self.dynamics.stroke_flow.0.is_empty()
            && (!self.classic() || self.dynamics.stroke_size.0.is_empty())
            && self.dynamics.tilt_scatter.0.is_empty()
            && !(self.controls.painter_stamps && self.painter_stamp_drivers())
    }

    /// A parameter snapshot safe for preferences. It keeps the selected
    /// dynamics, including sequence mode, but never embeds local image data.
    pub fn style_only(&self) -> Self {
        let mut style = self.clone();
        style.tip = None;
        style.texture = None;
        if let Some(dual) = &mut style.dual {
            dual.tip = None;
        }
        if let Some(sequence) = &mut style.sequence {
            sequence.tips.clear();
        }
        style
    }

    /// Apply only the source's shared image planes to this parameter set.
    pub fn with_resources_from(mut self, source: &Brush) -> Self {
        self.tip = source.tip.clone();
        self.texture = source.texture.clone();
        if let Some(dual) = &mut self.dual {
            dual.tip = source.dual.as_ref().and_then(|d| d.tip.clone());
        }
        if let Some(sequence) = &mut self.sequence {
            sequence.tips = source
                .sequence
                .as_ref()
                .map(|s| s.tips.iter().take(24).cloned().collect())
                .unwrap_or_default();
        }
        self
    }

    pub fn tip_at(&self, index: usize) -> Option<&Texture> {
        self.sequence
            .as_ref()
            .and_then(|s| s.tips.get(index))
            .or(self.tip.as_ref())
    }

    /// Procedural studio tools. No private preset data is embedded. A local
    /// user-selected preset, when available, takes priority over these.
    pub fn studio_default(tool: Tool) -> Self {
        let (size, hardness, minimum_size, spacing, stabilization) = match tool {
            Tool::Brush => (14.0, 1.0, 0.06, 0.085, 0.32),
            Tool::Eraser => (52.0, 0.95, 0.18, 0.085, 0.32),
            Tool::Smudge => (68.0, 0.6, 0.2, 0.012, 0.0),
        };
        Self {
            size,
            hardness,
            minimum_size,
            spacing,
            stabilization,
            smudge_strength: 0.55,
            sampling: Sampling::Legacy,
            contact: Contact::Legacy,
            ..Self::default()
        }
    }

    pub fn normalized(mut self) -> Self {
        self.symmetry = self.symmetry.normalized();
        self.symmetry_center=self.symmetry_center.filter(|p|p.iter().all(|n|n.is_finite()))
            .map(|p|p.map(|n|n.clamp(0.,65536.)));
        self.symmetry_angle=finite(self.symmetry_angle,0.)%std::f32::consts::TAU;
        self.size = finite(self.size, 12.0).clamp(0.0625, 4096.0);
        self.opacity = finite(self.opacity, 1.0).clamp(0.0, 1.0);
        self.flow = finite(self.flow, 1.0).clamp(0.0, 1.0);
        self.hardness = finite(self.hardness, 1.0).clamp(0.0, 1.0);
        self.spacing = finite(self.spacing, 0.12).clamp(0.005, 5.0);
        self.stabilization = finite(self.stabilization, 0.0).clamp(0.0, 1.0);
        self.minimum_size = finite(self.minimum_size, 0.12).clamp(0.0, 1.0);
        self.pressure_curve = finite(self.pressure_curve, 1.0).clamp(0.05, 20.0);
        self.pressure_low = finite(self.pressure_low, 0.0).clamp(0.0, 0.98);
        // The full-pressure threshold has a 2% absolute floor. A calibrated
        // pen can use a 1% window above a non-zero starting threshold.
        self.pressure_high = finite(self.pressure_high, 1.0)
            .clamp((self.pressure_low + 0.01).max(0.02), 1.0);
        self.pressure_smoothing = fraction(self.pressure_smoothing).min(0.97);
        self.max_tilt = finite(self.max_tilt, 70.0_f32.to_radians())
            .clamp(10.0_f32.to_radians(), std::f32::consts::FRAC_PI_2);
        self.speed_damping = finite(self.speed_damping, 0.68).clamp(0.0, 0.995);
        self.fixed_pressure = self.fixed_pressure.filter(|v| v.is_finite()).map(fraction);
        let tilt = |v: f32| v.clamp(-std::f32::consts::FRAC_PI_2, std::f32::consts::FRAC_PI_2);
        self.fixed_tilt_x = self.fixed_tilt_x.filter(|v| v.is_finite()).map(tilt);
        self.fixed_tilt_y = self.fixed_tilt_y.filter(|v| v.is_finite()).map(tilt);
        self.fixed_angle = self
            .fixed_angle
            .filter(|v| v.is_finite())
            .map(|v| v.rem_euclid(std::f32::consts::TAU));
        self.ratio = finite(self.ratio, 1.0).clamp(0.01, 1.0);
        self.angle = finite(self.angle, 0.0).rem_euclid(std::f32::consts::TAU);
        self.smudge_strength = finite(self.smudge_strength, 0.75).clamp(0.0, 1.0);
        self.smudge_blur = fraction(self.smudge_blur);
        self.dynamics.normalize();
        self.controls.normalize();
        self.fade_steps = self.fade_steps.clamp(1, 10000);
        self.rotation = finite(self.rotation, 0.0).clamp(-1.0, 1.0);
        self.tilt_offset = finite(self.tilt_offset, 0.0).clamp(-1.0, 1.0);
        self.count = self.count.clamp(1, 12);
        if let Some(sequence) = &mut self.sequence {
            sequence.tips.truncate(24);
            sequence.repeat = sequence.repeat.clamp(1, 128);
        }
        if !self.has_head_profile() {
            // A temporary prepared brush may be edited or used as the
            // resource source of another style before the next stroke.
            let clear = |shape, tip: &mut Option<Texture>| {
                if let Some(t) = tip {
                    if t.generated && !matches!(shape, TipShape::Procedural { .. }) {
                        *tip = None;
                    } else {
                        t.clear_profile();
                    }
                }
            };
            clear(self.shape, &mut self.tip);
            if let Some(dual) = &mut self.dual { clear(dual.shape, &mut dual.tip); }
            if let Some(sequence) = &mut self.sequence {
                for t in &mut sequence.tips { t.clear_profile(); }
            }
        }
        self.pressure_size |= !self.dynamics.size.0.is_empty();
        self.pressure_opacity |= !self.dynamics.flow.0.is_empty();
        self.texture_strength = fraction(self.texture_strength);
        if let Some(paper)=&mut self.paper {
            paper.depth=fraction(paper.depth);
            paper.stretch=finite(paper.stretch,1.).clamp(0.1,24.);
        }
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
        self.background_mix = fraction(self.background_mix);
        self.temperature = finite(self.temperature, 0.0).clamp(-1.0, 1.0);
        self.purity = finite(self.purity, 0.0).clamp(-1.0, 1.0);
        let pi = std::f32::consts::PI;
        self.hue_shift = finite(self.hue_shift, 0.0).clamp(-pi, pi);
        self.start_hue_jitter = finite(self.start_hue_jitter, 0.0).clamp(0.0, pi);
        self.start_saturation_jitter = fraction(self.start_saturation_jitter);
        self.start_value_jitter = fraction(self.start_value_jitter);
        self.start_angle_jitter = finite(self.start_angle_jitter, 0.0).clamp(0.0, pi);
        self.dryout = fraction(self.dryout);
        self.bleed_spread = fraction(self.bleed_spread);
        self.bleed_glaze = fraction(self.bleed_glaze);
        self.wetness = fraction(self.wetness);
        self.color_pickup = fraction(self.color_pickup);
        self.dilution = fraction(self.dilution);
        self.pigment_load = finite(self.pigment_load, 1.0).clamp(0.0, 1.0);
        self.drag = fraction(self.drag);
        self.taper_start = finite(self.taper_start, 0.0).clamp(0.0, 65536.0);
        self.taper_end = finite(self.taper_end, 0.0).clamp(0.0, 65536.0);
        if self.taper_unit == TaperUnit::Percent {
            self.taper_start = self.taper_start.min(100.0);
            self.taper_end = self.taper_end.min(100.0);
        }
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
            if let Some(other) = &mut dual.independent {
                other.normalize();
            }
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
    /// The two local image axes for this impression. These flags already
    /// include its random rolls, but not the canvas symmetry transform.
    pub mirror: [bool; 2],
    /// The first deposited mark after a lifted return. Do not join its
    /// contour or drag pigment from the preceding mark.
    pub break_before:bool,
    /// Distance along the filtered path before any scatter.
    pub distance: f64,
    /// Per-contact flow including pigment load. Opacity additionally
    /// includes the per-stroke ceiling.
    pub flow: f32,
    /// The independent opacity limit at this impression. When a pixel is
    /// covered repeatedly, multiply accumulated flow by the highest limit.
    /// This is deliberately kept separate from the global brush opacity.
    pub ceiling: f32,
    /// Smudge group transport or an unresolved classic paint sample.
    /// See [Pickup] for the two tool-specific coordinate conventions.
    pub pickup: Option<Pickup>,
    pub dilution: f32,
    pub texture: f32,
    pub depth: f32,
    pub shape: DabShape,
    pub tip_index: usize,
    pub x: f32,
    pub y: f32,
    pub radius: f32,
    pub ratio: f32,
    pub angle: f32,
    pub opacity: f32,
    pub hardness: f32,
    pub color: Color,
}
