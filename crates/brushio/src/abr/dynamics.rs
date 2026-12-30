//! Descriptor units are decoded by Reader. Brush dynamics carry 0..1
//! fractions, while tool settings use the 0..100 scale even with #Prc.
use super::{Brush, Preset, Value, flag, num, text};
use mousedraw_ink::{
    Contact, Driver, DualMode, InputSource, Paper, PaperBlend, PaperKind, PaperRecipe, Sampling, WetEdges,
};
use std::f32::consts::PI;

struct Inputs<'a> {
    notes: &'a mut Preset,
    fade: Option<u32>,
}

impl Inputs<'_> {
    fn source(&mut self, data: &Value) -> InputSource {
        match data["bVTy"].as_i64().unwrap_or(0) {
            0 => InputSource::Off,
            1 => {
                let steps = num(data, "fStp", 25.).round().clamp(1., 10000.) as u32;
                if self.fade.replace(steps).is_some_and(|old| old != steps) {
                    self.notes.warn("各通道的淡出步数不同，使用最后一个启用通道的步数");
                }
                InputSource::Fade
            }
            2 => InputSource::Pressure,
            3 => InputSource::Tilt,
            4 | 7 | 8 => {
                self.notes.warn("未映射手写笔滚轮和笔杆旋转输入");
                InputSource::Off
            }
            _ => {
                self.notes.warn("此动态输入不能用于当前参数，已保留其抖动量");
                InputSource::Off
            }
        }
    }

    fn drive(&mut self, data: &Value, minimum: Option<f32>, pressure: bool) -> Vec<Driver> {
        let source = if pressure { InputSource::Pressure } else { self.source(data) };
        let jitter = num(data, "jitter", 0.);
        if source == InputSource::Off && jitter <= 0. {
            return Vec::new();
        }
        vec![Driver {
            source, minimum: minimum.unwrap_or_else(||num(data, "Mnm ", 0.)),
            jitter, ..Default::default()
        }]
    }

    // Scatter's jitter is the maximum displacement itself. The secondary
    // multiplier is the sensor only, so no second random draw is needed.
    fn spread(&mut self, data: &Value) -> Vec<Driver> {
        let mut drivers = self.drive(data, None, false);
        if let Some(term) = drivers.first_mut() {
            term.jitter = 0.;
            if term.source == InputSource::Off {
                drivers.clear();
            }
        }
        drivers
    }

    fn shape(&mut self, raw: &Value, b: &mut Brush) {
        let enabled = flag(raw, "useTipDynamics");
        let size = channel(raw, enabled, "szVr");
        if enabled {
            b.minimum_size = num(raw, "minimumDiameter", 0.);
        }
        b.controls.size = self.drive(size, Some(b.minimum_size),
            flag(&raw["toolOptions"], "usePressureOverridesSize"));
        if !enabled {
            return;
        }
        b.controls.roundness = self.drive(&raw["roundnessDynamics"],
            Some(num(raw, "minimumRoundness", 0.25)), false);
        b.projection |= flag(raw, "brushProjection");
        let turn = &raw["angleDynamics"];
        b.angle_jitter = PI * num(turn, "jitter", 0.);
        match turn["bVTy"].as_i64() {
            Some(3) => b.follow_azimuth = true,
            Some(5) => b.follow_initial = true,
            Some(6) => {
                b.follow_direction = true;
                b.controls.force_direction = true;
            }
            Some(1) if self.fade.is_some() => b.controls.angle = InputSource::Fade,
            _ => b.controls.angle = self.source(turn),
        }
        // Brush shape flags are fixed transforms of the original image.
        // These separate dynamics flags request a fresh choice per mark.
        b.controls.mirror_jitter = [flag(raw, "flipX"), flag(raw, "flipY")];
    }

    fn dual(&mut self, raw: &Value, b: &mut Brush) {
        let Some(head) = b.dual.as_mut() else { return };
        head.mode = match text(raw, "BlnM") {
            "Drkn" => DualMode::Minimum,
            "linearBurn" => DualMode::Burn,
            "blendSubtraction" | "Sbtr" => DualMode::Subtract,
            "Ovrl" => DualMode::Overlay,
            "HrdL" => DualMode::Hard,
            "Scrn" => DualMode::Screen,
            "hardMix" => DualMode::Mix,
            "" | "Mltp" => DualMode::Multiply,
            _ => {
                self.notes.warn("副笔尖使用相乘覆盖");
                DualMode::Multiply
            }
        };
        if let Some(second) = head.independent.as_mut() {
            let spacing = num(raw, "Spcn", 0.);
            if spacing > 0. {
                second.spacing = spacing;
            }
            second.count = count(raw);
            second.both = flag(raw, "bothAxes");
            second.amount = self.drive(&raw["countDynamics"], None, false);
            if flag(raw, "useScatter") {
                let spread = &raw["scatterDynamics"];
                second.scatter = num(spread, "jitter", 0.);
                second.spread = self.spread(spread);
            }
        }
    }

    fn paper(&mut self, raw: &Value, b: &mut Brush) {
        let noise = if flag(raw, "Nose") { 0.73 } else { 0. };
        if b.texture.is_some() {
            b.texture_strength = num(raw, "textureDepth", 1.);
            b.texture_scale = num(raw, "textureScale", 1.);
            let depth = self.drive(&raw["textureDepthDynamics"],
                Some(num(raw, "minimumDepth", 0.)), false);
            let per_tip = flag(raw, "TxtC") || !depth.is_empty();
            let material = !per_tip && text(&raw["toolOptions"], "$class") == "MixB";
            if material {
                b.paper = Some(Paper::default());
            }
            let mode = match text(raw, "textureBlendMode") {
                "linearBurn" => PaperBlend::Height,
                "blendSubtraction" | "Sbtr" => PaperBlend::Subtract,
                "Ovrl" => PaperBlend::Contrast,
                "HrdL" => PaperBlend::Light,
                "CBrn" => PaperBlend::Burn,
                "" | "Nrml" | "Mltp" => PaperBlend::Multiply,
                _ => {
                    self.notes.warn("纸纹使用相乘覆盖");
                    PaperBlend::Multiply
                }
            };
            b.controls.paper_recipe = Some(PaperRecipe {
                mode, noise, depth, per_tip, after_stroke: !per_tip && !material,
                flip_x: per_tip && flag(&raw["Brsh"], "flipX"),
                flip_y: per_tip && flag(&raw["Brsh"], "flipY"),
                invert: flag(raw, "InvT"),
                brightness: num(raw, "textureBrightness", 0.) / 100.,
                contrast: num(raw, "textureContrast", 0.) / 100.,
                ..Default::default()
            });
        } else if noise > 0. {
            b.texture_strength = 1.;
            b.controls.paper_recipe = Some(PaperRecipe {
                source: Some(PaperKind::TipNoise), noise, per_tip: true,
                flip_x: flag(&raw["Brsh"], "flipX"),
                flip_y: flag(&raw["Brsh"], "flipY"),
                ..Default::default()
            });
        }
    }
}

// Tool settings can override one channel without overriding another.
// Disabled sections often contain complete, stale dynamics descriptors.
fn channel<'a>(raw: &'a Value, enabled: bool, key: &str) -> &'a Value {
    let custom = &raw["toolOptions"][key];
    if !enabled || custom.is_object() {
        custom
    } else {
        &raw[key]
    }
}

fn count(raw: &Value) -> u32 {
    num(raw, "Cnt ", 1.).round().clamp(1., 12.) as u32
}

fn tool_settings(settings: &Value, b: &mut Brush, notes: &mut Preset) {
    b.opacity = num(settings, "Opct", 100.) / 100.;
    b.flow = num(settings, "flow", 100.) / 100.;
    if flag(settings, "smoothing") {
        b.stabilization = num(settings, "smoothingValue", 0.) / 100.;
    }
    if flag(settings, "pressureSmoothing") {
        b.pressure_smoothing = 0.35;
    }
    let mix = num(settings, "mix", 0.) / 100.;
    match text(settings, "$class") {
        "MixB" => {
            b.color_pickup = mix;
            b.dilution = num(settings, "wetness", 0.) / 100.;
            b.dryout = num(settings, "dryness", 0.) / 100.;
            b.wet_alpha = true;
            notes.warn("混合器笔刷按湿混色处理，未载入笔槽内容");
        }
        "SmTl" => {
            b.opacity = num(settings, "Prs ", num(settings, "Opct", 100.)) / 100.;
            b.sample_lower = flag(settings, "SmdS");
            notes.warn("涂抹工具强度已作为笔刷不透明度");
            if flag(settings, "SmdF") {
                notes.warn("未启用手指绘画的前景色注入");
            }
        }
        _ => b.wetness = mix,
    }
    if !matches!(text(settings, "Md  "), "" | "Nrml") {
        notes.warn("请在画布工具栏选择笔刷混合模式");
    }
}

fn pose(raw: &Value, b: &mut Brush) {
    if !flag(raw, "useBrushPose") { return; }
    if flag(raw, "overridePosePressure") {
        b.fixed_pressure = Some(num(raw, "brushPosePressure", 1.));
    }
    if flag(raw, "overridePoseTiltX") {
        b.fixed_tilt_x = Some(num(raw, "brushPoseTiltX", 0.).to_radians());
    }
    if flag(raw, "overridePoseTiltY") {
        b.fixed_tilt_y = Some(num(raw, "brushPoseTiltY", 0.).to_radians());
    }
    if flag(raw, "overridePoseAngle") {
        b.fixed_angle = Some(-num(raw, "brushPoseAngle", 0.).to_radians());
    }
}

pub(super) fn apply(raw: &Value, b: &mut Brush, notes: &mut Preset) {
    let tool = &raw["toolOptions"];
    tool_settings(tool, b, notes);
    let mut inputs = Inputs { notes, fade: None };
    inputs.shape(raw, b);
    if flag(raw, "useScatter") {
        b.count = count(raw);
        b.scatter_both = flag(raw, "bothAxes");
        b.controls.count = inputs.drive(&raw["countDynamics"], None, false);
        b.scatter = num(&raw["scatterDynamics"], "jitter", 0.);
        b.controls.scatter = inputs.spread(&raw["scatterDynamics"]);
    }
    let paint = flag(raw, "usePaintDynamics");
    b.controls.flow = inputs.drive(channel(raw, paint, "prVr"), None, false);
    b.controls.opacity = inputs.drive(channel(raw, paint, "opVr"), None,
        flag(tool, "usePressureOverridesOpacity"));
    if paint && (raw["wtVr"].is_object() || raw["mxVr"].is_object()) {
        inputs.notes.warn("未映射混合器的动态湿度和动态混合量");
    }
    if flag(raw, "useColorDynamics") {
        b.color_per_tip = flag(raw, "colorDynamicsPerTip");
        b.hue_jitter = PI * num(raw, "H   ", 0.);
        b.saturation_jitter = num(raw, "Strt", 0.);
        b.value_jitter = num(raw, "Brgh", 0.);
        b.purity = num(raw, "purity", 0.);
        b.controls.background = inputs.drive(&raw["clVr"], None, false);
        if !b.controls.background.is_empty() {
            b.background_mix = 1.;
        }
    }
    inputs.dual(&raw["dualBrush"], b);
    inputs.paper(raw, b);
    if flag(raw, "Wtdg") {
        b.controls.wet_edges = Some(WetEdges { strength: 0.72, ..Default::default() });
    }
    if flag(raw, "Rpt ") {
        b.airbrush_hz = 24.;
        b.spray_flow = 0.32;
    }
    pose(raw, b);
    if let Some(steps) = inputs.fade {
        b.fade_steps = steps;
    }
    b.contact = Contact::Legacy;
    let advanced = ["useTipDynamics", "usePaintDynamics", "useScatter", "useColorDynamics",
        "useTexture", "useBrushPose", "Wtdg", "Rpt ", "Nose"].iter().any(|key| flag(raw, key))
        || ["prVr", "opVr", "szVr"].iter().any(|key| tool[*key].is_object())
        || ["usePressureOverridesSize", "usePressureOverridesOpacity", "pressureSmoothing"]
            .iter().any(|key| flag(tool, key))
        || flag(&raw["Brsh"], "flipX") || flag(&raw["Brsh"], "flipY")
        || b.projection || b.dual.is_some();
    if !advanced {
        b.sampling = if text(tool, "$class") == "MixB" {
            if b.painter_effects() { Sampling::Native } else { Sampling::LegacyPainter }
        } else { Sampling::Legacy };
        b.classic_random = b.sampling == Sampling::Legacy;
    }
}
