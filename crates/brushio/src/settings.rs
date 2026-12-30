use super::{Batch, Budget, MIB, MOBILE, Parse, Preset, ToolSettings, debit, mask, title};
use mask::Use;
use mousedraw_ink::{
    Bristles, Brush, BundleShape, Curve, DualMode, DualStroke, DualTip, Dynamics, SequenceMode, TaperUnit, Texture, TipSequence,
    TipShape,
};
use mousedraw_ink::{Contact, Driver, InputSource, Paper, PaperMapping, PaperMotion, PaperSurface, Program, Sampling};
use mousedraw_ink::{PaperBlend, PaperKind, PaperRecipe};
use serde_json::Value;
use std::f32::consts::PI;

mod prbr;

/// Limit JSON token count separately from byte length. A large inline
/// texture is cheap to parse, while a dense array of tiny values is not.
pub(crate) fn json(bytes: &[u8], budget: &mut Budget) -> Parse<Value> {
    let bytes = bytes.strip_prefix(&[0xef, 0xbb, 0xbf]).unwrap_or(bytes);
    let (mut quoted, mut escape, mut depth) = (false, false, 0_u32);
    for &c in bytes {
        if quoted {
            if escape {
                escape = false;
            } else if c == b'\\' {
                escape = true;
            } else if c == b'"' {
                quoted = false;
            }
        } else {
            match c {
                b'"' => quoted = true,
                b'[' | b'{' => {
                    depth += 1;
                    if depth > 48 {
                        return Err("笔刷参数嵌套过深".into());
                    }
                    debit(&mut budget.metadata, 1, "笔刷参数条目过多")?;
                }
                b']' | b'}' => depth = depth.checked_sub(1).ok_or("笔刷参数括号不匹配")?,
                b',' | b':' => debit(&mut budget.metadata, 1, "笔刷参数条目过多")?,
                _ => {}
            }
        }
    }
    serde_json::from_slice(bytes).map_err(|_| "笔刷 JSON 格式错误".into())
}

pub(crate) fn text<'a>(from: &'a Value, name: &str) -> &'a str {
    from[name].as_str().unwrap_or_default().trim()
}

fn n(from: &Value, key: &str, default: f32) -> f32 {
    from[key]
        .as_f64()
        .map(|v| v as f32)
        .filter(|v| v.is_finite())
        .unwrap_or(default)
}

fn flag(from: &Value, key: &str) -> bool {
    from[key]
        .as_bool()
        .unwrap_or_else(|| n(from, key, 0.0) != 0.0)
}

fn unit(from: &Value, key: &str, default: f32) -> f32 {
    n(from, key, default).clamp(0.0, 1.0)
}

fn deposition(from: &Value, glaze: &str) -> Option<mousedraw_ink::Deposition> {
    let adhesion = unit(from, "adhesion", 0.);
    let glaze = unit(from, glaze, 0.);
    (adhesion > 0. || glaze > 0.).then_some(mousedraw_ink::Deposition { adhesion, glaze })
}

fn wet_edges(strength: f32, width: f32) -> Option<mousedraw_ink::WetEdges> {
    (strength > 0.).then_some(mousedraw_ink::WetEdges { strength, width: width.clamp(0.01, 0.45) })
}

fn pigment(name: &str, amount:f32, hint:&Value) -> Option<mousedraw_ink::Pigment> {
    use mousedraw_ink::blend::Blend;
    let mode = (name.len()<=48).then(|| Blend::from_code(name)).flatten()
        .filter(|m| *m != Blend::Dissolve).unwrap_or(Blend::Normal);
    // The numeric identifiers in painter archives are hints only. The
    // operator must choose a mode explicitly before it can alter the ink.
    let suggestion = match hint.as_f64() {
        Some(2.) => Some(Blend::Multiply),
        Some(3.) => Some(Blend::ColorBurn),
        _ => None,
    };
    mousedraw_ink::Pigment { mode, strength:amount, suggestion }.normalized()
}

pub(super) const SMUDGE_POWER: f64 = 0.55;

fn tool_values(size: f32, opacity: f32, flow: f32) -> ToolSettings {
    ToolSettings {
        size: size.clamp(1.0, 4096.0),
        opacity: opacity.clamp(0.0, 1.0),
        flow: flow.clamp(0.001, 1.0),
    }
}

pub(crate) fn profile(nodes: &Value) -> Option<Curve> {
    let nodes = nodes.as_array()?;
    if !(4..=64).contains(&nodes.len()) || nodes.len() % 2 != 0 {
        return None;
    }
    let mut points = Vec::with_capacity(nodes.len() / 2);
    let mut last = -1.0;
    for pair in nodes.chunks_exact(2) {
        let x = pair[0].as_f64()?.clamp(0.0, 1.0) as f32;
        // Subtract in source precision. Rounding the screen coordinate
        // first can put a faint pressure response below half an A16 unit.
        let y = (1.0 - pair[1].as_f64()?.clamp(0.0, 1.0)) as f32;
        if x < last {
            return None;
        }
        points.push([x, y]);
        last = x;
    }
    Some(Curve(points))
}

fn head_profile(nodes: &Value, preset: &mut Preset) -> Curve {
    match profile(nodes) {
        Some(c) if c.0.as_slice() != [[0., 0.], [1., 1.]] => c,
        Some(_) => Curve::default(),
        None => {
            if !nodes.is_null() && !nodes.as_array().is_some_and(Vec::is_empty) {
                preset.warn("笔尖覆盖曲线无效，保留原始覆盖率");
            }
            Curve::default()
        }
    }
}

fn paper_profile(nodes: &Value, preset: &mut Preset) -> Curve {
    match profile(nodes) {
        Some(c) if c.0.as_slice() != [[0.,0.],[1.,1.]] => c,
        Some(_) => Curve::default(),
        None => {
            if !nodes.is_null() && !nodes.as_array().is_some_and(Vec::is_empty) {
                // The referenced texture may itself still be missing. This
                // only describes the curve and makes no claim about the image.
                preset.warn("纸面深浅曲线无效，已忽略该曲线");
            }
            Curve::default()
        }
    }
}

fn paper_kind(name: &str) -> Option<PaperKind> {
    Some(match name {
        "texture_4" | "fibre" => PaperKind::Fibre,
        "texture_10" | "graphite" => PaperKind::Graphite,
        "texture_11" | "paper" => PaperKind::Paper,
        "brush_texture_rough_rock" | "rock" => PaperKind::Rock,
        "brush_texture_smooth_metal" | "metal" => PaperKind::Metal,
        _ => return None,
    })
}

fn paper_blend(name: &str) -> Option<PaperBlend> {
    Some(match name {
        "" | "multiply" => PaperBlend::Multiply,
        "height" => PaperBlend::Height,
        "subtract" => PaperBlend::Subtract,
        "burn" => PaperBlend::Burn,
        "contrast" => PaperBlend::Contrast,
        "light" => PaperBlend::Light,
        _ => return None,
    })
}

fn dynamics(raw: &Value, painter: bool, preset: &mut Preset) -> Dynamics {
    let mut read = |property: &str, input: &str, output: &str| {
        let source = if !painter {
            &raw["dynamics"][property]
        } else if input == "stroke" {
            let s = &raw["stroke-properties"];
            if !flag(s, &format!("has-{output}-profile")) {
                return Curve::default();
            }
            &s[format!("{output}-profile")]
        } else {
            let d = &raw["dynamics-properties"];
            if !flag(d, &format!("{input} - effects {output}")) {
                return Curve::default();
            }
            &d[format!("{input} profile - {output}")]
        };
        if !painter && source.is_null() {
            return Curve::default();
        }
        profile(source).unwrap_or_else(|| {
            preset.warn("已忽略无效的动态曲线");
            Curve::default()
        })
    };
    Dynamics {
        size: read("size", "pressure", "size"),
        flow: read("flow", "pressure", "flow"),
        tilt_size: read("tiltSize", "tilt", "size"),
        tilt_flow: read("tiltFlow", "tilt", "flow"),
        tilt_scatter: read("tiltScatter", "tilt", "scatter"),
        velocity_flow: read("velocityFlow", "velocity", "flow"),
        texture: read("texture", "pressure", "texture"),
        velocity_texture: read("velocityTexture", "velocity", "texture"),
        tilt_texture: read("tiltTexture", "tilt", "texture"),
        stroke_size: read("strokeSize", "stroke", "size"),
        stroke_flow: read("strokeFlow", "stroke", "flow"),
        velocity_size: read("velocitySize", "velocity", "size"),
        pressure_scatter: read("pressureScatter", "pressure", "scatter"),
        velocity_scatter: read("velocityScatter", "velocity", "scatter"),
        dilution: read("dilution", "pressure", "dilution"),
        tilt_dilution: read("tiltDilution", "tilt", "dilution"),
        velocity_dilution: read("velocityDilution", "velocity", "dilution"),
        head_depth: read("headDepth", "pressure", "head depth"),
        tilt_head_depth: read("tiltHeadDepth", "tilt", "head depth"),
        velocity_head_depth: read("velocityHeadDepth", "velocity", "head depth"),
    }
}

fn import_streams(brush: &mut Brush, painter: bool) {
    brush.controls.painter_stamps = painter && brush.painter_stamp_drivers();
    // Preserve the source brush itself when switching back from smudge.
    // Native archives and actions that already store a frozen brush skip
    // this conversion and retain their original sampling decisions.
    brush.controls.neutral_smudge = brush.wetness > 0. || brush.hue_jitter > 0.;
    // No change to native archives or explicitly selected samplers. Only
    // retain an automatic choice when there is a roll that can be seen.
    brush.controls.match_sampler_random =
        matches!(brush.sampling, Sampling::Legacy | Sampling::LegacyPainter)
        && (brush.size_jitter > 0. || brush.angle_jitter > 0. || brush.hue_jitter > 0.
            || brush.scatter > 0. || !brush.dynamics.tilt_scatter.0.is_empty());
}

fn painter_sampling(brush: &Brush, source_effect: bool) -> Sampling {
    if source_effect || brush.painter_effects() {
        Sampling::Native
    } else {
        // An enabled but idle painter uses classic steps on an 8-bit layer
        // and precise professional steps on a 16-bit layer. Evaluate flat
        // deposition later: the eraser may have a different tool flow.
        Sampling::LegacyPainter
    }
}

pub(crate) fn painter(
    raw: &Value,
    budget: &mut Budget,
    mut lookup: impl FnMut(&crate::archive::AssetRef<'_>, Use, bool, &mut Budget) -> Parse<Option<Texture>>,
) -> Parse<Preset> {
    let head = &raw["head-properties"];
    let source = &raw["source-properties"];
    let stroke = &raw["stroke-properties"];
    let jitter = &raw["jitter-properties"];
    let texture = &raw["texture-properties"];
    let mix = &raw["blend-properties"];
    let bleed = &raw["bleed-properties"];
    if ![head, source, stroke, &raw["dynamics-properties"]]
        .iter()
        .all(|v| v.is_object())
    {
        return Err("PRBR 缺少必要的参数分区".into());
    }

    let [paint, erase, blend] = ["paint", "erase", "blend"].map(|kind| prbr::tool(raw, kind));
    let (opacity, flow) = prbr::paint(raw);
    let mut preset = Preset::new(text(raw, "display-name"), Brush::default());
    preset.prbr_tools = Some(Box::new([paint.into(), erase.into(), blend.into()]));
    // A PRBR blend-property controls wet paint pickup. The independent
    // smudge tool starts with its own 50% pull setting and global gain.
    preset.smudge_drag = Some(0.5);
    if stroke.get("erase-size").is_some() || stroke.get("erase-opacity").is_some() {
        preset.eraser = Some(erase);
    }
    if stroke.get("blend-size").is_some() || stroke.get("blend-opacity").is_some() {
        preset.smudge = Some(blend);
    }
    let curves = dynamics(raw, true, &mut preset);
    let head_name = text(source, "head");
    let paper_name = text(source, "stroke texture");
    let custom = text(source, "custom-head");
    let paper = text(source, "custom-stroke texture");
    let tip_path = prbr::asset(head_name, custom)?;
    let paper_path = prbr::asset(paper_name, paper)?;
    let mut brush = Brush {
        size: paint.size,
        opacity,
        flow,
        flat_deposit:n(head,"style",0.)==1.,
        contact:Contact::Legacy,
        hardness: prbr::hardness(head),
        spacing: prbr::spacing(head),
        stabilization: prbr::stabilization(stroke),
        minimum_size: 0.0,
        pressure_size: !curves.size.0.is_empty(),
        pressure_opacity: !curves.flow.0.is_empty(),
        tilt: !curves.tilt_size.0.is_empty()
            || !curves.tilt_flow.0.is_empty()
            || !curves.tilt_scatter.0.is_empty(),
        profile_span: if curves.stroke_flow.0.is_empty() && curves.stroke_size.0.is_empty() {
            0.0
        } else {
            3.0
        },
        head_depth: unit(head, "depth", 0.0),
        pickup_blur: unit(mix, "strength", 0.2),
        dynamics: curves,
        follow_direction: flag(head, "use-trajectory"),
        rotation: n(head, "rotation", 0.0),
        tilt_offset: n(&raw["dynamics-properties"], "tilt - offset", 0.0),
        angle: prbr::angle(head, true),
        scatter: prbr::scatter(jitter),
        size_jitter: unit(jitter, "size", 0.0),
        angle_jitter: prbr::jitter(jitter, "angle"),
        hue_jitter: prbr::jitter(jitter, "color-hue"),
        saturation_jitter: unit(jitter, "color-saturation", 0.0),
        value_jitter: unit(jitter, "color-brightness", 0.0),
        flow_jitter: unit(jitter, "flow", 0.0),
        start_hue_jitter: PI * unit(jitter, "color-start hue", 0.0),
        start_saturation_jitter: unit(jitter, "color-start saturation", 0.0),
        start_value_jitter: unit(jitter, "color-start brightness", 0.0),
        start_angle_jitter: PI * unit(jitter, "start-angle", 0.0),
        dryout: unit(bleed, "bleed-dryout", 0.0),
        bleed_spread: unit(bleed, "bleed-rate", 0.0),
        bleed_glaze: unit(bleed, "bleed-glaze", 0.0),
        wetness: if flag(mix, "mix-wet") {
            prbr::wetness(mix)
        } else {
            0.0
        },
        color_pickup: unit(mix, "mix-in", 0.0),
        wet_alpha: flag(mix, "mix-wet"),
        dilution: unit(mix, "mix-in dilution", 0.0),
        drag: unit(mix, "smudge-amount", 0.5),
        smudge_strength: SMUDGE_POWER as f32,
        texture_scale: prbr::scale(texture),
        texture_angle: prbr::angle(texture, false),
        ..Default::default()
    };
    brush.tip = match tip_path {
        Some(path) => lookup(&path, Use::Head, false, budget)?,
        None => None,
    };
    let mut graphite = false;
    if brush.tip.is_none() {
        if !custom.is_empty() {
            return Err("缺少 PRBR 自定笔尖".into());
        }
        let symbol = head_name.rsplit('/').next().unwrap_or_default();
        let mut approximated = true;
        match symbol {
            "brush_head_flat_oval" => {
                brush.ratio = 0.38;
                // This specific legacy symbol served both ovals and
                // pencils. It is the only ambiguous source identifier.
                graphite = text(raw, "display-name").contains("Pencil");
                if graphite { brush.shape = Program::FinePencil.shape(); }
            }
            "head_copic_flat" => {
                brush.ratio = 0.52;
                let warped = n(texture, "style", 0.) == 2.;
                brush.shape = (if warped { Program::StreakMarker } else { Program::Marker }).shape();
            }
            "brush_head_proko_pencil" => {
                brush.shape = Program::Pencil.shape();
                brush.ratio = 0.58;
            }
            "head_charcoal_fine" => brush.shape = Program::Charcoal.shape(),
            "head_charcoal_cloudy" => {
                brush.shape = Program::CloudCharcoal.shape();
                brush.ratio = 0.9;
            }
            "head_ink_bleed" => {
                brush.shape = Program::InkWash.shape();
                // This wash amount belongs to the synthetic head. An
                // explicit wet mixer already has an authored reservoir,
                // including when the dilution control was set to zero.
                if !brush.wet_alpha || !mix["mix-in dilution"].is_number() {
                    brush.wetness = 0.63;
                }
            }
            "brush_head_charcoal_square" => {
                brush.shape = Program::SquareCharcoal.shape();
                brush.ratio = 0.77;
            }
            "" => approximated = false,
            _ => {
                approximated = false;
                preset.warn("缺少来源内置笔尖，按圆头参数近似");
            }
        }
        if approximated {
            preset.warn("来源内置笔尖由本机形状参数近似");
        }
    }
    // The transient pigment fraction in the old painter used the capped
    // sum of these two controls before applying the dynamic dilution.
    brush.wetness = (brush.wetness + unit(bleed, "bleed-mix", 0.0)).min(1.0);
    let paper_ref = if paper.is_empty() { paper_name } else { paper };
    let curve = paper_profile(&source["stroke texture - profile"], &mut preset);
    let invert = flag(texture, "invert");
    // Preserve the old decoded polarity for a plain sampled texture. For
    // shaped paper the response is evaluated before material inversion.
    let builtin = prbr::android_resource(paper_name);
    brush.texture = match paper_path {
        Some(path) => lookup(&path, Use::Paper, invert && curve.0.is_empty(), budget)?,
        None => None,
    };
    let kind = if paper.is_empty() && brush.texture.is_none() {
        // The ambiguous pencil symbol supplies a fallback sheet only.
        // Never let a display name erase an explicit paper assignment.
        if graphite && paper_name.is_empty() {
            Some(PaperKind::Graphite)
        } else {
            paper_kind(builtin.unwrap_or_else(|| paper_name.rsplit('/').next().unwrap_or_default()))
        }
    } else { None };
    let procedural_paper = kind.is_some();
    if procedural_paper || (brush.texture.is_some() && !curve.0.is_empty()) {
        brush.controls.paper_recipe = Some(PaperRecipe {
            source: kind, profile: curve, ..Default::default()
        });
    }
    if brush.has_paper_source() {
        brush.texture_strength = prbr::strength(texture);
        brush.paper=Some(Paper{depth:unit(texture,"pressure",0.5),stretch:n(texture,"stretch",1.)});
        let mapping = match texture["style"].as_f64() {
            Some(value) if value == 1. => PaperMapping::Rotate,
            Some(value) if value == 2. => PaperMapping::Warp,
            Some(value) if value != 0. => {
                preset.warn("无法识别的纸纹映射方式，已按固定纸面处理");
                PaperMapping::Fixed
            }
            _ => PaperMapping::Fixed,
        };
        let motion = PaperMotion {
            mapping,
            relative: flag(texture, "scale-size"),
            phase: unit(jitter, "texture-start-position", 0.),
            angle: unit(jitter, "texture-angle", 0.),
            scale: unit(jitter, "texture-scale", 0.),
            offset: unit(jitter, "texture-position", 0.),
        };
        brush.controls.paper_motion = (motion != PaperMotion::default()).then_some(motion);
        let surface = PaperSurface {
            softness: unit(texture, "softness", 0.),
            structure: unit(texture, "structure", 0.),
            invert: invert && brush.controls.paper_recipe.is_some(),
        };
        brush.controls.paper_surface = (surface != PaperSurface::default()).then_some(surface);
        let gradation = unit(&raw["dynamics-properties"], "tilt - gradation", 0.);
        brush.controls.paper_gradation = (gradation > 0.).then_some(gradation);
    } else if !paper_ref.is_empty() {
        preset.warn("未找到内嵌纸纹，已停用该纹理");
    }
    if flag(mix, "mix-wet") {
        preset.warn("颜料扩散以本机湿混色近似");
    }
    brush.controls.wet_edges = wet_edges(unit(stroke, "wet-edges", 0.), 0.12);
    brush.controls.head_profile = head_profile(&source["head - profile"], &mut preset);
    brush.controls.deposition = deposition(stroke, "glaze-strokes");
    brush.controls.pigment = pigment("",unit(stroke,"blendmode-intensity",1.),&stroke["blendmode"]);
    let source_effect = procedural_paper
        || (brush.rotation != 0. && (brush.grain > 0. || head_name.ends_with("head_ink_bleed")))
        || ["adhesion","glaze-strokes","wet-edges"].iter().any(|key|unit(stroke,key,0.)>0.)
        || unit(bleed,"bleed-mix",0.)>0.;
    brush.sampling = painter_sampling(&brush,source_effect);
    import_streams(&mut brush,true);
    preset.brush = brush;
    Ok(preset)
}

pub(crate) fn legacy(
    bytes: &[u8],
    require_signature: bool,
    budget: &mut Budget,
    batch: &mut Batch,
) -> Parse<()> {
    if bytes.len()
        > if require_signature {
            6_500_000
        } else if MOBILE {
            28 * MIB
        } else {
            74 * MIB
        }
    {
        return Err("笔刷配置文件过大，请拆分后导入".into());
    }
    let root = json(bytes, budget)?;
    let items = if text(&root, "format") == "MouseDrawBrush/1" && root["brush"].is_object() {
        std::slice::from_ref(&root["brush"])
    } else if require_signature || root.get("format").is_some() {
        return Err("仅接受 MouseDrawBrush/1 工程库笔刷".into());
    } else if let Some(group) = root.as_array() {
        group.as_slice()
    } else {
        std::slice::from_ref(&root)
    };
    for item in items {
        budget.candidate()?;
        if item.get("head-properties").is_some() {
            batch.add(painter(item, budget, |_, _, _, _| Ok(None)))?;
        } else {
            batch.add(mouse(item, budget))?;
        }
    }
    Ok(())
}

pub(crate) fn mouse(raw: &Value, budget: &mut Budget) -> Parse<Preset> {
    read_mouse(raw, budget, false)
}

fn bundle_shape(v: &Value) -> Option<BundleShape> {
    use BundleShape::*;
    Some(match text(v, "shape") {
        "round point" => RoundPoint,
        "round blunt" => RoundBlunt,
        "round curve" => RoundCurve,
        "round angle" => RoundAngle,
        "round fan" => RoundFan,
        "flat point" => FlatPoint,
        "flat blunt" => FlatBlunt,
        "flat curve" => FlatCurve,
        "flat angle" => FlatAngle,
        "flat fan" => FlatFan,
        _ => return None,
    })
}

const FIBERS: [&str; 5] = ["density", "length", "clumping", "thickness", "stiffness"];

fn program(raw: &Value, kind: &str) -> Option<Program> {
    let fibers = &raw["fibers"];
    if kind == "bristle" && fibers.is_object() {
        let shape = bundle_shape(fibers).unwrap_or_default();
        let defaults = Bristles::default().values();
        let values = std::array::from_fn(|i| unit(fibers, FIBERS[i], defaults[i]));
        return Some(Program::Bundle(Bristles::new(shape, values)));
    }
    let painter = &raw["painter"];
    if flag(painter, "enabled") {
        // Old editable shelves retain the original source identifier even
        // when the head was subsequently changed. Require both to match.
        let source = text(raw, "sourceTip").rsplit('/').next().unwrap_or_default();
        let material = match (kind, source) {
            ("grain", "brush_head_proko_pencil") => Some(Program::Pencil),
            ("grain", "brush_head_flat_oval") => Some(Program::FinePencil),
            ("chalk", "head_charcoal_fine") => Some(Program::Charcoal),
            ("chalk", "head_charcoal_cloudy") => Some(Program::CloudCharcoal),
            ("pastel", "brush_head_charcoal_square") => Some(Program::SquareCharcoal),
            ("water", "head_ink_bleed") => Some(Program::InkWash),
            ("flat", "head_copic_flat") if text(painter, "mapping") == "warp" => Some(Program::StreakMarker),
            ("flat", "head_copic_flat") => Some(Program::Marker),
            _ => None,
        };
        if material.is_some() { return material; }
    }
    Some(match kind {
        "grain" => Program::Grain,
        "chalk" => Program::Chalk,
        "flat" => Program::Flat,
        "pastel" => Program::Pastel,
        "bristle" => Program::Bristle,
        "water" => Program::Water,
        "star" => Program::Star,
        "ring" => Program::Ring,
        "leaf" => Program::Leaf,
        "spray" => Program::Spray,
        _ => return None,
    })
}

pub(crate) fn parameter_only(raw: &Value) -> bool {
    let sequence = &raw["sequence"];
    let dual = &raw["advanced"]["dual"];
    let shape = &raw["painter"]["profile"];
    let fibers = &raw["fibers"];
    let custom = text(raw, "tip") == "bristle"
        || (flag(&raw["advanced"], "enabled") && flag(dual, "enabled") && text(dual, "tip") == "bristle");
    let empty = |v: &Value| v.is_null() || v.as_str().is_some_and(str::is_empty);
    let known = |v: &Value| {
        let kind = text(v, "tip");
        (v["tip"].is_null() || v["tip"].is_string())
            && (matches!(kind, "" | "round" | "square" | "pixel") || program(raw, kind).is_some())
    };
    raw.is_object()
        && known(raw) && known(dual)
        && (!custom || fibers.is_null() || (fibers.is_object()
            && (fibers["shape"].is_null() || bundle_shape(fibers).is_some())
            && FIBERS.iter().all(|k| fibers[*k].is_null() || fibers[*k].is_number())))
        && (raw["paper"].is_null() || raw["paper"].is_string())
        && (matches!(text(raw,"paper"),"" | "none") || paper_kind(text(raw,"paper")).is_some())
        && (matches!(text(raw,"paper"),"" | "none")
            || raw["profile"].is_null() || raw["profile"].as_array().is_some_and(Vec::is_empty)
            || profile(&raw["profile"]).is_some())
        && (matches!(text(raw,"paper"),"" | "none")
            || !flag(&raw["advanced"],"enabled") || !flag(&raw["advanced"]["texture"],"enabled")
            || paper_blend(text(&raw["advanced"]["texture"],"mode")).is_some())
        && !flag(&raw["ribbon"], "enabled")
        && (!flag(&raw["painter"], "enabled") || shape.is_null()
            || shape.as_array().is_some_and(Vec::is_empty) || profile(shape).is_some())
        && (sequence.is_null() || sequence.is_object())
        && (sequence["images"].is_null() || sequence["images"].as_array().is_some_and(Vec::is_empty))
        && ["sample", "paperSample", "dualSample", "file", "path", "url", "texture"]
            .iter().all(|key| empty(&raw[*key]))
        && ["sample", "path", "url", "file"].iter().all(|key| empty(&dual[*key]))
}

pub(crate) fn parameters(raw: &Value) -> Parse<Brush> {
    if !parameter_only(raw) {
        return Err("动作需要无图像和文件引用的程序笔刷".into());
    }
    let mut budget = Budget {
        expanded: 0,
        records: 0,
        files: 0,
        pixels: 0,
        ..Budget::default()
    };
    let brush = read_mouse(raw, &mut budget, true)?.brush;
    if brush.tip.is_some() || brush.texture.is_some() || brush.sequence.is_some()
        || brush.dual.as_ref().is_some_and(|dual| dual.tip.is_some()) {
        return Err("笔画中存在图像资源".into());
    }
    Ok(brush.normalized())
}

fn read_mouse(raw: &Value, budget: &mut Budget, parameters: bool) -> Parse<Preset> {
    let label = if parameters {
        "动作笔画".to_owned()
    } else {
        title(text(raw, "name")).ok_or("缺少有效的笔刷名称")?
    };
    let kind = text(raw, "tip");
    let kind = if parameters && kind.is_empty() { "round" } else { kind };
    let mut preset = Preset::new(&label, Brush::default());
    preset.group = title(text(raw, "category"));
    // Sparse 0.10 records inherited the G pen before validation. Explicit
    // zeroes and disabled options must win over those historical defaults.
    let inherited = |key: &str, initial: f32, invalid: f32| {
        if raw.get(key).is_none() { initial } else { n(raw, key, invalid) }
    };
    let mut b = Brush {
        size: inherited("size", 14., 15.).clamp(1., 1200.),
        contact: Contact::Legacy,
        opacity: unit(raw, "opacity", 1.0),
        flow: unit(raw, "flow", 1.0).max(0.001),
        hardness: unit(raw, "hardness", 1.0),
        spacing: inherited("spacing", 0.085, 0.1),
        ratio: n(raw, "ratio", 1.0).clamp(0.02, 1.),
        angle: n(raw, "angle", 0.0).clamp(-180., 180.).to_radians(),
        follow_direction: flag(raw, "follow"),
        pressure_size: raw.get("pressureSize").is_none() || flag(raw, "pressureSize"),
        pressure_opacity: flag(raw, "pressureOpacity"),
        tilt: flag(raw, "tilt"),
        minimum_size: inherited("minSize", 0.06, 0.).clamp(0., 1.),
        pressure_curve: n(raw, "curve", 1.0).clamp(0.2, 3.),
        stabilization: inherited("smoothing", 0.32, 0.).clamp(0., 1.),
        scatter: n(raw, "scatter", 0.0),
        count: n(raw, "count", 1.0).round().clamp(1.0, 8.0) as u32,
        size_jitter: unit(raw, "sizeJitter", 0.0),
        angle_jitter: n(raw, "angleJitter", 0.0).to_radians(),
        hue_jitter: n(raw, "hueJitter", 0.0).to_radians(),
        wetness: unit(raw, "wet", 0.0),
        dynamics: dynamics(raw, false, &mut preset),
        texture_scale: n(raw, "paperScale", 1.0),
        texture_angle: n(raw, "paperAngle", 0.0).to_radians(),
        ..Default::default()
    };
    match kind {
        "sample" => {
            b.tip = Some(mask::tip(
                text(raw, "sample"),
                flag(raw, "sampleColor"),
                budget,
            )?);
        }
        "round" => {}
        "square" => b.shape = TipShape::Rectangle,
        "pixel" => b.shape = TipShape::Pixel,
        _ => {
            let Some(head) = program(raw, kind) else {
                return Err("未知的 MouseDraw 笔尖类型".into());
            };
            b.shape = head.shape();
            if matches!(head, Program::Bundle(_)) && !raw["fibers"]["shape"].is_null()
                && bundle_shape(&raw["fibers"]).is_none() {
                preset.warn("未识别的毛束形状按扁钝毛束处理");
            }
            // Water is a footprint, not an implicit pigment reservoir.
            // Likewise discrete spray droplets never enable a timed gun.
        }
    }
    let advanced = &raw["advanced"];
    if kind == "sample" && !raw["ribbon"].is_null() {
        let ribbon = &raw["ribbon"];
        let count = 1 + raw["sequence"]["images"].as_array().map_or(0, Vec::len);
        let ratios = ribbon["aspect"].as_array()
            .filter(|v| v.len() == count && count <= 24)
            .ok_or("丝带图案数量与笔尖不一致")?;
        let mut aspect = Vec::with_capacity(count);
        for item in ratios {
            let value = item.as_f64().filter(|v| (0.03..=64.).contains(v))
                .ok_or("丝带图像比例无效")?;
            aspect.push(value as f32);
        }
        let scale = ribbon["scale"].as_f64().ok_or("丝带图案长度无效")?.clamp(0.1, 8.) as f32;
        let enabled = ribbon["enabled"] != false;
        let shape = &advanced["shape"];
        let flip = enabled && flag(advanced, "enabled") && flag(shape, "enabled");
        b.controls.ribbon = Some(mousedraw_ink::Ribbon {
            enabled, aspect, scale, stable_width: enabled, flip_x: flip && flag(shape, "flipX"),
            flip_y: flip && flag(shape, "flipY"),
        });
    }
    let tex = &advanced["texture"];
    let painter = &raw["painter"];
    let tex_on = flag(advanced, "enabled") && flag(tex, "enabled");
    let tex_invert = tex_on && flag(tex,"invert");
    let painter_invert = flag(painter,"enabled") && flag(painter,"invert");
    let depth = if tex_on { controls(&tex["depth"],0.08) } else { Vec::new() };
    let per_tip = tex_on && (flag(tex,"perTip") ||
        depth.iter().any(|v|v.source!=InputSource::Off||v.jitter>0.));
    let material = flag(painter, "enabled") && !flag(painter,"fill") && !per_tip;
    let name = text(raw,"paper");
    let mut recipe = PaperRecipe { source: paper_kind(name), ..Default::default() };
    let tip_noise = tex_on && matches!(name,""|"none") && unit(tex,"noise",0.) > 0.;
    if tip_noise {
        recipe.source = Some(PaperKind::TipNoise);
        recipe.noise = unit(tex,"noise",0.);
    } else if recipe.source.is_some() || name == "sample" {
        recipe.profile = paper_profile(&raw["profile"], &mut preset);
        recipe.after_stroke = !flag(painter, "enabled") && !per_tip;
        if !material { recipe.stretch = n(raw,"paperStretch",1.).clamp(0.1,24.); }
        if tex_on {
            recipe.mode = paper_blend(text(tex,"mode")).unwrap_or_else(|| {
                preset.warn("无法识别的纸纹混合模式，已采用正片叠底");
                PaperBlend::Multiply
            });
            recipe.noise = unit(tex,"noise",0.);
            recipe.brightness = n(tex,"brightness",0.).clamp(-1.,1.);
            recipe.contrast = n(tex,"contrast",0.).clamp(-1.,1.);
        }
    }
    if (per_tip || tip_noise) && (recipe.source.is_some() || name=="sample") {
        let shape = &advanced["shape"];
        recipe.per_tip = true;
        recipe.flip_x = flag(shape,"enabled") && flag(shape,"flipX");
        recipe.flip_y = flag(shape,"enabled") && flag(shape,"flipY");
        recipe.depth = depth;
    }
    let fixed_overlay = recipe.after_stroke;
    let deferred = recipe != PaperRecipe::default();
    if deferred {
        recipe.invert = !tip_noise && (tex_invert ^ (!material && painter_invert));
        b.controls.paper_recipe = Some(recipe);
    }
    match text(raw, "paper") {
        "sample" => {
            let baked = !deferred && (tex_invert ^ painter_invert);
            b.texture = Some(mask::inline(text(raw, "paperSample"), baked, budget)?);
            b.texture_strength = unit(raw, "paperStrength", if fixed_overlay {0.66} else {0.65});
        }
        "" | "none" if tip_noise => { b.texture_strength = 1.; }
        "" | "none" => {}
        _ if deferred => {
            b.texture_strength = unit(raw, "paperStrength", 0.66);
        }
        _ => {
            b.grain = b.grain.max(unit(raw, "paperStrength", 0.65));
            preset.warn("程序化纸纹按本机颗粒模型近似");
        }
    }
    preset.prbr_tools = prbr::saved(painter);
    if flag(painter, "enabled") {
        b.controls.head_profile = head_profile(&painter["profile"], &mut preset);
        let mode = text(painter,"pigment");
        b.controls.pigment = pigment(mode,unit(painter,"blendIntensity",1.),&raw["inputMethod"]);
        if !matches!(mode,""|"source-over"|"normal") && b.ink_mode() == Default::default()
            && b.controls.pigment.is_none_or(|p| p.mode == mousedraw_ink::blend::Blend::Normal)
        {
            if parameters { return Err("无法回放未知的颜料混合模式".into()); }
            preset.warn("未识别的颜料混合模式，已保留工具栏设置");
        }
        b.controls.deposition = deposition(painter, "glaze");
        b.controls.wet_edges = wet_edges(unit(painter, "wetEdges", 0.), 0.12);
        b.flat_deposit=text(painter,"deposit")=="flat";
        if b.has_paper_source() && material && !tip_noise {
            b.paper=Some(Paper{depth:unit(raw,"textureDepth",0.5),stretch:n(raw,"paperStretch",1.)});
            let motion = PaperMotion {
                mapping: match text(painter, "mapping") {
                    "rotate" => PaperMapping::Rotate,
                    "warp" => PaperMapping::Warp,
                    _ => PaperMapping::Fixed,
                },
                relative: flag(painter, "relative"),
                phase: unit(painter, "phase", 0.),
                angle: unit(painter, "textureAngle", 0.),
                scale: unit(painter, "textureScale", 0.),
                offset: unit(painter, "textureOffset", 0.),
            };
            b.controls.paper_motion = (motion != PaperMotion::default()).then_some(motion);
            let surface = PaperSurface {
                softness: unit(painter, "softness", 0.),
                structure: unit(painter, "structure", 0.),
                invert: deferred && painter_invert,
            };
            b.controls.paper_surface = (surface != PaperSurface::default()).then_some(surface);
            let gradation = unit(painter, "gradation", 0.);
            b.controls.paper_gradation = (gradation > 0.).then_some(gradation);
        }
        b.profile_span = n(painter, "profileSpan", 0.0);
        b.rotation = n(painter, "rotation", 0.0);
        b.tilt_offset = n(painter, "tiltOffset", 0.0);
        b.start_hue_jitter = PI * unit(painter, "hueStart", 0.0);
        b.start_saturation_jitter = unit(painter, "saturationStart", 0.0);
        b.start_value_jitter = unit(painter, "valueStart", 0.0);
        b.start_angle_jitter = PI * unit(painter, "angleStart", 0.0);
        b.dryout = unit(painter, "fade", 0.0);
        b.bleed_spread = unit(painter, "spread", 0.0);
        b.bleed_glaze = unit(painter, "bleedGlaze", 0.0);
        b.wetness = (b.wetness + unit(painter, "bleedMix", 0.0)).min(1.0);
        b.head_depth = unit(painter, "depth", 0.0);
        b.color_pickup = unit(painter, "mix", 0.0);
        b.wet_alpha = flag(painter, "wet");
        b.dilution = unit(painter, "dilution", b.dilution);
        b.drag = unit(painter, "pull", 0.5);
        b.pickup_blur = unit(painter, "blur", 0.2);
        b.flow_jitter = unit(painter, "flowJitter", 0.0);
        b.saturation_jitter = unit(painter, "saturation", 0.0);
        b.value_jitter = unit(painter, "value", 0.0);
        let tool = |s: &Value| {
            s.is_object().then(|| {
                tool_values(
                    n(s, "size", b.size),
                    unit(s, "opacity", b.opacity),
                    unit(s, "flow", b.flow),
                )
            })
        };
        preset.eraser = tool(&painter["tools"]["erase"]);
        preset.smudge = tool(&painter["tools"]["blend"]);
        b.controls.closed_fill = flag(painter, "fill");
    }
    let smear = &raw["smear"];
    preset.smudge_drag = Some(unit(smear, "pull", 0.5));
    b.smudge_strength = SMUDGE_POWER as f32;
    b.set_smudge_flow(unit(smear, "flow", 1.));
    if smear.is_object() {
        b.smudge_blur = unit(smear, "blur", 0.0);
        b.sample_lower = flag(smear, "lower");
    }
    if flag(advanced, "enabled") {
        advanced_settings(&mut b, raw, &mut preset, budget)?;
    }
    // The desktop width and scatter multipliers require a live painter,
    // even if an unrelated section selects its advanced renderer.
    if !flag(painter, "enabled") {
        preset.inactive_material = crate::InactiveMaterial::take(&mut b.dynamics);
    }
    if kind == "sample" {
        sequence(&mut b, raw, budget)?;
    }
    // The outer "enabled" bit alone did not select the advanced walker:
    // a plain pen could have an entirely inactive settings object.
    let sections = ["shape", "transfer", "scatter", "texture", "dual", "paint",
        "color", "taper", "inputs"];
    let enabled = flag(advanced, "enabled")
        && sections.iter().any(|key| flag(&advanced[*key], "enabled"));
    b.sampling = if enabled || b.sequence.is_some()
        || (kind == "sample" && (flag(raw, "sampleColor") || b.has_ribbon()))
    {
        Sampling::Native
    } else if flag(painter, "enabled") {
        let source_effect = flag(painter,"fill")
            || !matches!(text(raw,"paper"), "" | "none")
            || (b.rotation != 0. && kind != "round")
            || ["adhesion","glaze","wetEdges","bleedMix"].iter().any(|key|unit(painter,key,0.)>0.);
        painter_sampling(&b,source_effect)
    } else if painter.is_object() {
        // An explicit compatibility selection keeps classic interpolation
        // even when painting into a high-depth layer.
        Sampling::Classic
    } else {
        Sampling::Legacy
    };
    b.classic_random = matches!(b.sampling, Sampling::Classic | Sampling::Legacy);
    import_streams(&mut b,flag(painter,"enabled"));
    // Older advanced tips without the painter model transported colour
    // at the scattered contact, not the centre of the particle group.
    b.controls.contact_wash = b.sampling == Sampling::Native
        && b.wetness > 0. && !flag(painter,"enabled");
    // Old JSON keeps the authored curve even with its checkbox off.
    // An omitted flag remains compatible with curve-only presets.
    let mut inactive=super::InactivePressure::default();
    if raw["pressureSize"]==false {
        inactive.size=std::mem::take(&mut b.dynamics.size);
    }
    if raw["pressureOpacity"]==false {
        inactive.flow=std::mem::take(&mut b.dynamics.flow);
    }
    if !inactive.size.0.is_empty() || !inactive.flow.0.is_empty() {
        preset.inactive_pressure=Some(inactive.normalized());
    }
    preset.brush = b;
    Ok(preset)
}

fn sequence(brush: &mut Brush, raw: &Value, budget: &mut Budget) -> Parse<()> {
    let sequence = &raw["sequence"];
    if sequence.is_null() || sequence["enabled"] == false {
        return Ok(());
    }
    let frames = sequence["images"]
        .as_array()
        .ok_or("序列笔尖缺少图像列表")?;
    if frames.is_empty() {
        return Ok(());
    }
    if frames.len() >= 24 {
        return Err("序列笔尖最多支持 24 张图像".into());
    }
    let shape = &raw["advanced"]["shape"];
    let enabled = !brush.has_ribbon() && flag(&raw["advanced"], "enabled") && flag(shape, "enabled");
    let (x, y) = (
        enabled && flag(shape, "flipX"),
        enabled && flag(shape, "flipY"),
    );
    let mut tips = vec![brush.tip.take().ok_or("缺少首个序列笔尖")?];
    for frame in frames {
        let data = frame.as_str().ok_or("序列笔尖图像格式无效")?;
        let tip = mask::tip(data, flag(raw, "sampleColor"), budget)?;
        tips.push(mask::flip(&tip, x, y, budget)?);
    }
    let mode = match text(sequence, "mode") {
        "bounce" => SequenceMode::Bounce,
        "random" => SequenceMode::Random,
        "shuffle" => SequenceMode::Shuffle,
        "pressure" => SequenceMode::Pressure,
        "tilt" => SequenceMode::Tilt,
        "speed" => SequenceMode::Speed,
        _ => SequenceMode::Cycle,
    };
    let repeat = n(sequence, "hold", 1.0).round().clamp(1.0, 128.0) as u32;
    brush.sequence = Some(TipSequence { tips, mode, repeat });
    Ok(())
}

fn source(kind: &str) -> InputSource {
    match kind {
        "pressure" => InputSource::Pressure,
        "tilt" => InputSource::Tilt,
        "speed" => InputSource::Speed,
        "fade" => InputSource::Fade,
        "progress" => InputSource::Progress,
        _ => InputSource::Off,
    }
}

/// A channel may have a main source and up to two extra independent
/// multipliers. Do not follow additional nested extras in an imported file.
fn controls(raw: &Value, minimum: f32) -> Vec<Driver> {
    let mut result = Vec::new();
    let mut add = |input: &Value, default_min: f32, primary: bool| {
        let source = source(text(input, "source"));
        let jitter = unit(input, "jitter", 0.0);
        if primary || source != InputSource::Off || jitter > 0.0 {
            result.push(Driver {
                source,
                minimum: unit(input, "minimum", default_min),
                invert: flag(input, "invert"),
                jitter,
                curve: profile(&input["curve"]).unwrap_or_default(),
            });
        }
    };
    // An inactive primary plus active extras still inherits the original
    // pressure response. Preserve that slot until channel normalization.
    add(raw, minimum, true);
    if let Some(extra) = raw["extra"].as_array() {
        for item in extra.iter().take(2) {
            add(item, 0.0, false);
        }
    }
    result
}

fn advanced_settings(
    b: &mut Brush,
    raw: &Value,
    preset: &mut Preset,
    budget: &mut Budget,
) -> Parse<()> {
    let a = &raw["advanced"];
    let shape = &a["shape"];
    let dual = &a["dual"];
    // Both orientations are specified relative to the original resource.
    // Reusing the already-flipped primary would mirror some tips twice.
    let original = if flag(dual, "enabled") && text(dual, "tip") == "sample" {
        b.tip.clone()
    } else { None };
    if flag(shape, "enabled") {
        if let TipShape::Procedural { flip_x, flip_y, .. } = &mut b.shape {
            *flip_x = flag(shape, "flipX");
            *flip_y = flag(shape, "flipY");
        }
        b.projection = flag(shape, "projection");
        b.controls.mirror_jitter = [flag(shape, "jitterX"), flag(shape, "jitterY")];
        b.controls.roundness = controls(&shape["roundness"], 0.25);
        b.controls.spacing = controls(&shape["spacing"], 0.2);
        b.controls.angle_range = n(shape, "range", 180.0).to_radians();
        b.controls.size = controls(&shape["size"], 0.08);
        match text(shape, "angle") {
            "direction" => {
                b.follow_direction = true;
                b.controls.force_direction = true;
            }
            "stylus" => b.follow_azimuth = true,
            "initial" => b.follow_initial = true,
            input if source(input) != InputSource::Off => b.controls.angle = source(input),
            "" | "base" => {}
            _ => preset.warn("角度动态仅保留基础角度"),
        }
        if !b.has_ribbon() && (flag(shape, "flipX") || flag(shape, "flipY"))
            && let Some(tip) = b.tip.take()
        {
            b.tip = Some(mask::flip(
                &tip,
                flag(shape, "flipX"),
                flag(shape, "flipY"),
                budget,
            )?);
        }
    }
    let scatter = &a["scatter"];
    if flag(scatter, "enabled") {
        b.scatter_both = flag(scatter, "both");
        let range = n(scatter, "range", -1.0);
        if range >= 0.0 {
            b.scatter = range;
        }
        let count = n(scatter, "maxCount", 0.0).round().clamp(0.0, 8.0) as u32;
        if count > 0 {
            b.count = count;
        }
        b.controls.count = controls(&scatter["amount"], 0.25);
        b.controls.scatter = controls(&scatter["spread"], 0.0);
    }
    if flag(&a["transfer"], "enabled") {
        let transfer = &a["transfer"];
        b.controls.flow = controls(&transfer["flow"], 0.1);
        b.controls.opacity = controls(&transfer["opacity"], 0.08);
    }
    if flag(dual, "enabled") {
        let kind = text(dual, "tip");
        let shape = match kind {
            "square" => TipShape::Rectangle,
            "pixel" => TipShape::Pixel,
            "round" | "sample" => TipShape::Round,
            _ => TipShape::Procedural {
                kind: program(raw, if kind.is_empty() { "chalk" } else { kind }).unwrap_or(Program::Chalk),
                flip_x: flag(dual, "flip"),
                flip_y: flag(dual, "flipY"),
            },
        };
        let tip = if kind == "sample" {
            let data = text(raw, "dualSample");
            let mask = if data.is_empty() {
                original.ok_or("缺少第二笔尖取样")?
            } else {
                mask::inline(data, false, budget)?
            };
            Some(mask::flip(
                &mask,
                flag(dual, "flip"),
                flag(dual, "flipY"),
                budget,
            )?)
        } else {
            if !kind.is_empty() && !matches!(kind, "round" | "square" | "pixel")
                && program(raw, kind).is_none()
            {
                preset.warn("未知副笔尖按旧版默认粉笔处理");
            }
            None
        };
        let press = dual["press"].as_bool().unwrap_or(true);
        let mut diameter = controls(&dual["diameter"], 0.03);
        // A disabled primary pressure curve is stored outside Brush. Keep
        // the authored response of a secondary head still using that curve.
        if press && raw["pressureSize"] == false && !b.dynamics.size.0.is_empty()
            && let Some(base) = diameter.first_mut().filter(|d| d.source == InputSource::Off)
        {
            base.source = InputSource::Pressure;
            base.minimum = b.minimum_size;
            base.invert = false;
            base.curve = b.dynamics.size.clone();
        }
        b.dual = Some(DualTip {
            shape,
            tip,
            mode: match text(dual, "mode") {
                "minimum" => DualMode::Minimum,
                "burn" => DualMode::Burn,
                "subtract" => DualMode::Subtract,
                "overlay" => DualMode::Overlay,
                "hard" => DualMode::Hard,
                "screen" => DualMode::Screen,
                "mix" => DualMode::Mix,
                _ => DualMode::Multiply,
            },
            scale: n(dual, "size", 1.08).clamp(0.03, 5.),
            ratio: n(dual, "ratio", 1.0).clamp(0.02, 1.),
            angle: n(dual, "angle", 0.0).clamp(-180., 180.).to_radians(),
            strength: unit(dual, "strength", 1.0),
            hardness: unit(dual, "hardness", 0.8),
            independent: Some(DualStroke {
                spacing: n(dual, "spacing", 0.23).clamp(0.012, 5.),
                flow: unit(dual, "flow", 1.),
                count: n(dual, "count", 1.).round().clamp(1., 12.) as u32,
                scatter: n(dual, "scatter", 0.12).clamp(0., 5.),
                both: dual["both"].as_bool().unwrap_or(true),
                press,
                follow: flag(dual, "follow"),
                diameter,
                amount: controls(&dual["amount"], 0.2),
                spread: controls(&dual["spread"], 0.),
            }),
            ..Default::default()
        });
    }
    let paint = &a["paint"];
    let painter_edge = b.controls.wet_edges.map_or(0., |w| w.strength);
    let paint_edge = if flag(paint, "enabled") { unit(paint, "wetEdges", 0.) } else { 0. };
    b.controls.wet_edges = wet_edges(painter_edge.max(paint_edge), n(paint, "edgeWidth", 0.12));
    if flag(paint, "enabled") && flag(paint, "airbrush") {
        b.airbrush_hz = n(paint, "rate", 24.0).clamp(1., 120.);
        b.spray_flow = unit(paint, "sprayFlow", 0.32);
    }
    let color = &a["color"];
    if flag(color, "enabled") {
        b.color_per_tip = color["perTip"].as_bool().unwrap_or(true);
        b.background_mix = unit(color, "mix", 0.0);
        b.controls.background = controls(&color["background"], 0.0);
        b.temperature = n(color, "temperature", 0.0);
        b.purity = n(color, "purity", 0.0);
        b.hue_shift = n(color, "hue", 0.0).to_radians();
        // Desktop takes an independent painter roll after each advanced
        // channel. Keep both, even when one section explicitly stores zero.
        b.controls.pigment_jitter = [b.saturation_jitter, b.value_jitter];
        b.saturation_jitter = unit(color, "saturation", 0.);
        b.value_jitter = unit(color, "brightness", 0.);
    }
    let taper = &a["taper"];
    if flag(taper, "enabled") {
        b.taper_unit = match text(taper, "unit") {
            "fade" => TaperUnit::Fade,
            "percent" => TaperUnit::Percent,
            _ => TaperUnit::Pixels,
        };
        b.taper_start = n(taper, "start", 22.0);
        b.taper_end = n(taper, "end", 44.0);
        b.keep_point = flag(taper, "keepPoint");
        b.taper_minimum = unit(taper, "size", 0.12);
        b.taper_flow = unit(taper, "flow", 1.0);
        b.taper_ease = n(taper, "ease", 1.0).clamp(0.1, 6.);
    }
    let input = &a["inputs"];
    if flag(input, "enabled") {
        b.pressure_low = unit(input, "low", 0.0);
        b.pressure_high = unit(input, "high", 1.0);
        b.pressure_smoothing = unit(input, "pressureSmooth", 0.0);
        b.max_tilt = n(input, "maxTilt", 70.0).to_radians();
        b.speed_limit = n(input, "speed", 2.7).clamp(0.1, 24.);
        b.speed_damping = unit(input, "damping", 0.68);
        b.fade_steps = n(input, "steps", 120.0).round().clamp(1.0, 10000.0) as u32;
        b.fixed_pressure = flag(input, "fixedPressure").then(|| unit(input, "pressure", 0.75));
        b.fixed_tilt_x = flag(input, "fixedX").then(|| n(input, "tiltX", 35.0).to_radians());
        b.fixed_tilt_y = flag(input, "fixedY").then(|| n(input, "tiltY", 15.0).to_radians());
        b.fixed_angle = flag(input, "fixedAngle")
            .then(|| n(input, "angle", 0.0).clamp(-180., 180.).to_radians());
    }
    Ok(())
}
