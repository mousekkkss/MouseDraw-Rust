//! Local image-backed strokes. Recipes may contain only content identifiers.
//! The interpreter resolves them against explicitly supplied in-memory brushes.
//! It never opens files, runs decoders or looks up a name on the network.
use crate::{Recipe, Result};
use mousedraw_ink::{Brush, Texture};
use mousedraw_workset::Context;
use serde_json::{Map, Value};
use std::{collections::HashMap, fmt::Write as _};

const MISSING: &str = "找不到动作需要的笔尖或纹理，请先在本机载入原笔刷";
const INVALID: &str = "动作中的本机笔刷引用无效";

fn id(tex: &Texture) -> String {
    let mut key = String::with_capacity(64);
    for byte in tex.source_id() {
        let _ = write!(&mut key, "{byte:02x}");
    }
    key
}

fn sources(b: &Brush) -> [(&'static str, Option<&Texture>); 3] {
    [
        ("tip", b.tip.as_ref()),
        ("texture", b.texture.as_ref()),
        ("second", b.dual.as_ref().and_then(|d| d.tip.as_ref())),
    ]
}

fn sequence(b: &Brush) -> &[Texture] {
    b.sequence.as_ref().map_or(&[], |s| &s.tips)
}

/// Run on the recording worker before stripping images from the native style.
/// A procedural mask is regenerated from its descriptor, never a dependency.
pub fn references(brush: &Brush, ctx: &Context) -> Result<Option<Value>> {
    let mut refs = Map::new();
    for (slot, value) in sources(brush) {
        // The original sample may be retained for switching back in the
        // editor. It is still available for other recorded strokes but is
        // not a dependency of this procedural sheet.
        if slot == "texture"
            && brush.controls.paper_recipe.as_ref().is_some_and(|p| p.source.is_some())
        { continue; }
        if let Some(t) = value.filter(|t| !t.is_generated()) {
            ctx.checkpoint()?;
            refs.insert(slot.into(), id(t).into());
        }
    }
    let frames = sequence(brush);
    if !frames.is_empty() {
        if frames.len() > 24 || frames.iter().any(Texture::is_generated) {
            return Err("不能录制此笔尖序列".into());
        }
        let mut keys = Vec::with_capacity(frames.len());
        for t in frames {
            ctx.checkpoint()?;
            keys.push(id(t).into());
        }
        refs.insert("frames".into(), Value::Array(keys));
    }
    Ok((!refs.is_empty()).then_some(Value::Object(refs)))
}

fn key(v: &Value) -> bool {
    v.as_str().is_some_and(|s| {
        s.len() == 64 && s.bytes().all(|c| c.is_ascii_digit() || (b'a'..=b'f').contains(&c))
    })
}

pub(crate) fn valid(op: &Value) -> bool {
    if op["kind"] != "paintLocal" {
        return op["localImages"].is_null();
    }
    let b = &op["native"]["brush"];
    let Some(entries) = op["localImages"].as_object() else { return false };
    b.is_object() && !entries.is_empty() && entries.iter().all(|(slot, v)| match slot.as_str() {
        "tip" | "texture" => key(v),
        "second" => b["dual"].is_object() && key(v),
        "frames" => b["sequence"].is_object() && v.as_array().is_some_and(|keys|
            (1..=24).contains(&keys.len()) && keys.iter().all(key)),
        _ => false,
    })
}

/// Copy shared handles on the UI thread. Only an enabled local stroke starts
/// a lookup. Identifiers are computed lazily on a worker and reused for the
/// whole playback or batch, including after a skipped input.
#[derive(Default)]
pub struct LocalImages {
    pending: Vec<Texture>,
    found: HashMap<String, Texture>,
}

impl LocalImages {
    pub fn needs(recipe: &Recipe) -> bool {
        recipe.steps.iter().any(|s| s.enabled && s.op["kind"] == "paintLocal")
    }

    pub fn add_brush(&mut self, brush: &Brush) {
        for t in sequence(brush).iter().take(24)
            .chain(sources(brush).into_iter().filter_map(|(_, t)| t))
        {
            if !t.is_generated() {
                self.pending.push(t.clone());
            }
        }
    }

    fn resolve(&mut self, v: &Value, ctx: &Context) -> Result<Texture> {
        let target = v.as_str().ok_or(INVALID)?;
        if let Some(saved) = self.found.get(target) {
            return Ok(saved.clone());
        }
        while let Some(t) = self.pending.pop() {
            ctx.checkpoint()?;
            let key = id(&t);
            let hit = key == target;
            let source = self.found.entry(key).or_insert(t);
            if hit {
                return Ok(source.clone());
            }
        }
        Err(MISSING.into())
    }

    pub(crate) fn restore(&mut self, b: &mut Brush, op: &Value, ctx: &Context) -> Result<()> {
        let refs = &op["localImages"];
        if let Some(v) = refs.get("tip") {
            b.tip = Some(self.resolve(v, ctx)?);
        }
        if let Some(v) = refs.get("texture") {
            b.texture = Some(self.resolve(v, ctx)?);
        }
        if let Some(v) = refs.get("second") {
            b.dual.as_mut().ok_or(INVALID)?.tip = Some(self.resolve(v, ctx)?);
        }
        if let Some(list) = refs.get("frames") {
            let seq = b.sequence.as_mut().ok_or(INVALID)?;
            for v in list.as_array().ok_or(INVALID)? {
                seq.tips.push(self.resolve(v, ctx)?);
            }
        }
        Ok(())
    }
}

// Charge an upper bound for lazily materialized mip levels. Original planes
// stay shared with the caller. Repeated frames allocate a single pyramid.
pub(crate) fn mip_bytes(b: &Brush) -> usize {
    let mut seen = Vec::new();
    let mut bytes = 0usize;
    for t in sequence(b).iter().chain(sources(b).into_iter().filter_map(|(_, t)| t)) {
        let ptr = t.coverage().as_ptr();
        if !seen.contains(&ptr) {
            seen.push(ptr);
            let size = if t.rgb().is_some() { 8 } else { 2 };
            bytes = bytes.saturating_add(t.coverage().len().saturating_mul(size) + 4096);
        }
    }
    bytes
}
