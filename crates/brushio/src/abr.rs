//! Photoshop ABR. Each section and each individual sample gets an independent
//! reader, so corrupt dimensions or PackBits runs cannot consume the next item.
mod descriptor;
mod raster;

use self::descriptor::Reader;
use super::{Batch, Budget, Parse, Preset, Problem, debit, mask, settings::text, title};
use mousedraw_ink::{Bristles, Brush, BundleShape, Curve, DualTip, Program, Texture, TipShape};
use serde_json::Value;
use std::collections::BTreeMap;
use std::f32::consts::PI;

fn num(v: &Value, key: &str, default: f32) -> f32 {
    v[key]
        .as_f64()
        .map(|v| v as f32)
        .filter(|n| n.is_finite())
        .unwrap_or(default)
}

fn flag(v: &Value, key: &str) -> bool {
    v[key].as_bool().unwrap_or(false)
}

fn legacy_record(
    mut data: Reader<'_>,
    version: u16,
    kind: u16,
    index: usize,
    budget: &mut Budget,
) -> Parse<Preset> {
    data.take(4)?;
    let spacing = data.word()?;
    let mut brush = Brush {
        pressure_size: false,
        spacing: if spacing == 0 {
            0.025
        } else {
            f32::from(spacing) / 100.0
        },
        hardness: 1.0,
        ..Default::default()
    };
    let mut name = format!("ABR {}", index + 1);
    match kind {
        1 => {
            brush.size = f32::from(data.word()?);
            brush.ratio = f32::from(data.word()?) / 100.0;
            brush.angle = -f32::from(i16::from_be_bytes(data.fixed()?)).to_radians();
            brush.hardness = f32::from(data.word()?) / 100.0;
        }
        2 => {
            if version == 2
                && let Some(label) = title(&data.unicode()?)
            {
                name = label;
            }
            data.take(9)?;
            let tip = raster::sample(&mut data, budget)?;
            brush.size = tip.width().max(tip.height()) as f32;
            brush.tip = Some(tip);
        }
        _ => return Err("不支持的旧式 ABR 条目".into()),
    }
    if brush.size <= 0.0 {
        return Err("ABR 直径无效".into());
    }
    let mut preset = Preset::new(&name, brush);
    if spacing == 0 {
        preset.warn("自动间距已转为密集盖印");
    }
    Ok(preset)
}

#[derive(Default)]
struct Resources<'a> {
    heads: BTreeMap<String, Texture>,
    papers: BTreeMap<String, Texture>,
    blobs: Vec<&'a [u8]>,
}

impl Resources<'_> {
    fn shape(
        &self,
        raw: &Value,
        mirror: bool,
        notes: &mut Preset,
        budget: &mut Budget,
    ) -> Parse<Brush> {
        let mut b = Brush {
            size: num(raw, "Dmtr", 28.0),
            angle: -num(raw, "Angl", 0.0).to_radians(),
            ratio: num(raw, "Rndn", 1.0),
            hardness: num(raw, "Hrdn", 1.0),
            spacing: num(raw, "Spcn", 0.1),
            minimum_size: 0.03,
            pressure_size: false,
            ..Default::default()
        };
        if raw["Intr"] == false {
            b.spacing = 0.025;
            notes.warn("自动间距以密集盖印近似");
        }
        match text(raw, "$class") {
            "computedBrush" => {}
            "sampledBrush" => {
                let tip = self
                    .heads
                    .get(text(raw, "sampledData"))
                    .ok_or("ABR 缺少对应取样笔尖")?;
                b.tip = Some(mask::flip(
                    tip,
                    flag(raw, "flipX") ^ mirror,
                    flag(raw, "flipY"),
                    budget,
                )?);
            }
            "dBrush" => {
                b.follow_direction = flag(raw, "physics");
                b.projection = b.follow_direction;
                let key = num(raw, "Shp ", -1.);
                let shape = if (0.0..10.0).contains(&key) && key.fract() == 0. {
                    BundleShape::ALL[key as usize]
                } else {
                    notes.warn("未识别的 ABR 毛束形状按扁钝毛束处理");
                    BundleShape::default()
                };
                b.ratio = if shape.flat() { 0.67 } else { 1. };
                let fields = ["Dnst", "Lngt", "clumping", "thickness", "stiffness"];
                let defaults = Bristles::default().values();
                let values = std::array::from_fn(|i| num(raw, fields[i], defaults[i]));
                b.shape = TipShape::Procedural {
                    kind: Program::Bundle(Bristles::new(shape, values)),
                    flip_x: flag(raw, "flipX") ^ mirror,
                    flip_y: flag(raw, "flipY"),
                };
                if b.follow_direction {
                    notes.warn("毛束按姿态投影，未模拟单根刷毛受力形变");
                }
            }
            "dTips" => {
                let side = raw["dtipsGridSize"].as_u64().unwrap_or(0);
                let height = raw["dtipsErodibleTipHeightMap"]
                    .as_u64()
                    .and_then(|id| usize::try_from(id).ok())
                    .and_then(|id| self.blobs.get(id));
                if let Some(bytes) = height
                    && (1..=2048).contains(&side)
                    && side * side == bytes.len() as u64
                {
                    let n = side as u32;
                    budget.pixels(n, n)?;
                    b.tip = Some(mask::texture(
                        n,
                        n,
                        bytes.iter().map(|&v| u16::from(v) * 257).collect(),
                    )?);
                } else {
                    b.shape = match raw["dtipsType"].as_u64() {
                        Some(1 | 3) => TipShape::Rectangle,
                        Some(4) => TipShape::Diamond,
                        _ => TipShape::Round,
                    };
                }
                b.hardness = num(raw, "dtipsHardness", 1.0);
                notes.warn("可侵蚀笔头使用静态轮廓");
            }
            _ => return Err("未识别的 ABR 笔尖类型".into()),
        }
        if b.size <= 0.0 {
            return Err("ABR 直径无效".into());
        }
        Ok(b)
    }

    fn preset(&self, raw: &Value, budget: &mut Budget) -> Parse<Preset> {
        let mut preset = Preset::new(text(raw, "Nm  "), Brush::default());
        let mut b = self.shape(&raw["Brsh"], false, &mut preset, budget)?;
        if raw["Brsh"].get("Spcn").is_none() && raw["Brsh"]["Intr"] != false {
            b.spacing = num(raw, "Spcn", b.spacing);
        }
        let tools = &raw["toolOptions"];
        let prop = |key: &str, default| num(tools, key, default * 100.0) / 100.0;
        b.opacity = prop("Opct", 1.0);
        b.flow = prop("flow", 1.0);
        if flag(tools, "smoothing") {
            b.stabilization = prop("smoothingValue", 0.0);
        }
        if text(tools, "$class") == "MixB" {
            b.color_pickup = prop("mix", 0.0);
            b.dilution = prop("wetness", 0.0);
            b.wet_alpha = true;
            b.pigment_load = 1.0 - prop("dryness", 0.0);
            preset.warn("混合器笔刷映射为湿混色，未导入笔槽内容");
        } else if text(tools, "$class") == "SmTl" {
            b.smudge_strength = prop("Prs ", b.opacity);
        }
        let enabled = flag(raw, "useTipDynamics");
        let control = |key: &str, use_parent: bool| {
            tools
                .get(key)
                .or_else(|| if use_parent { raw.get(key) } else { None })
        };
        if let Some(size) = control("szVr", enabled) {
            b.size_jitter = num(size, "jitter", 0.0);
            b.minimum_size = num(raw, "minimumDiameter", num(size, "Mnm ", 0.0));
            match size["bVTy"].as_i64() {
                Some(2) => b.pressure_size = true,
                Some(3) => b.tilt = true,
                Some(1) => {
                    b.taper_end = b.size * b.spacing * num(size, "fStp", 25.0);
                    b.taper_minimum = b.minimum_size;
                    preset.warn("按步数淡出以固定长度收笔近似");
                }
                _ => {}
            }
        }
        if enabled {
            let direction = &raw["angleDynamics"];
            b.follow_direction |= matches!(direction["bVTy"].as_i64(), Some(5 | 6));
            b.follow_azimuth = direction["bVTy"] == 3;
            b.angle_jitter = PI * num(direction, "jitter", 0.0);
            if flag(raw, "brushProjection") {
                b.tilt = true;
            }
        }
        b.pressure_size |= flag(tools, "usePressureOverridesSize");
        b.pressure_opacity = flag(tools, "usePressureOverridesOpacity");
        for name in ["prVr", "opVr"] {
            if let Some(v) = control(name, flag(raw, "usePaintDynamics")) {
                let low = num(v, "Mnm ", 0.0);
                let ramp = Curve(vec![[0.0, low], [1.0, 1.0]]);
                match v["bVTy"].as_i64() {
                    Some(2) => b.dynamics.flow = ramp,
                    Some(3) => b.dynamics.tilt_flow = ramp,
                    _ => {}
                }
                b.flow_jitter = b.flow_jitter.max(num(v, "jitter", 0.0));
            }
        }
        if flag(raw, "useColorDynamics") {
            b.hue_jitter = num(raw, "H   ", 0.0) * PI;
            b.saturation_jitter = num(raw, "Strt", 0.0);
            b.value_jitter = num(raw, "Brgh", 0.0);
        }
        if flag(raw, "useScatter") {
            let scatter = &raw["scatterDynamics"];
            b.scatter = num(scatter, "jitter", 0.0);
            if scatter["bVTy"] == 2 {
                b.dynamics.pressure_scatter =
                    Curve(vec![[0.0, num(scatter, "Mnm ", 0.0)], [1.0, 1.0]]);
            }
            if num(raw, "Cnt ", 1.0) > 1.0 {
                preset.warn("多重喷点已映射为单笔尖散布");
            }
        }
        if flag(raw, "Rpt ") {
            b.airbrush_hz = 24.0;
        }
        if flag(raw, "Wtdg") {
            b.controls.wet_edges = Some(mousedraw_ink::WetEdges {
                strength: 0.72, ..Default::default()
            });
        }
        if flag(raw, "useTexture") {
            if let Some(paper) = self.papers.get(text(&raw["Txtr"], "Idnt")) {
                b.texture = Some(if flag(raw, "InvT") {
                    budget.pixels(paper.width(), paper.height())?;
                    mask::texture(
                        paper.width(),
                        paper.height(),
                        paper.coverage().iter().map(|v| !v).collect(),
                    )?
                } else {
                    paper.clone()
                });
                b.texture_strength = num(raw, "textureDepth", 1.0);
                b.texture_scale = num(raw, "textureScale", 1.0);
            } else {
                preset.warn("没有找到对应的 ABR 纸纹");
            }
        }
        if flag(raw,"Nose") {
            let attached = b.texture.is_none();
            if attached { b.texture_strength = 1.; }
            b.controls.paper_recipe = Some(mousedraw_ink::PaperRecipe {
                source: attached.then_some(mousedraw_ink::PaperKind::TipNoise),
                per_tip: attached, noise: 0.73, ..Default::default()
            });
        }
        let dual = &raw["dualBrush"];
        if flag(dual, "useDualBrush") {
            match self.shape(&dual["Brsh"], flag(dual, "Flip"), &mut preset, budget) {
                Ok(secondary) => {
                    b.dual = Some(DualTip {
                        shape: secondary.shape,
                        tip: secondary.tip,
                        scale: secondary.size / b.size,
                        ratio: secondary.ratio,
                        angle: secondary.angle,
                        hardness: secondary.hardness,
                        ..Default::default()
                    });
                    if flag(dual, "useScatter") || num(dual, "Cnt ", 1.0) > 1.0 {
                        preset.warn("第二笔尖使用固定相对位置，未独立散布");
                    }
                }
                Err(Problem::Invalid(_)) => preset.warn("第二笔尖不可读，已保留主笔尖"),
                Err(limit) => return Err(limit),
            }
        }
        preset.brush = b;
        Ok(preset)
    }
}

fn folders(list: &[Value]) -> Vec<Option<String>> {
    let mut stack = Vec::new();
    let mut paths = Vec::new();
    for item in list {
        match text(item, "$class") {
            "Grup" => stack.push(title(text(item, "Nm  ")).unwrap_or_default()),
            "groupEnd" => {
                stack.pop();
            }
            "preset" if paths.len() < super::MAX_PRESETS => {
                let parts = stack
                    .iter()
                    .filter(|name| !name.is_empty())
                    .take(8)
                    .cloned()
                    .collect::<Vec<_>>();
                paths.push(title(&parts.join(" / ")));
            }
            _ => {}
        }
    }
    paths
}

fn read_heads<'a>(
    data: &mut Reader<'a>,
    minor: u16,
    patterns: bool,
    resources: &mut Resources<'a>,
    batch: &mut Batch,
    budget: &mut Budget,
) -> Parse<()> {
    while !data.0.is_empty() {
        debit(&mut budget.files, 1, "ABR 内嵌素材数量超限")?;
        let mut block = data.block(true)?;
        let result = if patterns {
            raster::pattern(&mut block, budget)
        } else {
            (|| -> Parse<(String, Texture)> {
                let id = block.ascii()?;
                block.take(if minor == 1 { 10 } else { 264 })?;
                Ok((id, raster::sample(&mut block, budget)?))
            })()
        };
        let catalog = if patterns {
            &mut resources.papers
        } else {
            &mut resources.heads
        };
        match result {
            Ok((id, texture)) => {
                if id.is_empty() || catalog.insert(id, texture).is_some() {
                    return Err("ABR 内嵌素材标识缺失或重复".into());
                }
            }
            Err(Problem::Invalid(reason)) => batch.skip(reason),
            Err(limit) => return Err(limit),
        }
    }
    Ok(())
}

pub(crate) fn read(bytes: &[u8], budget: &mut Budget, batch: &mut Batch) -> Parse<()> {
    let mut data = Reader(bytes);
    let version = data.word()?;
    if matches!(version, 1 | 2) {
        let count = data.word()?;
        for index in 0..usize::from(count) {
            budget.candidate()?;
            let kind = data.word()?;
            let record = data.block(false)?;
            batch.add(legacy_record(record, version, kind, index, budget))?;
        }
        return Ok(());
    }
    let minor = data.word()?;
    if !matches!(version, 6 | 7 | 9 | 10) || !matches!(minor, 1 | 2) {
        return Err("不支持此 ABR 主版本或子版本".into());
    }
    let mut resources = Resources::default();
    let mut presets = Vec::new();
    let mut paths = Vec::new();
    while !data.0.is_empty() {
        debit(&mut budget.files, 1, "ABR 区段数量超限")?;
        if data.take(4)? != b"8BIM" {
            return Err("ABR 区段标识无效".into());
        }
        let tag = data.fixed::<4>()?;
        let mut section = data.block(true)?;
        match &tag {
            b"samp" | b"patt" => read_heads(
                &mut section,
                minor,
                &tag == b"patt",
                &mut resources,
                batch,
                budget,
            )?,
            b"desc" | b"phry" => {
                let mut desc = match section.descriptor(budget, &mut resources.blobs) {
                    Ok(value) => value,
                    Err(Problem::Invalid(reason)) => {
                        batch.skip(reason);
                        continue;
                    }
                    Err(limit) => return Err(limit),
                };
                if &tag == b"desc" {
                    if let Some(records) = desc["Brsh"].as_array_mut() {
                        if presets.len() + records.len() > super::MAX_PRESETS {
                            return Err(Problem::Limit("ABR 预设过多，请分批导入"));
                        }
                        presets.append(records);
                    }
                } else if let Some(items) = desc["hierarchy"].as_array() {
                    paths = folders(items);
                }
            }
            _ => {}
        }
    }
    for (i, raw) in presets.iter().enumerate() {
        budget.candidate()?;
        batch.add(resources.preset(raw, budget).map(|mut preset| {
            preset.group = paths.get(i).cloned().flatten();
            preset
        }))?;
    }
    if batch.accepted.is_empty() {
        for (i, head) in resources.heads.into_values().enumerate() {
            budget.candidate()?;
            let mut p = Preset::new(
                &format!("ABR 取样 {}", i + 1),
                Brush {
                    size: head.width().max(head.height()) as f32,
                    tip: Some(head),
                    ..Default::default()
                },
            );
            p.warn("缺少可读的 ABR 预设，仅提取内嵌笔尖");
            batch.add(Ok(p))?;
        }
    }
    Ok(())
}
