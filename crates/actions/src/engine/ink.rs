use super::*;
use crate::MAX_SAMPLES;
use mousedraw_canvas::{Depth, InkPoint, StrokeSpec, Tool, EDGE};
use mousedraw_ink::{Dab, PaintMode, Sampling, Symmetry};
use serde::Deserialize;

fn curve(v: &Value) -> bool {
    v.is_null() || v.as_array().is_some_and(|a| a.len() <= 128)
}

fn channels(v: &Value, keys: &[&str]) -> bool {
    v.is_null() || (v.is_object() && keys.iter().all(|key| {
        v[*key].is_null() || v[*key].as_array().is_some_and(|terms| terms.len() <= 3
            && terms.iter().all(|t| t.is_object() && curve(&t["curve"])))
    }))
}

fn paper_recipe(v: &Value, image: &Value) -> bool {
    if v.is_null() { return true; }
    let Some(fields) = v.as_object() else { return false };
    if v["source"].is_null() == image.is_null() { return false; }
    fields.iter().all(|(k,x)| match k.as_str() {
        "source" => x.is_null() || matches!(x.as_str(),
            Some("Paper" | "Rock" | "Fibre" | "Graphite" | "Metal" | "TipNoise")),
        "profile" => x.as_array().is_some_and(|pairs| pairs.len() <= 128 &&
            pairs.iter().all(|p| p.as_array().is_some_and(|a| a.len()==2 &&
                a.iter().all(|s| s.as_f64().is_some_and(|n| (0. ..=1.).contains(&n)))))),
        "mode" => matches!(x.as_str(), Some("Multiply" | "Height" | "Subtract"
            | "Burn" | "Contrast" | "Light")),
        "brightness" | "contrast" => x.as_f64().is_some_and(|n| (-1. ..=1.).contains(&n)),
        "noise" => x.as_f64().is_some_and(|n| (0. ..=1.).contains(&n)),
        "stretch" => x.as_f64().is_some_and(|n| (0.1f32..=24.).contains(&(n as f32))),
        "invert" | "per_tip" | "after_stroke" | "flip_x" | "flip_y" => x.is_boolean(),
        "depth" => channels(v,&["depth"]),
        _ => false,
    })
}

/// Check before serde. A JSON array can be deserialized as a positional
/// struct and must never bypass checks on named texture fields.
pub(super) fn supports(v: &Value) -> bool {
    if !crate::images::valid(v) || !v["pattern"].is_null() { return false; }
    let native = &v["native"];
    if native.is_null() {
        return mousedraw_brushio::parameter_only(&v["style"]["brush"]);
    }
    let b = &native["brush"];
    let dual = &b["dual"];
    let seq = &b["sequence"];
    let inputs = &b["controls"];
    let profiles = &b["dynamics"];
    if !paper_recipe(&inputs["paper_recipe"], &v["localImages"]["texture"]) { return false; }
    if let Some(axes) = inputs.get("mirror_jitter")
        && !axes.as_array().is_some_and(|v| v.len() == 2 && v.iter().all(Value::is_boolean))
    {
        return false;
    }
    if let Some(scales) = inputs.get("pigment_jitter")
        && !scales.as_array().is_some_and(|v| v.len() == 2
            && v.iter().all(|k| k.as_f64().is_some_and(|t| (0.0..=1.0).contains(&t))))
    {
        return false;
    }
    if ["contact_wash", "match_sampler_random", "neutral_smudge"].iter()
        .any(|&k| inputs.get(k).is_some_and(|flag| !flag.is_boolean())) {
        return false;
    }
    if let Some(mix) = inputs.get("pigment") {
        let Some(fields)=mix.as_object() else { return false; };
        if fields.len()>3 || !fields.keys().all(|k| matches!(k.as_str(),"mode"|"strength"|"suggestion"))
            || !mix["mode"].as_str().is_some_and(|m| m.len()<=32 && m!="Dissolve")
            || !mix["strength"].as_f64().is_some_and(|t| (0.0..=1.0).contains(&t))
            || !mix["suggestion"].is_null()
                && !matches!(mix["suggestion"].as_str(),Some("Multiply"|"ColorBurn"))
            || serde_json::from_value::<mousedraw_ink::Pigment>(mix.clone()).is_err()
        { return false; }
    }
    if !inputs["smudge_flow"].is_null()
        && !inputs["smudge_flow"].as_f64().is_some_and(|v| (0. ..=1.).contains(&v)) {
        return false;
    }
    if !inputs["paper_gradation"].is_null()
        && !inputs["paper_gradation"].as_f64().is_some_and(|v| (0. ..=1.).contains(&v)) {
        return false;
    }
    if !inputs["closed_fill"].is_null() && !inputs["closed_fill"].is_boolean() { return false; }
    let edge = &inputs["wet_edges"];
    if !edge.is_null() && !edge.as_object().is_some_and(|fields| {
        fields.iter().all(|(k, v)| v.as_f64().is_some_and(|n| match k.as_str() {
            "strength" => (0. ..=1.).contains(&n),
            "width" => (0.01f32..=0.45).contains(&(n as f32)),
            _ => false,
        }))
    }) { return false; }
    let deposition = &inputs["deposition"];
    if !deposition.is_null() && !deposition.as_object().is_some_and(|fields| {
        fields.iter().all(|(k, v)| matches!(k.as_str(), "adhesion" | "glaze")
            && v.as_f64().is_some_and(|n| (0. ..=1.).contains(&n)))
    }) { return false; }
    let surface = &inputs["paper_surface"];
    if !surface.is_null() && (!surface.is_object()
        || ["softness","structure"].iter().any(|k|
            !surface[*k].is_null() && !surface[*k].as_f64().is_some_and(|v|(0. ..=1.).contains(&v)))
        || !surface["invert"].is_null() && !surface["invert"].is_boolean())
    { return false; }
    let motion = &inputs["paper_motion"];
    if !motion.is_null() && (!motion.is_object()
        || ["phase","offset","angle","scale"].iter().any(|k|
            !motion[*k].is_null() && !motion[*k].as_f64().is_some_and(|v|(0. ..=1.).contains(&v)))
        || !motion["relative"].is_null() && !motion["relative"].is_boolean()
        || !motion["mapping"].is_null() && !matches!(motion["mapping"].as_str(),Some("Fixed"|"Rotate"|"Warp")))
    { return false; }
    let ribbon = &inputs["ribbon"];
    if !ribbon.is_null() {
        let aspect = &ribbon["aspect"];
        if !ribbon.is_object()
            || ribbon.get("stable_width").is_some_and(|flag| !flag.is_boolean())
            || (!aspect.is_null() && !aspect.as_array().is_some_and(|a| a.len() <= 24
                && a.iter().all(|i| i.as_f64().is_some_and(|x| (0.03..=64.).contains(&x)))))
            || (ribbon["enabled"] != false
                && v["localImages"]["tip"].is_null() && v["localImages"]["frames"].is_null())
        {
            return false;
        }
    }
    native.is_object() && b.is_object()
        && b["tip"].is_null() && b["texture"].is_null()
        && (dual.is_null() || (dual.is_object() && dual["tip"].is_null()
            && channels(&dual["independent"], &["diameter","amount","spread"])))
        && (seq.is_null() || (seq.is_object() && (seq["tips"].is_null()
            || seq["tips"].as_array().is_some_and(Vec::is_empty))))
        && (profiles.is_null() || profiles.as_object().is_some_and(|p|p.values().all(curve)))
        && curve(&inputs["head_profile"])
        && channels(inputs, &["count","scatter","background","spacing","roundness","size","flow","opacity"])
}

fn brush(v: &Value, images: &mut LocalImages, ctx: &Context) -> Result<StrokeSpec> {
    if !supports(v) {
        return Err("笔画含有图像资源或不支持的参数".into());
    }
    if !v["native"].is_null() {
        let mut spec = StrokeSpec::deserialize(&v["native"]).map_err(|_|"笔画设置不兼容")?;
        images.restore(&mut spec.brush, v, ctx)?;
        spec.brush = spec.brush.normalized();
        return Ok(spec);
    }
    let style = &v["style"];
    if style["brush"].get("size").is_some() || field(&style["brush"], "tip").is_empty() {
        num(&style["brush"],"size",0.0625,4096.)?;
    }
    let mut brush = mousedraw_brushio::legacy_parameters(&style["brush"])?;
    brush.symmetry = match field(style,"symmetry") {
        "x" | "vertical" => Symmetry::X,
        "y" | "horizontal" => Symmetry::Y,
        "xy" | "both" => Symmetry::XY,
        "radial" => Symmetry::Radial(style["spokes"].as_u64().unwrap_or(4).clamp(2,24) as u8),
        _ => Symmetry::None,
    };
    if !style["bg"].is_null() {
        let [r,g,b,_] = hex(field(style,"bg"))?;
        brush.background = [r,g,b];
    }
    let erase = flag(v,"erase",false) || field(style,"blend")=="destination-out";
    if !erase {brush.paint_mode = PaintMode::Color(blend(style)?);}
    Ok(StrokeSpec {
        brush, color: color(style)?,
        tool: if erase { Tool::Eraser } else { Tool::Brush },
        seed: u64::from(style["seed"].as_i64().unwrap_or(0) as u32),
    })
}

// Action points have already passed the old input stage. Only apply the
// action walker's two response filters. A true up bypasses both of them.
fn legacy_contact(p: &mut InkPoint, prior: Option<&InkPoint>, retained: f64, smooth: f64) {
    if let Some(prev) = prior {
        let blend = |a: f32,b: f32| (b as f64 + (a as f64-b as f64)*retained) as f32;
        p.x = blend(prev.x,p.x);
        p.y = blend(prev.y,p.y);
        p.tilt_x = blend(prev.tilt_x,p.tilt_x);
        p.tilt_y = blend(prev.tilt_y,p.tilt_y);
        let pressure = p.pressure as f64 + (prev.pressure as f64-p.pressure as f64)*retained;
        p.pressure = (pressure + (prev.pressure as f64-pressure)*smooth) as f32;
    }
    p.azimuth = p.tilt_y.atan2(p.tilt_x);
}

#[derive(Default)]
struct Cost {
    length: f64,
    longest: f64,
    spray_us: u64,
    peak_us: u64,
    gaps:usize,
    outline: Option<[f64;4]>,
    start: Option<[f64;2]>,
    sweep: f64,
}

impl Cost {
    fn vertex(&mut self, point: InkPoint, gap: bool) {
        let (x,y) = (f64::from(point.x),f64::from(point.y));
        let bounds = self.outline.get_or_insert([x,y,x,y]);
        bounds[0] = bounds[0].min(x);
        bounds[1] = bounds[1].min(y);
        bounds[2] = bounds[2].max(x);
        bounds[3] = bounds[3].max(y);
        if self.start.is_none() || gap { self.start = Some([x,y]); }
    }

    fn add(&mut self, a: InkPoint, b: InkPoint) -> Result<()> {
        let distance = (b.x as f64-a.x as f64).hypot(b.y as f64-a.y as f64);
        if distance>32768. {return Err("相邻笔迹采样点距离过大".into());}
        if let Some([x,y]) = self.start {
            let (ax,ay) = (f64::from(a.x)-x,f64::from(a.y)-y);
            let (bx,by) = (f64::from(b.x)-x,f64::from(b.y)-y);
            // Moving the virtual closing edge toggles a triangle. Charge
            // both area and scan intersections, even for a very thin path.
            self.sweep += 0.5 * (ax*by-ay*bx).abs() + 24. * (ax.hypot(ay)+distance+2.);
        }
        self.length += distance;
        if self.length>500_000. {return Err("单笔路径过长".into());}
        self.longest = self.longest.max(distance);
        let dt = b.time_us.saturating_sub(a.time_us).min(500_000);
        self.spray_us += dt;
        self.peak_us = self.peak_us.max(dt);
        Ok(())
    }

    fn check(&self, d: &Document, spec: &StrokeSpec, n: usize, budget: usize) -> Result<()> {
        let b = &spec.brush;
        let copies = f64::from(b.symmetry.count());
        if spec.tool != Tool::Smudge && b.controls.closed_fill {
            if copies * (self.sweep + 32.*n as f64) > 512_000_000. {
                return Err("闭合路径的累计绘制量过大".into());
            }
            let [x0,y0,x1,y1] = self.outline.ok_or("缺少闭合路径")?;
            let (w,h) = (x1-x0+4.,y1-y0+4.);
            let (w,h) = if copies > 1. { (w.hypot(h), w.hypot(h)) } else { (w,h) };
            let full = d.width.div_ceil(EDGE) as usize * d.height.div_ceil(EDGE) as usize;
            let span = |x:f64| (x/f64::from(EDGE)).ceil() + 1.;
            let pages = full.min((span(w)*span(h)*copies) as usize);
            let rows = (h*copies).min(f64::from(d.height));
            // Closed masks store contour crossings, not a full-resolution
            // alpha plane. Tiny diameters must still budget the whole fill.
            let bytes = pages.saturating_mul(3*BYTES+128)
                .saturating_add((rows*4096. + copies*(self.length+n as f64)*1024.) as usize)
                .saturating_add(d.width as usize * 8)
                .saturating_add(crate::images::mip_bytes(b))
                .saturating_add(n.saturating_mul(3*size_of::<InkPoint>()));
            return if bytes > budget { Err("闭合涂色可能超出内存预算".into()) } else { Ok(()) };
        }
        let arms = copies*f64::from(b.count);
        let diameter = (f64::from(b.size)*if b.tilt {2.35} else {1.}).clamp(1.,4100.);
        let gain = 1.+0.35*f64::from(b.bleed_spread);
        let footprint = (diameter*gain+2.).powi(2);
        let pulses = |us: u64| (us as f64*1e-6*f64::from(b.airbrush_hz)).ceil();
        let continuous = b.continuous(spec.tool);
        let (stamps,work) = if b.path_geometry(spec.tool) {
            // A strip subdivides on both a geometric step and a pattern boundary.
            // Include width-dependent joins and a second pass for tapering.
            let sections = n as f64 + self.length * (0.5 + 1. / 0.75);
            let turns = (n as f64).min(self.length + 1.);
            (2. * sections, 2. * (turns * footprint + sections * diameter * 2.
                + self.length * (diameter * 2. + 2.)))
        } else if continuous {
            let contacts = n as f64 + (self.length/(f64::from(b.size)*0.4).max(2.)).ceil();
            (contacts, contacts*footprint + self.length*diameter)
        } else {
            // A pressure-reduced mark has shorter pitch *and* smaller area.
            // With dynamic spacing the only safe pitch floor is 0.42 px.
            let timed = 2.+self.gaps as f64+pulses(self.spray_us);
            let marks = timed+(self.length/0.42).ceil();
            let per_px = if b.controls.spacing.is_empty() {
                (diameter*gain*gain/f64::from(b.spacing) + (4.*diameter*gain+4.)/0.42)
                    .min(footprint/0.42)
            } else {footprint/0.42};
            (marks, timed*footprint+self.length*per_px)
        };
        let mut total_work = arms * work;
        let mut total_marks = arms * stamps;
        let mut spread = diameter*(gain+2.*(f64::from(b.scatter)+0.2)+f64::from(b.tilt_offset.abs()));
        let mut aux = 0;
        if let Some(tip) = b.dual.as_ref().filter(|tip| tip.strength > 0.)
            && let Some(head) = &tip.independent
        {
            // A small main mark can drive a very broad second head with
            // independent scatter, count, pitch, symmetry and timed pulses.
            let width = (f64::from(b.size) * f64::from(tip.scale)).clamp(1., 4100.);
            let copies_b = copies * f64::from(head.count);
            let timed = 2. + self.gaps as f64 + pulses(self.spray_us);
            let area = (width * std::f64::consts::SQRT_2 + 2.).powi(2);
            let per_px = (2. * width / f64::from(head.spacing)
                + (6. * width + 4.) / 0.42).min(area / 0.42);
            total_work += copies_b * (timed * area + self.length * per_px);
            total_marks += copies_b * (timed + (self.length / 0.42).ceil());
            let displacement = f64::from(b.size) * f64::from(tip.offset_x.abs() + tip.offset_y.abs());
            spread = spread.max(width * (1.5 + 2. * f64::from(head.scatter)) + 2. * displacement);
            // Original, pigment, peaks, mask and a sparse page directory.
            // Smudge has per-arm masks with different source directions.
            let planes = if spec.tool == Tool::Smudge { b.symmetry.count() as usize } else { 1 };
            aux = (3 * BYTES + 4096) * planes;
        } else if spec.tool == Tool::Smudge && b.requires_smudge_tiles() {
            // The group has at most an A16 footprint and an A16 ceiling
            // per arm, with a sparse 32-pixel directory for each plane.
            let masks = if b.dynamic_ceiling() { BYTES / 2 } else { BYTES / 4 };
            aux = (masks + 8192) * b.symmetry.count() as usize;
        }
        if total_work>512_000_000. || total_marks>2_000_000. {
            return Err("笔画的累计绘制量过大".into());
        }
        let halo = if b.has_wet_edges(spec.tool) {
            // Two temporary maps of affected 32-pixel pages and one
            // reusable 68-square deposit halo, independent of count.
            aux += 4096;
            96 * 1024
        } else { 0 };
        let full = d.width.div_ceil(EDGE) as usize*d.height.div_ceil(EDGE) as usize;
        let extent = spread/f64::from(EDGE)+2.;
        let pages = full.min((copies*extent*(extent*(1.+self.gaps as f64)+self.length/f64::from(EDGE))).ceil() as usize);
        let peak = (3.+(self.longest/0.42).ceil()+pulses(self.peak_us))*f64::from(b.count);
        let bytes = pages.saturating_mul(3*BYTES+128+aux)
            .saturating_add(halo)
            .saturating_add(b.procedural_bytes())
            .saturating_add(crate::images::mip_bytes(b))
            .saturating_add((peak as usize).saturating_mul(2*size_of::<Dab>()))
            .saturating_add(n.saturating_mul(3*size_of::<InkPoint>()))
            .saturating_add(self.gaps.saturating_mul(2*size_of::<usize>()));
        if bytes>budget { return Err("笔画可能超出内存预算".into()); }
        Ok(())
    }
}

pub(super) fn paint(d: &mut Document, v: &Value, ctx: &Context, budget: usize, images: &mut LocalImages) -> Result<()> {
    // Imported 0.10 strokes accepted 40,000 samples. Keep the native
    // recorder's lower limit and charge either representation in full.
    let legacy = v["native"].is_null();
    let limit = if legacy { 40_000 } else { MAX_SAMPLES };
    let list = v["points"].as_array().filter(|l|!l.is_empty() && l.len()<=limit)
        .ok_or("采样点数量不正确")?;
    if list.len()>budget/(3*size_of::<InkPoint>()) {
        return Err("采样点超过内存预算".into());
    }
    let relative = legacy && (!v["width"].is_null() || !v["height"].is_null());
    let [sx,sy] = if flag(v,"relative",relative) {
        [d.width as f32/num(v,"width",1.,65536.)? as f32,
         d.height as f32/num(v,"height",1.,65536.)? as f32]
    } else {[1.;2]};
    let mut spec = brush(v, images, ctx)?;
    let size = spec.brush.size*(sx*sy).sqrt();
    spec.brush.size = if legacy {size.clamp(1.,1200.)} else {size.clamp(0.0625,4096.)};
    if let Some(c) = &mut spec.brush.symmetry_center { c[0]*=sx; c[1]*=sy; }
    spec.brush = spec.brush.at_contact(spec.tool,d.depth==Depth::Sixteen);
    let b = &mut spec.brush;
    let (retained,smooth) = if legacy {
        (0.91*f64::from(std::mem::take(&mut b.stabilization)),
         f64::from(std::mem::take(&mut b.pressure_smoothing)))
    } else {(0.,0.)};
    let mut samples: Vec<InkPoint> = Vec::with_capacity(list.len());
    let mut cost = Cost::default();
    let mut previous = None;
    let release = (legacy || flag(v,"release",false)) && list.len()>1;
    let base = list[0]["time"].as_f64().unwrap_or(0.);
    // Retain the classic walker's distinction between missing and nonzero
    // initial timestamps without persisting a hardware clock or wall time.
    let bias = u64::from(if legacy {base>0.} else {flag(v,"timeOriginKnown",false)});
    for (i,p) in list.iter().enumerate() {
        if i.is_multiple_of(128) {ctx.checkpoint()?;}
        let tilt = |key:&str| (p[key].as_f64().unwrap_or(0.).clamp(-90.,90.) as f32).to_radians();
        let prior = samples.last();
        let last = prior.map_or(0,|p| p.time_us);
        let time_us = if let Some(us) = p["us"].as_u64() {us.saturating_add(bias)}
        else if let Some(ms) = p["time"].as_f64() {
            (((ms-base)*1000.).round() as u64).saturating_add(bias)
        } else if !legacy {i as u64*5000}
        else if i==0 || b.sampling==Sampling::Classic {last}
        else {last.saturating_add(8333)};
        let mut point = InkPoint {
            x: num(p,"x",-131072.,131072.)? as f32*sx, y: num(p,"y",-131072.,131072.)? as f32*sy,
            pressure: p["p"].as_f64().unwrap_or(1.).clamp(0.,1.) as f32,
            tilt_x: tilt("tx"), tilt_y: tilt("ty"),
            azimuth: p["azimuth"].as_f64().unwrap_or(0.).clamp(-7.,7.) as f32,
            time_us: time_us.max(last),
        };
        if !legacy && !p["tiltRad"].is_null() {
            let [x,y] = <[f32;2]>::deserialize(&p["tiltRad"]).map_err(|_|"笔倾角格式错误")?;
            if !x.is_finite() || !y.is_finite() { return Err("笔倾角无效".into()); }
            point.tilt_x = x;
            point.tilt_y = y;
        }
        if point.x.abs()>131072. || point.y.abs()>131072. || point.time_us>600_000_000
            || (legacy && (point.x < -4096. || point.y < -4096.
                || point.x>d.width as f32+4096. || point.y>d.height as f32+4096.)) {
            return Err("笔迹坐标或持续时间超出上限".into());
        }
        if !legacy&&p.get("startSegment").is_some()&&!p["startSegment"].is_boolean(){
            return Err("笔迹分段标记无效".into());
        }
        if b.controls.closed_fill && spec.tool != Tool::Smudge {
            cost.vertex(point,!legacy && p["startSegment"]==true);
        }
        if !legacy&&p["startSegment"]==true{
            if i==0||release&&i+1==list.len(){return Err("笔迹分段位置无效".into());}
            cost.gaps+=1;
        }else if let Some(raw)=previous{cost.add(raw,point)?;}
        previous = Some(point);
        if legacy {
            point.pressure = b.fixed_pressure.unwrap_or(point.pressure);
            point.tilt_x = b.fixed_tilt_x.unwrap_or(point.tilt_x);
            point.tilt_y = b.fixed_tilt_y.unwrap_or(point.tilt_y);
            let moving = i+1<list.len();
            legacy_contact(&mut point,prior.filter(|_|moving),retained,smooth);
            if let Some(a) = prior {
                cost.longest = cost.longest.max((a.x as f64-point.x as f64).hypot(a.y as f64-point.y as f64));
            }
        }
        samples.push(point);
    }
    if !legacy {
        let lag = 6.*f64::from(b.stabilization).powi(2)*f64::from(b.document_per_pixel);
        cost.longest = cost.length.min(cost.longest+2.*lag);
    }
    cost.check(d,&spec,samples.len(),budget)?;
    editor(d,|edit|{
        if !edit.begin(spec) {return Err("当前图层不可绘制".into());}
        let mut dabs = Vec::new();
        let raw = if release {samples.pop()} else {None};
        for (i,point) in samples.into_iter().enumerate() {
            ctx.checkpoint()?;
            dabs.clear();
            if !legacy&&list[i]["startSegment"]==true{edit.start_segment();}
            edit.push_into(point,&mut dabs);
        }
        ctx.checkpoint()?;
        if let Some(point) = raw {edit.end_at(point);} else {edit.end();}
        Ok(())
    })
}
