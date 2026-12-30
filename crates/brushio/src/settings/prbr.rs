//! Entry controls as shown when opening a raw Painter preset. Do this
//! once, before choosing the walker. Saved MouseDraw brushes and sensor
//! profiles already carry their own precision and bypass this conversion.
use super::{ToolSettings, Value, tool_values};
use crate::OriginalTool;
use crate::{Parse, archive::AssetRef};

fn number(from: &Value, key: &str, fallback: f64) -> f64 {
    from[key].as_f64().filter(|n| n.is_finite()).unwrap_or(fallback)
}

// Match the decimal entry controls before narrowing to f32. Rounding
// 1-softness, for example, can change the hard-disc eligibility test.
fn milli(value: f64) -> f32 {
    ((value * 1000.).round() / 1000.) as f32
}

pub(super) fn hardness(head: &Value) -> f32 {
    milli((1. - number(head, "softness", 0.)).clamp(0., 1.))
}

pub(super) fn spacing(head: &Value) -> f32 {
    milli(number(head, "spacing", 0.09).clamp(0.005, 5.))
}

pub(super) fn stabilization(stroke: &Value) -> f32 {
    milli(number(stroke, "lazy-stroke", 0.).clamp(0., 0.98))
}

pub(super) fn scatter(jitter: &Value) -> f32 {
    milli(number(jitter, "scatter", 0.).clamp(0., 4.))
}

pub(super) fn wetness(mix: &Value) -> f32 {
    milli(0.4 * number(mix, "mix-in dilution", 0.5).clamp(0., 1.))
}

pub(super) fn strength(texture: &Value) -> f32 {
    milli((0.94 - number(texture, "pressure", 0.5) * 0.55).clamp(0.2, 0.94))
}

pub(super) fn scale(texture: &Value) -> f32 {
    milli(number(texture, "scale", 1.).clamp(0.06, 4.))
}

// The entry fields were integral degrees, with exact halves rounded
// towards positive infinity, even for a negative brush rotation.
pub(super) fn angle(source: &Value, wrap: bool) -> f32 {
    let degrees = number(source, "angle", 0.) * 180. / std::f64::consts::PI;
    if !degrees.is_finite() {
        return 0.;
    }
    let degrees = if wrap { (degrees + 540.) % 360. - 180. } else { degrees };
    (((degrees + 0.5).floor() % 360.) as f32).to_radians()
}

pub(super) fn jitter(jitter: &Value, key: &str) -> f32 {
    ((number(jitter, key, 0.).clamp(0., 1.) * 180.).round() as f32).to_radians()
}

// Only opening the preset uses the main editor's 0.5% minimum. Pressing
// an original-tool button later can recover a lower authored flow.
pub(super) fn paint(raw: &Value) -> (f32, f32) {
    let opacity = number(&raw["stroke-properties"], "paint-opacity", 1.);
    let flow = number(&raw["head-properties"], "flow", 1.);
    (milli(opacity.clamp(0., 1.)), milli(flow.clamp(0.005, 1.)))
}

pub(super) fn saved(painter: &Value) -> Option<Box<[OriginalTool; 3]>> {
    let tools = painter.get("tools")?.as_object()?;
    let keys = ["paint", "erase", "blend"];
    if !keys.iter().any(|key| tools.get(*key).is_some_and(Value::is_object)) {
        return None;
    }
    Some(Box::new(keys.map(|key| {
        let s = &painter["tools"][key];
        OriginalTool {
            size: number(s, "size", 20.).clamp(1., 1200.) as f32,
            opacity: number(s, "opacity", 1.).clamp(0., 1.) as f32,
            flow: s.get("flow").map(|_| number(s, "flow", 1.).clamp(0.001, 1.) as f32),
        }
    })))
}

pub(super) fn tool(raw: &Value, kind: &str) -> ToolSettings {
    let stroke = &raw["stroke-properties"];
    let maximum = number(stroke, "size-maximum", 1.).clamp(0.0001, 4.);
    let percent = number(stroke, &format!("{kind}-size"), 2.).clamp(0., 100.);
    let size = (1024. * maximum * percent / 100.).round().clamp(1., 1200.);
    let opacity = number(stroke, &format!("{kind}-opacity"), 1.);
    let mut flow = number(&raw["head-properties"], "flow", 1.).clamp(0., 1.);
    if kind == "blend" {
        flow *= number(&raw["blend-properties"], "flow", 1.).clamp(0., 1.);
    }
    tool_values(size as f32, opacity as f32, flow as f32)
}

/// A qualified Android resource is a symbolic source, not a ZIP member.
/// Keep explicit custom paths on the archive resolver's strict validation
/// path. In particular, neither a URI nor a qualified symbol can request
/// the contents of a file outside the archive.
pub(super) fn android_resource(reference: &str) -> Option<&str> {
    fn identifier(s: &str) -> bool {
        s.as_bytes().first().is_some_and(u8::is_ascii_alphabetic)
            && s.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_')
    }
    if reference.len() > 640 {
        return None;
    }
    let (package, typed) = reference.split_once(':')?;
    let (kind, key) = typed.split_once('/')?;
    (matches!(kind, "drawable" | "mipmap" | "raw")
        && package.split('.').all(identifier)
        && identifier(key))
        .then_some(key)
}

/// A custom image supersedes the symbolic source. Only the selected
/// reference can request archive data, and a custom path is never a symbol.
pub(super) fn asset<'a>(name: &'a str, custom: &'a str) -> Parse<Option<AssetRef<'a>>> {
    if !custom.is_empty() {
        return AssetRef::parse(custom).map(Some);
    }
    if name.is_empty() || android_resource(name).is_some() {
        return Ok(None);
    }
    AssetRef::parse(name).map(Some)
}
