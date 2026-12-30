//! Common unencrypted SUT, SUTG and documented plain portions of TOOL files.
mod database;
mod material;
#[cfg(test)]
mod tests;

use self::database::{Db, Field, Row, Table, be, real};
use self::material::Asset;
use super::{
    Batch, Budget, MIB, MOBILE, Parse, Preset, Problem,
    archive::Pack,
    mask::{self, Use},
};
use mousedraw_ink::{
    Brush, Contact, Curve, Driver, DualStroke, DualTip, InputSource, Paper, PaperBlend, PaperRecipe,
    Sampling, SequenceMode, Texture, TipSequence,
};
use std::collections::BTreeMap;
use std::f32::consts::PI;

type Data = (Table, Vec<Row>, Table, Vec<Row>, Vec<Asset>);

pub(super) fn layer_image(bytes: &[u8], budget: &mut Budget) -> Parse<Texture> {
    if !bytes.starts_with(b"\x89C2F\r\n\x1a\n") {
        return Err("无法识别普通图层素材".into());
    }
    Asset::read("image.layer", bytes)
        .ok_or("无法读取图层素材")?
        .mask(Use::Color, false, budget)
}

fn tables(data: &[u8], budget: &mut Budget) -> Parse<Data> {
    let db = Db::sut(data)?;
    let schema = db.rows(1, 512, budget)?;
    let nodes = Table::find(&schema, "Node")?.ok_or("找不到子工具目录")?;
    let variants = Table::find(&schema, "Variant")?.ok_or("找不到子工具参数表")?;
    let labels = db.rows(nodes.root, 512, budget)?;
    let params = db.rows(variants.root, 1024, budget)?;
    let mut assets = Vec::new();
    if let Some(files) = Table::find(&schema, "MaterialFile")? {
        for row in db.rows(files.root, 128, budget)? {
            let name = ["OriginalPath", "MaterialUuid", "CatalogPath"]
                .iter()
                .find_map(|key| files.get(&row, key).label())
                .unwrap_or_default();
            if let Some(bytes) = files.get(&row, "FileData").bytes()
                && let Some(asset) = Asset::read(&name, bytes)
            {
                assets.push(asset);
            }
        }
    }
    Ok((nodes, labels, variants, params, assets))
}

fn references(source: &Field) -> Parse<Vec<String>> {
    let Some(data) = source.bytes() else {
        return Ok(source.label().into_iter().collect());
    };
    if data.is_empty() {
        return Ok(Vec::new());
    }
    let mut pos = be(data, 0)?;
    let n = be(data, 4)?;
    if pos < 8 || pos > data.len() || n > 512 || data.len() > MIB {
        return Err("素材引用目录无效".into());
    }
    let mut names = Vec::new();
    for _ in 0..n {
        let len = be(data, pos)?;
        let size = be(data, pos + 4)?;
        if len < 8 || len > data.len() - pos || size > 8192 || size > len - 8 {
            return Err("素材引用记录无效".into());
        }
        let bytes = &data[pos + 8..pos + 8 + size];
        if let Some(key) = Field::Bytes(bytes.to_vec()).label() {
            names.push(key);
        }
        pos += len;
    }
    Ok(names)
}

struct Pool {
    assets: Vec<Asset>,
    ready: BTreeMap<(usize, Use, bool), Parse<Texture>>,
    single: bool,
}

impl Pool {
    fn locate(&self, key: &str) -> Option<usize> {
        let key = key.replace('\\', "/").to_lowercase();
        let name = key.trim_start_matches("./").trim_start_matches('/');
        let leaf = name.rsplit('/').next()?;
        if leaf.is_empty() {
            return None;
        }
        for full in [true, false] {
            let mut hits = self.assets.iter().enumerate().filter(|(_, item)| {
                if full {
                    item.key.trim_start_matches("./").trim_start_matches('/') == name
                } else {
                    item.key.rsplit('/').next() == Some(leaf)
                }
            });
            if let Some((index, _)) = hits.next() {
                return hits.next().is_none().then_some(index);
            }
        }
        None
    }

    fn images(
        &mut self,
        field: &Field,
        role: Use,
        invert: bool,
        main: bool,
        preset: &mut Preset,
        budget: &mut Budget,
    ) -> Parse<Vec<Texture>> {
        let names = references(field)?;
        let mut choices = names
            .iter()
            .filter_map(|key| self.locate(key))
            .collect::<Vec<_>>();
        if names.is_empty() && main && self.single && self.assets.len() == 1 {
            choices.push(0);
            preset.warn("未提供素材索引，已使用子工具唯一的内嵌图像");
        }
        let mut images = Vec::new();
        let max = if main { 24 } else { 1 };
        if choices.len() < names.len() {
            preset.warn("部分内嵌图像引用缺失或有歧义");
        }
        for index in choices {
            if images.len() >= max {
                preset.warn(if main {
                    "仅恢复前 24 个可用主笔尖"
                } else {
                    "仅使用第一张可用的辅助取样"
                });
                break;
            }
            let value = self
                .ready
                .entry((index, role, invert))
                .or_insert_with(|| self.assets[index].mask(role, invert, budget));
            match value {
                Ok(texture) => images.push(texture.clone()),
                Err(Problem::Invalid(reason)) => preset.warn(reason),
                Err(limit) => return Err(*limit),
            }
        }
        Ok(images)
    }
}

fn curve(data: &[u8], offset: usize, low: f32) -> Parse<Curve> {
    if offset == 0 {
        return Ok(Curve(vec![[0.0, low], [1.0, 1.0]]));
    }
    let bytes = data.get(offset..).ok_or("动态曲线偏移越界")?;
    let first = be(bytes, 0)?;
    let count = be(bytes, 4)?;
    let stride = be(bytes, 8)?;
    if !(12..=64).contains(&first)
        || !(2..=8192).contains(&count)
        || !(16..=64).contains(&stride)
        || first + stride * count > bytes.len()
    {
        return Err("动态曲线点数或步长无效".into());
    }
    let kept = count.min(128);
    let mut result = Vec::with_capacity(kept);
    let mut previous = -1.0;
    for i in 0..kept {
        let index = (i * (count - 1) + (kept - 1) / 2) / (kept - 1);
        let at = first + index * stride;
        let x = real(bytes, at)? as f32;
        let y = real(bytes, at + 8)? as f32;
        if !(0.0..=1.0).contains(&x) || x < previous || !(0.0..=1.0).contains(&y) {
            return Err("动态曲线控制点无效".into());
        }
        previous = x;
        result.push([x, low + y * (1.0 - low)]);
    }
    Ok(Curve(result))
}

// Parse all sensor terms before changing the brush. Offset errors affect
// only the corresponding graph, not the other channels in the same record.
fn drivers(field: &Field, notes: &mut Preset) -> Vec<Driver> {
    let parsed = match field {
        Field::Null | Field::Integer(0) => return Vec::new(),
        Field::Float(n) if *n == 0. => return Vec::new(),
        Field::Bytes(data) => effector(data, notes),
        _ => Err("动态参数格式无法识别".into()),
    };
    parsed.unwrap_or_else(|_| {
        notes.warn("部分动态输入无法读取，请核对压感与速度设置");
        Vec::new()
    })
}

fn effector(data: &[u8], notes: &mut Preset) -> Parse<Vec<Driver>> {
    let header = be(data, 0)?;
    if !(44..=1024).contains(&header) || header > data.len() {
        return Err("不支持的动态参数结构".into());
    }
    let enabled = be(data, 8)?;
    let fraction = |i| -> Parse<f32> {
        Ok((be(data, i)? as i32 as f32 / 100.).clamp(0., 1.))
    };
    let mut terms = Vec::new();
    for (bit, source, pos, at) in [
        (16, InputSource::Pressure, 12, 32),
        (32, InputSource::Tilt, 16, 0),
        (64, InputSource::Speed, 20, 36),
    ] {
        if enabled & bit == 0 { continue; }
        let offset = if at == 0 { 0 } else { be(data, at)? };
        let shape = if offset == 0 {
            Curve::default()
        } else if offset >= 44 && let Ok(shape) = curve(data, offset, 0.) {
            if be(data, offset + 4)? > 128 {
                notes.warn("超长动态曲线保留 128 个控制点");
            }
            shape
        } else {
            notes.warn("动态曲线无效，已保留输入来源和下限并改用线性响应");
            Curve::default()
        };
        terms.push(Driver { source, minimum: fraction(pos)?, curve: shape, ..Default::default() });
    }
    if enabled & 128 != 0 {
        let jitter = 1. - fraction(24)?;
        if jitter > 0. {
            if terms.is_empty() {
                terms.push(Driver::default());
            }
            terms[0].jitter = jitter;
        }
    }
    Ok(terms)
}

fn gap(auto: i64, fixed: f32) -> f32 {
    match auto {
        1 => 0.25,
        2 => 0.1,
        3 => 0.04,
        _ => fixed.clamp(0.005, 5.),
    }
}

fn convert(
    table: &Table,
    row: &Row,
    label: &str,
    pool: &mut Pool,
    budget: &mut Budget,
) -> Parse<Preset> {
    let field = |key: &str| table.get(row, key);
    let scalar = |k: &str, d: f32| field(k).number().unwrap_or(d);
    let integer = |k: &str| field(k).int().unwrap_or(0);
    let active = |k: &str| integer(k) != 0;
    let percent = |k: &str, d: f32| scalar(k, d * 100.0) / 100.0;
    let fallback = |k: &str| matches!(field(k), Field::Null);
    let size = scalar("BrushSize", 0.0);
    if size <= 0.0 {
        return Err("子工具不含有效笔径".into());
    }
    let mut preset = Preset::new(label, Brush::default());
    let rotate = integer("BrushRotationEffector");
    let angle = scalar("BrushRotation", 0.0)
        + if active("BrushVerticalThickness") || active("BrushVerticalThicknes") {
            90.0
        } else {
            0.0
        };
    let mut b = Brush {
        size,
        opacity: percent("Opacity", 1.0),
        flow: percent("BrushFlow", percent("BrushDensity", 1.0)),
        hardness: percent("BrushHardness", 1.0),
        ratio: percent("BrushThickness", 1.0),
        angle: angle.to_radians(),
        spacing: gap(integer("BrushAutoIntervalType"), percent("BrushInterval", 0.1)),
        stabilization: scalar("BrushRevision", scalar("FlickerReduction", 0.0)) / 20.0,
        contact: Contact::Legacy,
        smudge_strength: super::settings::SMUDGE_POWER as f32,
        pressure_size: false,
        minimum_size: percent("BrushSizeMin", 0.02),
        follow_direction: rotate & 64 != 0 || active("BrushRibbon"),
        follow_azimuth: rotate & 32 != 0 && rotate & 64 == 0,
        angle_jitter: if rotate & 128 != 0 {
            PI * percent("BrushRotationRandomScale", 1.0)
        } else {
            0.0
        },
        ..Default::default()
    };
    // ColorStretch is a paint pickup delay. It must not change the pull of
    // the separate smudge tool when this preset is selected there.
    preset.smudge_drag = Some(0.5);
    if rotate & (16 | 32 | 64) == 16 {
        b.controls.angle = InputSource::Pressure;
        b.controls.angle_range = 2. * PI;
    }
    if active("BrushSizeUnit") {
        preset.warn("物理单位尺寸按像素近似");
    }
    if active("BrushAutoIntervalType") {
        preset.warn("自动间距已映射为笔径比例");
    }
    if active("BrushUsePatternImage")
        || fallback("BrushUsePatternImage") && !fallback("BrushPatternImageArray")
    {
        let mut tips = pool.images(
            field("BrushPatternImageArray"),
            Use::Head,
            false,
            true,
            &mut preset,
            budget,
        )?;
        if tips.is_empty() {
            return Err("没有找到可读取的内嵌主笔尖".into());
        }
        let reverse_x = active("BrushPatternReverseHorizontal");
        let reverse_y = active("BrushPatternReverseVertical");
        if active("BrushRibbon") {
            // The embedded image is already unpadded. Keep its original
            // dimensions and colours, then orient it in strip coordinates.
            b.controls.ribbon = Some(mousedraw_ink::Ribbon {
                enabled: true,
                stable_width: true,
                scale: percent("BrushThickness", 1.).clamp(0.1, 8.),
                aspect: tips.iter().map(|t| (t.height() as f32 / t.width() as f32).clamp(0.03, 64.)).collect(),
                flip_x: reverse_x, flip_y: reverse_y,
            });
            b.ratio = 1.;
        } else {
            for tip in &mut tips {
                *tip = mask::flip(tip, reverse_x, reverse_y, budget)?;
            }
        }
        if tips.len() == 1 {
            b.tip = tips.pop();
        } else {
            let mode = match integer("BrushPatternOrderType") {
                1 => SequenceMode::Random,
                2 => SequenceMode::Bounce,
                3 => SequenceMode::Shuffle,
                _ => SequenceMode::Cycle,
            };
            b.sequence = Some(TipSequence {
                tips,
                mode,
                repeat: 1,
            });
        }
    }
    let mut diameter = drivers(field("BrushSizeEffector"), &mut preset);
    if diameter.len() == 1 && diameter[0].source == InputSource::Pressure && diameter[0].jitter == 0. {
        // Keep the legacy single-pressure channel editable in the basic UI.
        let pressure = diameter.remove(0);
        b.minimum_size = pressure.minimum;
        b.pressure_size = true;
        b.dynamics.size = pressure.curve;
    } else {
        b.controls.size = diameter;
    }
    b.controls.flow = drivers(field("BrushFlowEffector"), &mut preset);
    b.controls.opacity = drivers(field("BrushOpacityEffector"), &mut preset);
    b.controls.spacing = drivers(field("BrushIntervalEffector"), &mut preset);
    b.controls.roundness = drivers(field("BrushThicknessEffector"), &mut preset);
    if !fallback("TextureImage") && percent("TextureDensity", 1.0) > 0.0 {
        b.texture = pool
            .images(
                field("TextureImage"),
                Use::Paper,
                false,
                false,
                &mut preset,
                budget,
            )?
            .pop();
        if b.texture.is_some() {
            b.texture_strength = percent("TextureDensity", 1.0);
            b.texture_scale = percent("TextureScale2", percent("TextureScale", 1.0)).clamp(0.06,4.);
            b.texture_angle = scalar("TextureRotate", 0.0).to_radians();
            let depth = drivers(field("TextureDensityEffector"), &mut preset);
            let per_tip = active("TextureForPlot") || !depth.is_empty();
            let material = active("BrushUseWaterColor") && !per_tip;
            if material {
                b.paper = Some(Paper::default());
            }
            let mode = match integer("TextureCompositeMode") {
                1 => PaperBlend::Subtract,
                0 => PaperBlend::Multiply,
                _ => {
                    preset.warn("纸纹使用相乘覆盖");
                    PaperBlend::Multiply
                }
            };
            b.controls.paper_recipe = Some(PaperRecipe {
                per_tip, depth, mode, after_stroke: !per_tip && !material,
                invert: !active("TextureReverseDensity"),
                brightness: percent("TextureBrightness",0.),
                contrast: percent("TextureContrast",0.),
                flip_x: per_tip && active("BrushPatternReverseHorizontal"),
                flip_y: per_tip && active("BrushPatternReverseVertical"),
                ..Default::default()
            });
        } else {
            preset.warn("未找到内嵌纸纹，已保留主笔尖");
        }
    }
    if [
        "DualUseBrush",
        "BrushUseDualBrush",
        "DualBrushEnabled",
        "DualUsePatternImage",
    ]
    .iter()
    .find(|key| !fallback(key))
    .is_some_and(|name| active(name))
    {
        let sampled = active("DualUsePatternImage");
        let tip = if sampled {
            pool.images(
                field("DualPatternImageArray"),
                Use::Head,
                false,
                false,
                &mut preset,
                budget,
            )?
            .pop()
        } else {
            None
        };
        if !sampled || tip.is_some() {
            b.dual = Some(DualTip {
                tip,
                scale: scalar("DualSize", size) / size,
                hardness: percent("DualHardness", 1.0),
                ratio: percent("DualThickness", 1.0),
                angle: scalar("DualRotation", 0.0).to_radians(),
                independent: Some(DualStroke {
                    spacing: gap(integer("DualAutoIntervalType"), percent("DualInterval", 0.1)),
                    flow: percent("DualFlow", 1.),
                    press: false,
                    follow: integer("DualRotationEffector") & 64 != 0,
                    diameter: drivers(field("DualSizeEffector"), &mut preset),
                    count: if active("DualUseSpray") {
                        scalar("DualSprayDensity",1.).round().clamp(1.,12.) as u32
                    } else { 1 },
                    scatter: if active("DualUseSpray") { 0.12 } else { 0. },
                    ..Default::default()
                }),
                ..Default::default()
            });
            if active("DualBrushCompositeMode") {
                preset.warn("双重笔尖采用相乘覆盖");
            }
        } else {
            preset.warn("第二笔尖缺失，仅恢复主笔尖");
        }
    }
    if active("BrushUseSpray") {
        b.size = scalar("BrushSpraySize", size * 0.15).clamp(1.0, 4096.0);
        b.scatter = size / (2.0 * b.size);
        b.count = scalar("BrushSprayDensity",1.).round().clamp(1.,8.) as u32;
        b.controls.count = drivers(field("BrushSprayDensityEffector"), &mut preset);
        let particle = drivers(field("BrushSpraySizeEffector"), &mut preset);
        if !particle.is_empty() {
            b.controls.size = particle;
        }
        preset.warn("喷雾使用颗粒直径及散布近似");
    }
    if active("BrushUseWaterEdge") {
        b.controls.wet_edges = Some(mousedraw_ink::WetEdges {
            strength: 0.65, ..Default::default()
        });
    }
    if active("BrushUseWaterColor") {
        b.wet_alpha = active("BrushMixAlpha");
        b.color_pickup = percent("BrushMixColor", 0.25);
        b.dilution = percent("BrushMixAlpha", 0.28);
        b.pickup_blur = percent("BrushBlur", 0.25);
        b.drag = percent("ColorStretch", percent("BrushMixColorExtension", 0.6));
        preset.warn("水彩以本机拾色与混合近似");
    }
    if active("BrushUseIn") {
        b.taper_start = scalar("BrushInLength", 12.0);
    }
    if active("BrushUseOut") {
        b.taper_end = scalar("BrushOutLength", 12.0);
    }
    b.taper_minimum = percent("BrushOutRatio", percent("BrushInRatio", 0.1));
    if active("BrushChangePatternColor") || active("BrushChangeStrokeColor") {
        b.color_per_tip = active("BrushChangePatternColor");
        b.saturation_jitter = percent("BrushSaturationChange", 0.0);
        b.value_jitter = percent("BrushValueChange", 0.0);
        b.hue_jitter = percent("BrushHueChange", 0.0) * PI;
    }
    if active("BrushRibbon") && !b.has_ribbon() {
        preset.warn("丝带没有可用的内嵌主笔尖，保留基础笔形");
    }
    let advanced = b.controls != Default::default() || b.follow_azimuth
        || b.dual.is_some() || b.texture.is_some() || b.sequence.is_some()
        || b.tip.as_ref().is_some_and(|tip|tip.rgb().is_some())
        || ["BrushUseSpray","BrushUseIn","BrushUseOut","BrushPatternReverseHorizontal",
            "BrushPatternReverseVertical","BrushChangePatternColor","BrushChangeStrokeColor"]
            .iter().any(|name| active(name));
    if !advanced {
        b.sampling = if active("BrushUseWaterColor") {
            if b.painter_effects() { Sampling::Native } else { Sampling::LegacyPainter }
        } else { Sampling::Legacy };
        b.classic_random = b.sampling == Sampling::Legacy;
    }
    preset.brush = b;
    Ok(preset)
}

fn single(data: &[u8], tool: bool, budget: &mut Budget, batch: &mut Batch) -> Parse<()> {
    if data.len() > if MOBILE { 40 * MIB } else { 64 * MIB } {
        return Err("子工具文件过大".into());
    }
    let (nodes, labels, variants, rows, assets) = if tool {
        material::tool(data, budget)?
    } else {
        tables(data, budget)?
    };
    let mut lookup = BTreeMap::new();
    for row in &rows {
        let id = variants.get(row, "VariantID").int().unwrap_or(row.key);
        if lookup.insert(id, row).is_some() {
            return Err("子工具变体编号重复".into());
        }
    }
    let mut pool = Pool {
        assets,
        ready: BTreeMap::new(),
        single: labels.len() == 1,
    };
    for node in labels {
        let selected = ["NodeVariantID", "NodeInitVariantID"]
            .iter()
            .filter_map(|key| nodes.get(&node, key).int())
            .find_map(|n| lookup.get(&n));
        if let Some(row) = selected {
            budget.candidate()?;
            let label = nodes
                .get(&node, "NodeName")
                .label()
                .unwrap_or_else(|| "子工具笔刷".to_string());
            batch.add(convert(&variants, row, &label, &mut pool, budget))?;
        } else {
            batch.skip("缺少子工具对应的参数");
        }
    }
    Ok(())
}

pub(crate) fn import(ext: &str, bytes: &[u8], budget: &mut Budget, batch: &mut Batch) -> Parse<()> {
    if ext != "sutg" || !bytes.starts_with(b"PK\x03\x04") {
        return single(bytes, ext == "tool", budget, batch);
    }
    let mut bundle = Pack::open(bytes, budget)?;
    let mut count = 0;
    for index in 0..bundle.names.len() {
        if !bundle.names[index].to_ascii_lowercase().ends_with(".sut") {
            continue;
        }
        count += 1;
        if count > 96 {
            return Err(Problem::Limit("单次最多导入 96 个子工具文件"));
        }
        match bundle
            .read(index)
            .and_then(|data| single(&data, false, budget, batch))
        {
            Ok(()) => {}
            Err(Problem::Invalid(reason)) => batch.skip(reason),
            Err(limit) => return Err(limit),
        }
    }
    Ok(())
}
