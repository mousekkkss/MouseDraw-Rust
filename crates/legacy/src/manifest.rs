//! Preserve the original JSON alongside editable fields. Array positions
//! reference logical planes, not layer positions or file block numbers.

use crate::{directory::Directory, *};
use mousedraw_canvas::{Blend, Color, Layer, Selection, Tiles};
use serde_json::{Value, json};
use std::{
    collections::{BTreeSet, HashMap, HashSet},
    sync::Arc,
};

pub const ROOT: &str = "mds1.root";
pub const ROW: &str = "mds1.row";
pub const STATE: &str = "mouseDrawRustV1";
pub use mousedraw_canvas::LAYER_TAGS as TAGS;

pub fn plane_key(i: usize) -> String {
    format!("mds1.plane.{i}")
}

pub fn unit(value: &Value) -> u16 {
    (value.as_f64().unwrap_or(1.0).clamp(0.0, 1.0) * 65535.0).round() as u16
}

pub fn tag(value: &Value) -> u8 {
    TAGS.iter()
        .position(|s| value.as_str().is_some_and(|v| s.eq_ignore_ascii_case(v)))
        .map_or(0, |i| i as u8 + 1)
}

pub fn list<'a>(root: &'a Value, key: &str) -> Result<&'a [Value]> {
    match nonnull(root, key) {
        Some(v) => v
            .as_array()
            .map(Vec::as_slice)
            .ok_or_else(|| INVALID.into()),
        None => Ok(&[]),
    }
}

fn take_list(root: &mut Value, key: &str) -> Result<Vec<Value>> {
    let value = root.as_object_mut().ok_or(INVALID)?.remove(key);
    match value {
        None | Some(Value::Null) => Ok(Vec::new()),
        Some(Value::Array(v)) => Ok(v),
        _ => Err(INVALID.into()),
    }
}

pub fn aux(layer: &mut Value, mut f: impl FnMut(&mut Value) -> Result<()>) -> Result<()> {
    for name in ["filterBase", "warpSelection"] {
        if let Some(v) = layer.get_mut(name).filter(|v| !v.is_null()) {
            f(v)?;
        }
    }
    if let Some(smart) = layer.get_mut("smart").filter(|v| !v.is_null()) {
        let matrix = smart["matrix"].as_array().ok_or(INVALID)?;
        if matrix.len() != 6
            || matrix
                .iter()
                .any(|n| n.as_f64().is_none_or(|n| n.abs() >= 1.0e8))
        {
            return Err("智能对象变换记录无效".into());
        }
        f(smart.get_mut("source").ok_or(INVALID)?)?;
    }
    if let Some(filters) = layer.get_mut("filters").filter(|v| !v.is_null()) {
        for step in filters.as_array_mut().ok_or(INVALID)? {
            for field in ["mask", "depthMap"] {
                if let Some(v) = step.get_mut(field).filter(|v| !v.is_null()) {
                    f(v)?;
                }
            }
        }
    }
    Ok(())
}

pub fn inspect(dir: &mut Directory) -> Result<Vec<String>> {
    let mut labels = vec![String::new(); dir.logical()];
    let mut set = |value: &Value, label: String| -> Result<()> {
        let at = count(value)?;
        let target = labels.get_mut(at).ok_or(INVALID)?;
        if !target.is_empty() {
            return Err("MDS 逻辑面被多个字段重复占用".into());
        }
        *target = label;
        Ok(())
    };
    let mut names = HashSet::new();
    let root = &mut dir.root;
    for (i, row) in root["layers"]
        .as_array_mut()
        .ok_or(INVALID)?
        .iter_mut()
        .enumerate()
    {
        if !row.is_object() {
            return Err(INVALID.into());
        }
        if row["id"].as_str().is_none_or(str::is_empty) {
            row["id"] = json!(format!("legacy-layer-{i}"));
        }
        if !names.insert(row["id"].as_str().ok_or(INVALID)?.to_string()) {
            return Err("旧工程图层标识重复".into());
        }
        let name = format!("图层 {}", i + 1);
        set(&row["image"], name.clone())?;
        if let Some(v) = nonnull(row, "mask") {
            set(v, format!("{name} 蒙版"))?;
        }
        aux(row, |v| set(v, format!("{name} 扩展面")))?;
    }
    if list(root, "channels")?.len() > 128 {
        return Err(RANGE.into());
    }
    for field in ["groups", "channels"] {
        for (i, item) in list(root, field)?.iter().enumerate() {
            let id = item["id"]
                .as_str()
                .filter(|s| !s.is_empty())
                .ok_or(INVALID)?;
            if !names.insert(id.to_owned()) {
                return Err("图层、组或通道标识重复".into());
            }
            if field == "channels" {
                if !item["name"].is_string() {
                    return Err(INVALID.into());
                }
                set(&item["mask"], format!("通道 {}", i + 1))?;
            } else if let Some(v) = nonnull(item, "mask") {
                set(v, format!("图层组 {} 蒙版", i + 1))?;
            }
        }
    }
    if labels.iter().any(String::is_empty) {
        return Err("工程含无法确认用途的像素面".into());
    }
    Ok(labels)
}

fn take(planes: &mut [Option<Tiles>], n: &Value) -> Result<Tiles> {
    planes
        .get_mut(count(n)?)
        .and_then(Option::take)
        .ok_or_else(|| INVALID.into())
}

fn parent(raw: &Value, group: bool, ids: &HashMap<String, u64>) -> Result<Option<u64>> {
    let name = if group { "parent" } else { "group" };
    match nonnull(raw, name) {
        None => Ok(None),
        Some(v) => ids
            .get(v.as_str().ok_or(INVALID)?)
            .copied()
            .map(Some)
            .ok_or_else(|| "父图层组不存在".into()),
    }
}

// Legacy names are authoritative. Reserve surviving numeric IDs before
// assigning names added (or split off) in another editor.
fn link_ids(layers: &[Value], groups: &[Value]) -> HashMap<String, u64> {
    let mut ids = HashMap::new();
    let mut used = HashSet::new();
    let named = layers.iter().chain(groups).filter_map(|raw| {
        raw["link"].as_str().filter(|s| !s.is_empty()).map(|name| (name, raw))
    });
    for (name, raw) in named.clone() {
        if !ids.contains_key(name)
            && let Some(id) = raw[STATE]["link"].as_str().and_then(|s| s.parse::<u64>().ok())
            && id != 0 && used.insert(id)
        {
            ids.insert(name.to_owned(), id);
        }
    }
    let mut next = 1;
    for (name, _) in named {
        if !ids.contains_key(name) {
            while !used.insert(next) {
                next += 1;
            }
            ids.insert(name.to_owned(), next);
        }
    }
    ids
}

fn row(
    raw: Value,
    id: u64,
    group: bool,
    ids: &HashMap<String, u64>,
    links: &HashMap<String, u64>,
    planes: &mut [Option<Tiles>],
    warnings: &mut Vec<String>,
) -> Result<Layer> {
    let name = raw["name"]
        .as_str()
        .unwrap_or(if group { "图层组" } else { "图层" });
    let mut layer = Layer::empty(id, name);
    layer.group = group;
    layer.parent = parent(&raw, group, ids)?;
    layer.visible = raw["visible"] != false;
    layer.locked = raw["locked"] == true;
    layer.lock_position = raw["positionLock"] == true;
    layer.lock_pixels = raw["pixelLock"] == true;
    layer.alpha_lock = raw["alphaLock"] == true;
    layer.clip = raw["clip"] == true;
    layer.expanded = raw["collapsed"] != true;
    layer.opacity = unit(&raw["opacity"]);
    layer.fill_opacity = unit(&raw["fillOpacity"]);
    layer.tag = tag(&raw["colorTag"]);
    layer.link = raw["link"].as_str().and_then(|name| links.get(name)).copied();
    let code = raw["blend"].as_str();
    layer.passthrough = group && matches!(code, None | Some("pass"));
    if !layer.passthrough
        && let Some(code) = code
    {
        if let Some(blend) = Blend::from_code(code) {
            layer.blend = blend;
        } else if warnings.len() < 32 {
            warnings.push(format!(
                "第 {id} 项使用未知混合模式，暂按正常模式显示并保留原始名称"
            ));
        }
    }
    if !group {
        layer.pixels = take(planes, &raw["image"])?;
    }
    if let Some(mask) = nonnull(&raw, "mask") {
        layer.mask = Some(take(planes, mask)?);
        if let Some(value) = raw[STATE]["maskDefault"].as_u64() {
            layer.mask_default = u16::try_from(value).map_err(|_| INVALID)?;
        }
    }
    layer.mask_enabled = raw["maskEnabled"] != false;
    layer.mask_linked = raw["maskLinked"] != false;
    layer.mask_density = unit(&raw["maskDensity"]);
    layer
        .metadata
        .insert(ROW.into(), Arc::from(raw.to_string()));
    Ok(layer)
}

fn arrange(
    layers: Vec<Layer>,
    groups: Vec<Layer>,
    warnings: &mut Vec<String>,
) -> Result<Vec<Layer>> {
    // The old renderer starts another branch when a folder appears again
    // after intervening layers. Reproduce these runs without reordering paint.
    let templates: HashMap<_, _> = groups.iter().map(|g| (g.id, g)).collect();
    let path = |mut parent: Option<u64>| -> Result<Vec<u64>> {
        let mut path = Vec::new();
        while let Some(id) = parent {
            if path.len() >= 32 || path.contains(&id) {
                return Err("旧工程图层组存在循环或超过 32 层".into());
            }
            path.push(id);
            parent = templates.get(&id).ok_or(INVALID)?.parent;
        }
        path.reverse();
        Ok(path)
    };
    for g in &groups {
        path(Some(g.id))?;
    }
    let mut result = Vec::new();
    let mut open: Vec<(u64, Layer)> = Vec::new();
    let mut used = BTreeSet::new();
    // A restored paper can leave a hole at ID 1. The remaining IDs are
    // positions in the original directory, not in the shorter layer list.
    let mut count = groups.len() + layers.len();
    let mut next = groups.iter().chain(&layers).map(|l| l.id).max().unwrap_or(0) + 1;
    for mut layer in layers {
        let chain = path(layer.parent)?;
        let shared = chain
            .iter()
            .zip(&open)
            .take_while(|(a, b)| **a == b.0)
            .count();
        while open.len() > shared {
            result.push(open.pop().unwrap().1);
        }
        for &original in &chain[shared..] {
            let mut g = (*templates[&original]).clone();
            if !used.insert(original) {
                if count >= 512 {
                    return Err(RANGE.into());
                }
                count += 1;
                if !warnings.iter().any(|w| w.contains("不连续")) {
                    warnings.push("旧图层组不连续，已按原绘制顺序拆分显示".into());
                }
                g.id = next;
                next += 1;
            }
            g.parent = open.last().map(|(_, g)| g.id);
            open.push((original, g));
        }
        layer.parent = open.last().map(|(_, g)| g.id);
        result.push(layer);
    }
    result.extend(open.into_iter().rev().map(|(_, layer)| layer));
    result.extend(groups.into_iter().filter(|g| !used.contains(&g.id)));
    Ok(result)
}

// Only reverse the exact synthetic records produced by this exporter.
// Flattening a reused marker would discard names, links, or new extensions.
fn synthetic(row: &Value, prefix: &str, name: &str, fields: &[&str]) -> bool {
    row["id"].as_str().and_then(|s| s.strip_prefix(prefix))
        .is_some_and(|suffix| suffix.bytes().all(|b| b == b'_'))
        && row["name"] == name
        && row[STATE].as_object().is_some_and(|state| state.len() == 1)
        && row.as_object().is_some_and(|o| o.keys().all(|k| {
            matches!(k.as_str(), "id" | "name" | STATE) || fields.contains(&k.as_str())
        }))
}

fn restore_selection(
    root: &mut Value,
    doc: &mut Document,
    planes: &mut [Option<Tiles>],
    budget: &mut Budget,
) -> Result<()> {
    let Some(channels) = root.get_mut("channels").and_then(Value::as_array_mut) else {
        return Ok(());
    };
    let Some(i) = channels.iter().position(|v| v[STATE]["selection"].is_u64()
        && synthetic(v, "rust-selection", "当前选区", &["mask"])) else {
        return Ok(());
    };
    let source = planes
        .get(count(&channels[i]["mask"])?)
        .and_then(Option::as_ref)
        .ok_or(INVALID)?;
    // A legacy editor may have repurposed this channel since our export.
    // Keep an ordinary full-color channel if selection conversion would
    // otherwise drop any hidden RGB.
    if source
        .iter()
        .any(|(_, p)| p.pixels().iter().any(|c| c[..3] != [0, 0, 0]))
    {
        return Ok(());
    }
    let base = u16::try_from(count(&channels[i][STATE]["selection"])?).map_err(|_| INVALID)?;
    let mask = take(planes, &channels.remove(i)["mask"])?;
    let mut selection = Selection::new(doc.dimensions(), base);
    let edge = mousedraw_canvas::EDGE;
    for y in 0..doc.height.div_ceil(edge) {
        for x in 0..doc.width.div_ceil(edge) {
            let key = [x, y];
            let page = mask.tile(key);
            if page.map_or(base == 0, |page| page.pixels().iter().all(|p| p[3] == base)) {
                continue;
            }
            budget.spend(mousedraw_canvas::PIXELS * 2 + 128)?;
            let values = match page {
                None => vec![0; mousedraw_canvas::PIXELS],
                Some(page) => page.pixels().iter().map(|p| p[3]).collect(),
            };
            selection.set_page(key, values)?;
        }
    }
    doc.selection = Some(selection);
    Ok(())
}

/// A missing canvas mask page can mean full coverage, whereas a missing
/// MDS 1 page always means zero. Preserve zero holes explicitly, and elide
/// pages that consist entirely of the saved virtual default.
fn restore_mask_defaults(doc: &mut Document, budget: &mut Budget) -> Result<()> {
    let mut zero=None;
    let size=doc.dimensions();
    for layer in &mut doc.layers {
        let Some(mask) = &mut layer.mask else {
            continue;
        };
        restore_default(mask,size,layer.mask_default,&mut zero,budget)?;
    }
    Ok(())
}

pub(crate) fn restore_default(
    mask:&mut Tiles,[width,height]:[u32;2],base:u16,
    zero:&mut Option<Arc<mousedraw_canvas::Tile>>,budget:&mut Budget
)->Result<()>{
        use mousedraw_canvas::{EDGE, SIDE as PAGE, Tile, tiles};
        if base==0 {return Ok(());}
        let default = [0, 0, 0, base];
        for y in 0..height.div_ceil(EDGE) {
            for x in 0..width.div_ceil(EDGE) {
                let key = [x, y];
                let Some(page) = mask.tile(key) else {
                    if zero.is_none() {
                        budget.spend(tiles::BYTES)?;
                        *zero = Some(Arc::new(Tile::default()));
                    }
                    budget.spend(128)?;
                    mask.set(key, zero.clone());
                    continue;
                };
                let w = (width - x * EDGE).min(EDGE) as usize;
                let h = (height - y * EDGE).min(EDGE) as usize;
                if page
                    .pixels()
                    .chunks_exact(PAGE)
                    .take(h)
                    .all(|row| row[..w].iter().all(|&p| p == default))
                {
                    mask.set(key, None);
                }
            }
        }
    Ok(())
}

fn matches_paper(layer: &Layer, color: Color, size: [u32; 2]) -> bool {
    if !layer.locked
        || !layer.visible
        || layer.parent.is_some()
        || layer.mask.is_some()
        || layer.blend != Blend::Normal
        || layer.opacity != u16::MAX
        || layer.fill_opacity != u16::MAX
    {
        return false;
    }
    let [width, height] = size;
    for y in 0..height {
        let mut x = 0;
        while x < width {
            let row = layer.pixels.row(x, y, width);
            if row.iter().any(|&p| p != color) {
                return false;
            }
            x += row.len() as u32;
        }
    }
    true
}

fn restore_ids(
    doc: &mut Document,
    original: &HashMap<u64, u64>,
    budget: &mut Budget,
    warnings: &mut Vec<String>,
) -> Result<()> {
    if original.is_empty() {
        return Ok(());
    }
    // A legacy editor may insert untagged layers, or copy a row including
    // our numeric marker. Reserve the first owner in directory order even
    // when arrangement has moved a group header to the end of its branch.
    let slots: BTreeSet<_> = doc.layers.iter().map(|l| l.id).collect();
    let mut ids = HashMap::new();
    let mut used = HashSet::new();
    for &slot in &slots {
        if let Some(&id) = original.get(&slot)
            && id != 0 && used.insert(id)
        {
            ids.insert(slot,id);
        }
    }
    for &slot in &slots {
        if let std::collections::hash_map::Entry::Vacant(dest) = ids.entry(slot)
            && used.insert(slot)
        {
            dest.insert(slot);
        }
    }
    let mut available = (1..=u64::MAX).filter(|id|!used.contains(id));
    for slot in slots {
        if let std::collections::hash_map::Entry::Vacant(dest) = ids.entry(slot) {
            dest.insert(available.next().ok_or(RANGE)?);
        }
    }
    let mut corrected = false;
    for l in &mut doc.layers {
        let slot = l.id;
        l.id = ids[&slot];
        l.parent = l.parent.map(|id| ids[&id]);
        // Repair only a real row with a conflicting marker. An additional
        // run of a split group retains its stale marker so it cannot seize
        // the original group's comp or layout key.
        if original.get(&slot).is_some_and(|&owner| owner != l.id) {
            let row = l.metadata.get_mut(ROW).ok_or(INVALID)?;
            let mut raw = directory::parse_json(row.as_bytes(),budget)?;
            raw[STATE]["id"] = json!(l.id.to_string());
            *row = Arc::from(raw.to_string());
            corrected = true;
        }
    }
    doc.active = ids[&doc.active];
    if corrected {
        warnings.push("已为工程中重复或无效的内部编号分配新编号，并保留原图层名称与引用".into());
    }
    Ok(())
}

pub fn build(
    mut dir: Directory,
    mut planes: Vec<Option<Tiles>>,
    attachments: Vec<Arc<[u8]>>,
    mut warnings: Vec<String>,
    raster_only: bool,
    budget: &mut Budget,
) -> Result<Imported> {
    let root = &mut dir.root;
    let raw_layers = take_list(root, "layers")?;
    let raw_groups = take_list(root, "groups")?;
    let mut ids = HashMap::new();
    let mut original = HashMap::new();
    for (i, item) in raw_layers.iter().chain(&raw_groups).enumerate() {
        if let Some(id) = item[STATE]["id"]
            .as_str()
            .and_then(|s| s.parse::<u64>().ok())
        {
            original.insert(i as u64 + 1, id);
        }
    }
    for (i, g) in raw_groups.iter().enumerate() {
        ids.insert(
            g["id"].as_str().ok_or(INVALID)?.to_owned(),
            (raw_layers.len() + i + 1) as u64,
        );
    }
    let links = link_ids(&raw_layers, &raw_groups);
    let mut groups = Vec::new();
    for raw in raw_groups {
        let id = ids[raw["id"].as_str().ok_or(INVALID)?];
        groups.push(row(
            raw,
            id,
            true,
            &ids,
            &links,
            &mut planes,
            &mut warnings,
        )?);
    }
    let mut doc = Document::new(dir.width as u32, dir.height as u32, dir.depth)?;
    doc.dpi = dir.dpi;
    doc.paper = None;
    let mut layers = Vec::new();
    let mut active = None;
    let mut advanced = false;
    let size = doc.dimensions();
    let may_have_paper = raw_layers.len() > 1;
    for (i, mut raw) in raw_layers.into_iter().enumerate() {
        let id = i as u64 + 1;
        if raw["id"] == root["active"] {
            active = Some(id);
        }
        let native_text=if raster_only {None} else {text::restore(&mut raw,budget,&mut warnings)?};
        if [
            "text",
            "style",
            "smart",
            "vector",
            "gradient",
            "adjustment",
            "filters",
            "vectorMask",
            "perspectiveWarp",
        ]
        .iter()
        .any(|name| nonnull(&raw, name).is_some())
        {
            advanced = true;
        }
        let paper = if i == 0 && may_have_paper && active.is_none() && native_text.is_none()
            && raw["background"] == true && raw["blend"] == "source-over"
            && synthetic(&raw, "rust-paper", "纸张", &["image", "opacity", "locked", "visible", "background", "blend"])
        {
            serde_json::from_value::<Color>(raw[STATE]["paper"].clone()).ok()
        } else {
            None
        };
        let mut l = row(raw, id, false, &ids, &links, &mut planes, &mut warnings)?;
        if let Some(text)=native_text {text.apply(&mut l);}
        if i == 0
            && let Some(color) = paper
            && matches_paper(&l, color, size)
        {
            doc.paper = Some(color);
        } else {
            layers.push(l);
        }
    }
    if advanced {
        warnings.push(
            "文字、智能对象或效果按已存图像显示，原参数和扩展面随工程保留，部分效果暂不可编辑"
                .into(),
        );
    }
    let fallback = layers.last().ok_or(INVALID)?.id;
    doc.layers = arrange(layers, groups, &mut warnings)?;
    doc.active = root[STATE]["activeGroup"]
        .as_str()
        .and_then(|s| ids.get(s).copied())
        .or(active.filter(|&id| doc.layer(id).is_some()))
        .unwrap_or(fallback);
    doc.edit_mask = root[STATE]["editMask"] == true && doc.active_layer().mask.is_some();
    if !raster_only {
        restore_selection(root, &mut doc, &mut planes, budget)?;
        for (i, plane) in planes.into_iter().enumerate() {
            if let Some(tiles) = plane {
                doc.planes.insert(plane_key(i), tiles);
            }
        }
        if !attachments.is_empty() {
            let sizes: Vec<Vec<usize>> = dir
                .assets
                .iter()
                .map(|a| a.parts.iter().map(|&i| dir.blocks[i].size).collect())
                .collect();
            doc.metadata
                .insert(assets::PARTS.into(), Arc::from(json!(sizes).to_string()));
            for (i, bytes) in attachments.into_iter().enumerate() {
                doc.assets.insert(assets::key(i), bytes);
            }
        }
    }
    if !raster_only {
        profiles::restore(&mut doc,root,budget,&mut warnings)?;
    }
    doc.metadata
        .insert(ROOT.into(), Arc::from(root.to_string()));
    restore_mask_defaults(&mut doc, budget)?;
    doc.validate()?;
    restore_ids(&mut doc, &original, budget, &mut warnings)?;
    if !raster_only {
        filters::restore(&mut doc,root,budget,&mut warnings)?;
    }
    doc.canonicalize()?;
    Ok(Imported { doc, warnings })
}

pub fn strip_broken_attachments(root: &mut Value) -> Result<()> {
    let map = root.as_object_mut().ok_or(INVALID)?;
    map.retain(|k, _| {
        matches!(
            k.as_str(),
            "width" | "height" | "depth" | "dpi" | "active" | "layers" | "groups"
        )
    });
    for field in ["layers", "groups"] {
        if let Some(rows) = map.get_mut(field).and_then(Value::as_array_mut) {
            for row in rows {
                row.as_object_mut().ok_or(INVALID)?.retain(|key, _| {
                    matches!(
                        key.as_str(),
                        "image"
                            | "mask"
                            | "name"
                            | "id"
                            | "group"
                            | "parent"
                            | "collapsed"
                            | "opacity"
                            | "fillOpacity"
                            | "blend"
                            | "locked"
                            | "visible"
                            | "pixelLock"
                            | "positionLock"
                            | "alphaLock"
                            | "maskEnabled"
                            | "maskDensity"
                            | "maskLinked"
                            | "clip"
                            | "link"
                            | "colorTag"
                    )
                });
            }
        }
    }
    Ok(())
}
