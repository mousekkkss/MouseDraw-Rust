//! Offline brush import. No database queries, scripts or URLs from untrusted
//! input are executed. Only `migration::directory` reads from the filesystem.
#![forbid(unsafe_code)]

mod abr;
mod archive;
mod csp;
mod inactive;
mod mask;
pub mod migration;
mod settings;
#[cfg(test)]
mod tests;

use mousedraw_ink::{Brush, Tool};
pub use inactive::InactiveMaterial;
use serde::{Deserialize, Serialize};

const MIB: usize = 1024 * 1024;
const MOBILE: bool = cfg!(target_os = "android");
pub const MAX_FILE_BYTES: usize = if MOBILE { 76 * MIB } else { 160 * MIB };
pub const MAX_PRESETS: usize = 384;

/// Check the subset of a legacy brush that can be carried in an action.
/// This does not read a file or decode any image, including embedded ones.
pub fn parameter_only(raw: &serde_json::Value) -> bool {
    settings::parameter_only(raw)
}

/// Decode only numeric/procedural brush settings. Legacy actions may omit
/// the preset name. Document depth is resolved when starting the stroke.
pub fn legacy_parameters(raw: &serde_json::Value) -> Result<Brush, String> {
    settings::parameters(raw).map_err(|e| e.message().to_owned())
}

/// Per-tool overrides, separate from the brush shape and its dynamics.
#[derive(Debug, Clone, Copy, Serialize, Deserialize)]
pub struct ToolSettings {
    pub size: f32,
    pub opacity: f32,
    pub flow: f32,
}

/// Original controls for an explicit editor action. Some saved desktop
/// tools specify a diameter and opacity only. Loading one of those keeps
/// the edited flow, including zero.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct OriginalTool {
    pub size: f32,
    pub opacity: f32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub flow: Option<f32>,
}

impl OriginalTool {
    pub fn normalized(self) -> Self {
        Self {
            size: if self.size.is_finite() { self.size.clamp(1., 1200.) } else { 20. },
            opacity: if self.opacity.is_finite() { self.opacity.clamp(0., 1.) } else { 1. },
            flow: self.flow.filter(|v| v.is_finite()).map(|v| v.clamp(0.001, 1.)),
        }
    }

    pub fn apply(self, brush: &mut Brush) {
        let original = self.normalized();
        brush.size = original.size;
        brush.opacity = original.opacity;
        if let Some(flow) = original.flow {
            brush.flow = flow;
        }
    }
}

impl From<ToolSettings> for OriginalTool {
    fn from(tool: ToolSettings) -> Self {
        Self { size: tool.size, opacity: tool.opacity, flow: Some(tool.flow) }.normalized()
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Preset {
    pub name: String,
    pub group: Option<String>,
    pub brush: Brush,
    pub warnings: Vec<String>,
    #[serde(default)]
    pub eraser: Option<ToolSettings>,
    #[serde(default)]
    pub smudge: Option<ToolSettings>,
    /// Paint, erase and blend in that order. Kept out of brush dynamics,
    /// tool selection and remote strokes. A fixed tuple bounds old files.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub prbr_tools: Option<Box<[OriginalTool; 3]>>,
    /// A legacy smudge tool can have a different pull distance from the
    /// delay used by a wet paint brush. Native presets formerly shared it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub smudge_drag: Option<f32>,
    /// Authored but explicitly disabled response curves. These are local
    /// editing data and never included in a drawing or network StrokeSpec.
    #[serde(default,skip_serializing_if="Option::is_none")]
    pub inactive_pressure: Option<InactivePressure>,
    /// Original curves disabled by the source's material switch. These
    /// never affect sampling until the user loads an individual curve.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub inactive_material: Option<Box<InactiveMaterial>>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct InactivePressure {
    pub size: mousedraw_ink::Curve,
    pub flow: mousedraw_ink::Curve,
}

impl InactivePressure {
    pub fn normalized(self) -> Self {
        let mut brush=Brush::default();
        brush.dynamics.size=self.size;
        brush.dynamics.flow=self.flow;
        let d=brush.normalized().dynamics;
        Self {size:d.size,flow:d.flow}
    }
}

impl Preset {
    fn new(name: &str, brush: Brush) -> Self {
        Self {
            name: title(name).unwrap_or_else(|| "导入笔刷".to_owned()),
            group: None,
            brush,
            warnings: Vec::new(),
            eraser: None,
            smudge: None,
            prbr_tools: None,
            smudge_drag: None,
            inactive_pressure: None,
            inactive_material: None,
        }
    }

    fn warn(&mut self, warning: &str) {
        if self.warnings.len() < 20 && !self.warnings.iter().any(|s| s == warning) {
            self.warnings.push(warning.to_owned());
        }
    }

    pub fn for_tool(&self, tool: Tool) -> Brush {
        let mut brush = self.brush.clone();
        let settings = match tool {
            Tool::Brush => None,
            Tool::Eraser => self.eraser,
            Tool::Smudge => {
                if let Some(pull) = self.smudge_drag {
                    brush.drag = pull;
                }
                self.smudge
            }
        };
        if let Some(s) = settings {
            brush.size = s.size;
            brush.opacity = s.opacity;
            brush.flow = s.flow;
        }
        brush.normalized()
    }

    /// Preserve the other tool's pull when copying a single edited brush
    /// into a new preset. Old native presets retain their shared control.
    pub fn inherit_drag(&mut self, source: &Preset, tool: Tool) {
        if let Some(pull) = source.smudge_drag {
            if tool == Tool::Smudge {
                self.smudge_drag = Some(self.brush.drag);
                self.brush.drag = source.brush.drag;
            } else {
                self.smudge_drag = Some(pull);
            }
        }
    }
}

fn title(value: &str) -> Option<String> {
    let clean: String = value
        .chars()
        .filter(|&c| {
            !c.is_control() && !matches!(c, '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}')
        })
        .take(96)
        .collect();
    (!clean.trim().is_empty()).then(|| clean.trim().to_owned())
}

#[derive(Debug, Clone, Copy)]
enum Problem {
    Invalid(&'static str),
    Limit(&'static str),
}

impl Problem {
    fn message(self) -> &'static str {
        match self {
            Self::Invalid(s) | Self::Limit(s) => s,
        }
    }
}

impl From<&'static str> for Problem {
    fn from(value: &'static str) -> Self {
        Self::Invalid(value)
    }
}

type Parse<T> = Result<T, Problem>;

/// Counts all work, including failed entries and nested archives. Never reset
/// an import budget for a sub-brush, even if its compression ratio is small.
struct Budget {
    expanded: usize,
    records: usize,
    files: usize,
    pixels: usize,
    metadata: usize,
    candidates: usize,
}

impl Default for Budget {
    fn default() -> Self {
        Self {
            expanded: if MOBILE { 80 * MIB } else { 168 * MIB },
            records: if MOBILE { 112 * MIB } else { 256 * MIB },
            files: 3072,
            pixels: if MOBILE { 24 * MIB } else { 80 * MIB },
            metadata: 262_144,
            candidates: MAX_PRESETS,
        }
    }
}

fn debit(left: &mut usize, n: usize, reason: &'static str) -> Parse<()> {
    *left = left.checked_sub(n).ok_or(Problem::Limit(reason))?;
    Ok(())
}

impl Budget {
    /// Restrict temporary decoding as well as retained textures. A CSP import
    /// may keep the input, database pages and converted RGBA planes alive
    /// together. The task reservation includes the caller's input bytes.
    fn material_file(input: usize, reservation: usize) -> Result<Self, String> {
        if input == 0 || input > 64 * MIB || input > reservation / 4 {
            return Err("素材文件为空或超过本次内存预算".into());
        }
        let usable = reservation.saturating_sub(input * 2);
        let mut limits = Self::default();
        limits.records = limits.records.min(usable / 2);
        limits.expanded = limits.expanded.min(usable);
        limits.pixels = limits.pixels.min(usable / 8);
        Ok(limits)
    }

    fn pixels(&mut self, width: u32, height: u32) -> Parse<usize> {
        if !(1..=4096).contains(&width) || !(1..=4096).contains(&height) {
            return Err("笔尖或纹理边长须在 1 至 4096 像素之间".into());
        }
        let area = width as usize * height as usize;
        debit(&mut self.pixels, area, "笔尖解码后总像素过多，请分批导入")?;
        Ok(area)
    }

    fn candidate(&mut self) -> Parse<()> {
        debit(&mut self.candidates, 1, "一次最多导入 384 支笔刷")
    }
}

#[derive(Default)]
struct Batch {
    accepted: Vec<Preset>,
    rejected: usize,
    first_problem: Option<&'static str>,
}

impl Batch {
    fn add(&mut self, item: Parse<Preset>) -> Parse<()> {
        match item {
            Ok(mut preset) => {
                preset.brush = preset.brush.normalized();
                self.accepted.push(preset);
            }
            Err(Problem::Invalid(reason)) => self.skip(reason),
            Err(limit) => return Err(limit),
        }
        Ok(())
    }

    fn skip(&mut self, reason: &'static str) {
        self.first_problem.get_or_insert(reason);
        self.rejected += 1;
    }

    fn finish(mut self) -> Parse<Vec<Preset>> {
        let first = self
            .accepted
            .first_mut()
            .ok_or(self.first_problem.unwrap_or("没有可用笔刷"))?;
        if let Some(reason) = self.first_problem {
            first.warn(&format!(
                "已跳过 {} 项，首项原因是{}",
                self.rejected, reason
            ));
        }
        Ok(self.accepted)
    }
}

/// Import a local file (or just its extension) without retaining the input.
/// Run this potentially expensive call on a bounded background worker.
pub fn import(name: &str, bytes: &[u8]) -> Result<Vec<Preset>, String> {
    decode(name, bytes, &mut Budget::default()).map_err(|p| p.message().to_owned())
}

/// An explicitly selected, single-plane CSP image. Reuses the bounded plain
/// layer reader without interpreting tool settings or reducing RGB to a mask.
pub fn layer_image(data: &[u8], reservation: usize) -> Result<mousedraw_ink::Texture, String> {
    let mut limits = Budget::material_file(data.len(), reservation)?;
    csp::layer_image(data, &mut limits).map_err(|p| p.message().to_owned())
}

/// Read just the formats supported by the material picker. No external paths
/// are consulted when resolving the textures in a local tool.
pub fn tool_images(name: &str, data: &[u8], reservation: usize) -> Result<Vec<Preset>, String> {
    let ext = name
        .rsplit('.')
        .next()
        .unwrap_or_default()
        .to_ascii_lowercase();
    if !matches!(ext.as_str(), "sut" | "tool" | "sutg") {
        return Err("请选择可读的子工具文件".into());
    }
    let mut limits = Budget::material_file(data.len(), reservation)?;
    decode(name, data, &mut limits).map_err(|p| p.message().to_owned())
}

fn decode(name: &str, bytes: &[u8], budget: &mut Budget) -> Parse<Vec<Preset>> {
    let mut batch = Batch::default();
    if bytes.is_empty() || bytes.len() > MAX_FILE_BYTES {
        return Err("笔刷文件为空或过大，请拆分后导入".into());
    }
    let leaf = name.rsplit(['/', '\\']).next().unwrap_or(name).trim();
    let ext = leaf
        .rsplit('.')
        .next()
        .unwrap_or_default()
        .to_ascii_lowercase();
    let result = match ext.as_str() {
        "prbr" | "przp" => archive::painter(bytes, budget, &mut batch),
        "mdbrush" | "json" => settings::legacy(bytes, ext == "mdbrush", budget, &mut batch),
        "abr" => abr::read(bytes, budget, &mut batch),
        "sut" | "sutg" | "tool" => csp::import(&ext, bytes, budget, &mut batch),
        "png" | "jpg" | "jpeg" | "webp" => {
            let name = leaf.rsplit_once('.').map_or("图像笔尖", |(stem, _)| stem);
            mask::decode(bytes, mask::Use::Head, false, budget).and_then(|tip| {
                let size = tip.width().max(tip.height()) as f32;
                batch.add(Ok(Preset::new(
                    name,
                    Brush {
                        size,
                        tip: Some(tip),
                        ..Default::default()
                    },
                )))
            })
        }
        _ => Err("暂不支持这种笔刷文件".into()),
    };
    result.and_then(|_| batch.finish())
}
