//! Project a frozen canvas into the old, bottom-to-top layer records.
//! An unrepresentable attachment, extension or channel stops the export.

use crate::{
    manifest::{self, ROOT, ROW, STATE},
    *,
};
use mousedraw_canvas::{Blend, CLEAR, Color, Depth, Layer, Selection, Tiles, tiles};
use serde_json::json;
use std::collections::{HashMap, HashSet};
mod auxiliary;
mod identity;
pub(crate) use identity::references_layer;
mod vector;
mod working_set;

pub enum Plane<'a> {
    Raster(&'a Tiles, Color),
    Constant(Color),
    Selection(&'a Selection),
}

impl Plane<'_> {
    pub fn cell(&self, x: u32, y: u32, w: u32, h: u32, depth: Depth) -> Result<(Vec<u8>, Vec<u8>)> {
        let deep = depth == Depth::Sixteen;
        let constant = match self {
            Self::Constant(c) => Some(*c),
            Self::Raster(tiles, blank)
                if tiles
                    .window(tiles::coord(x, y), tiles::coord(x + w - 1, y + h - 1))
                    .next()
                    .is_none() =>
            {
                Some(*blank)
            }
            Self::Selection(s)
                if (y..y + h).step_by(mousedraw_canvas::SIDE).all(|v| {
                    (x..x + w)
                        .step_by(mousedraw_canvas::SIDE)
                        .all(|u| s.page(tiles::coord(u, v)).is_none())
                }) =>
            {
                Some([0, 0, 0, s.base()])
            }
            _ => None,
        };
        let n = if constant.is_some() {
            4
        } else {
            (w * h * 4) as usize
        };
        let mut high = Vec::with_capacity(n);
        let mut low = Vec::with_capacity(if deep { n } else { 0 });
        let mut append = |color: Color| -> Result<()> {
            let a = color.map(|v| (v >> 8) as u8);
            let b = color.map(|v| v as u8);
            high.extend_from_slice(&a);
            if deep {
                low.extend_from_slice(&b);
            } else if a != b {
                return Err("8 位工程含未量化的 16 位分量，已停止兼容导出以保留精度".into());
            }
            Ok(())
        };
        if let Some(c) = constant {
            append(c)?;
            return Ok((high, low));
        }
        for v in y..y + h {
            let mut u = x;
            while u < x + w {
                let n = tiles::span(u, x + w);
                match self {
                    Self::Raster(tiles, blank) => {
                        if let Some(page) = tiles.tile(tiles::coord(u, v)) {
                            let at = tiles::offset(u, v);
                            for &c in page.span(at,n) {
                                append(c)?;
                            }
                        } else {
                            for _ in 0..n {
                                append(*blank)?;
                            }
                        }
                    }
                    Self::Selection(selection) => {
                        for &a in &selection.row(u, v)[..n] {
                            append([0, 0, 0, a])?;
                        }
                    }
                    Self::Constant(_) => unreachable!(),
                }
                u += n as u32;
            }
        }
        Ok((high, low))
    }
}

pub struct Plan<'a> {
    pub root: Value,
    pub planes: Vec<Plane<'a>>,
    pub parts: Vec<(&'a [u8],Vec<usize>)>,
}

struct Builder<'a> {
    doc: &'a Document,
    planes: Vec<Plane<'a>>,
    remap: HashMap<usize, Vec<usize>>,
    used_extra: HashSet<usize>,
}

impl<'a> Builder<'a> {
    fn add(&mut self, old: &Value, plane: Plane<'a>) -> Result<usize> {
        let id = self.planes.len();
        if id >= 1024 {
            return Err(RANGE.into());
        }
        if !old.is_null() {
            self.remap.entry(count(old)?).or_default().push(id);
        }
        self.planes.push(plane);
        Ok(id)
    }

    fn aux(&mut self, index: &mut Value) -> Result<()> {
        let old = count(index)?;
        let tiles = self
            .doc
            .planes
            .get(&manifest::plane_key(old))
            .ok_or(MISSING)?;
        self.used_extra.insert(old);
        *index = json!(self.add(index, Plane::Raster(tiles, CLEAR))?);
        Ok(())
    }
}

fn object(raw: Option<&str>, budget: &mut Budget) -> Result<Value> {
    let Some(text) = raw else {
        return Ok(json!({}));
    };
    let v = directory::parse_json(text.as_bytes(), budget)?;
    if !v.is_object() || nonnull(&v, STATE).is_some_and(|state| !state.is_object()) {
        return Err(INVALID.into());
    }
    Ok(v)
}

fn remove(v: &mut Value, key: &str) {
    if let Some(map) = v.as_object_mut() {
        map.remove(key);
    }
}

fn name(used: &mut HashSet<String>, input: Option<&str>, fallback: &str) -> String {
    if let Some(id) = input.filter(|s| !s.is_empty())
        && used.insert(id.to_string())
    {
        return id.to_string();
    }
    let mut value = fallback.to_owned();
    while !used.insert(value.clone()) {
        value.push('_');
    }
    value
}

fn fraction(v: &mut Value, field: &str, number: u16) {
    if !v[field].is_number() || manifest::unit(&v[field]) != number {
        v[field] = json!(f64::from(number) / 65535.0);
    }
}

#[derive(Default)]
struct Links {
    by_id: HashMap<u64, String>,
    used: HashSet<String>,
}

fn fields(
    row: &mut Value,
    layer: &Layer,
    ids: &HashMap<u64, String>,
    links: &mut Links,
) -> Result<()> {
    row["id"] = json!(ids[&layer.id]);
    row[STATE]["id"] = json!(layer.id.to_string());
    row["name"] = json!(layer.name);
    row["visible"] = json!(layer.visible);
    row["locked"] = json!(layer.locked);
    row["pixelLock"] = json!(layer.lock_pixels);
    row["positionLock"] = json!(layer.lock_position);
    row["alphaLock"] = json!(layer.alpha_lock);
    row["clip"] = json!(layer.clip);
    row["maskEnabled"] = json!(layer.mask_enabled);
    row["maskLinked"] = json!(layer.mask_linked);
    if layer.group {
        row["collapsed"] = json!(!layer.expanded);
    }
    fraction(row, "opacity", layer.opacity);
    fraction(row, "fillOpacity", layer.fill_opacity);
    fraction(row, "maskDensity", layer.mask_density);
    if layer.mask.is_some() && layer.mask_feather()>0. {
        row["maskFeather"] = json!(layer.mask_feather());
    }
    if layer.group && layer.passthrough {
        if layer.blend != Blend::Normal {
            return Err(RANGE.into());
        }
        remove(row, "blend");
    } else if !(layer.blend == Blend::Normal
        && row["blend"]
            .as_str()
            .is_some_and(|s| s != "pass" && Blend::from_code(s).is_none()))
    {
        row["blend"] = json!(layer.blend.code());
    }
    let parent = if layer.group { "parent" } else { "group" };
    if let Some(id) = layer.parent {
        row[parent] = json!(ids.get(&id).ok_or(INVALID)?);
    } else {
        remove(row, parent);
    }
    if let Some(link) = layer.link {
        // Re-linking a subset of an imported group leaves the same legacy
        // name on independent links. Never merge these on the next open.
        let original = row["link"].as_str().filter(|s| identity::legal(s));
        let value = links.by_id
            .entry(link)
            .or_insert_with(|| match original {
                Some(key) if links.used.insert(key.to_owned()) => key.to_owned(),
                _ => identity::fresh(&mut links.used,link),
            });
        row["link"] = json!(value);
        row[STATE]["link"] = json!(link.to_string());
    } else {
        remove(row, "link");
        remove(&mut row[STATE], "link");
    }
    if layer.tag != manifest::tag(&row["colorTag"]) {
        if layer.tag == 0 {
            remove(row, "colorTag");
        } else {
            row["colorTag"] = json!(manifest::TAGS.get(layer.tag as usize - 1).ok_or(RANGE)?);
        }
    }
    Ok(())
}

fn part_sizes(doc: &Document) -> Result<Vec<Vec<usize>>> {
    let legacy_assets=doc.assets.len()-profiles::native_assets(doc);
    let Some(raw) = doc.metadata.get(assets::PARTS) else {
        return if legacy_assets==0 {
            Ok(vec![])
        } else {
            Err(MISSING.into())
        };
    };
    if raw.len() > HEAD_LIMIT || legacy_assets > 2048 {
        return Err(RANGE.into());
    }
    let lengths: Vec<Vec<usize>> = serde_json::from_str(raw).map_err(|_| MISSING)?;
    if lengths.len() != legacy_assets {
        return Err(MISSING.into());
    }
    let mut refs = 0usize;
    for (i, parts) in lengths.iter().enumerate() {
        let bytes = doc.assets.get(&assets::key(i)).ok_or(MISSING)?;
        refs += parts.len();
        if parts.is_empty()!=bytes.is_empty()
            || refs > MAX_REFS*4
            || bytes.len() > ASSET_LIMIT
            || parts.iter().any(|n| !(2..=MAX_BLOCK).contains(n))
            || parts.iter().map(|&v| v as u64).sum::<u64>() != bytes.len() as u64
        {
            return Err(MISSING.into());
        }
    }
    Ok(lengths)
}

// MouseDraw 0.10.19 applies one compressed-byte cap at the attachment
// reader, even for 16-bit tiles. Native storage uses its own depth-aware cap.
fn compatible_pattern(bytes: usize) -> Result<()> {
    if bytes > (64 << 20) + (64 << 10) {
        return Err("压缩后的图案超过旧版读取上限（64 MiB 加 64 KiB），请改存 MDS 2 以保留原精度".into());
    }
    Ok(())
}

#[test]
fn compressed_pattern_export_uses_the_legacy_reader_boundary_for_both_depths() {
    assert!(compatible_pattern(67_174_400).is_ok());
    assert!(compatible_pattern(67_174_401).unwrap_err().contains("MDS 2"));
}

pub fn plan<'a>(doc: &'a Document,limit:usize,ctx:&mousedraw_workset::Context) -> Result<Plan<'a>> {
    doc.validate()?;
    dims(doc.width as usize, doc.height as usize)?;
    let sheet = paper::Sheet::capture(doc)?;
    if doc.layers.len() + usize::from(sheet.is_some()) > 512
        || doc.layers.iter().all(|l| l.group)
        || doc.layers.iter().any(|l| doc.ancestors(l.id).count() > 32)
        || doc.metadata.keys().any(|s| s != ROOT && s != assets::PARTS && s!=mousedraw_fill::archive::INDEX
            && s!=mousedraw_filters::icc::SETTINGS&&s!=traces::INDEX
            && s!=paper::TITLE && s!=paper::HIDDEN)
        || doc
            .layers
            .iter()
            .any(|l| l.metadata.keys().any(|s| s != ROW && s != mousedraw_canvas::vector_mask::BASE
                && s!=mousedraw_canvas::effect::STACK && s!=mousedraw_canvas::effect::SOURCE_EDIT
                && s!=mousedraw_typography::TEXT && s!=mousedraw_typography::METRICS))
    {
        return Err(RANGE.into());
    }
    let mut budget = Budget(limit);
    let mut root = object(doc.metadata.get(ROOT).map(AsRef::as_ref), &mut budget)?;
    let mut builder = Builder {
        doc,
        planes: vec![],
        remap: HashMap::new(),
        used_extra: HashSet::new(),
    };
    let mut used = HashSet::new();
    let mut rows = Vec::new();
    for channel in manifest::list(&root, "channels")? {
        used.insert(channel["id"].as_str().ok_or(INVALID)?.to_string());
    }
    let mut derived=0;
    for l in &doc.layers {
        ctx.checkpoint()?;
        let before=budget.0;
        let mut raw = object(l.metadata.get(ROW).map(AsRef::as_ref), &mut budget)?;
        text::project(l,&mut raw,&mut budget)?;
        derived+=filters::count_planes(doc,l)?;
        if let Some(index) = raw.pointer("/gradient/fill/tile/attachment").filter(|v| !v.is_null()) {
            let bytes = doc.assets.get(&assets::key(count(index)?)).ok_or(MISSING)?;
            compatible_pattern(bytes.len())?;
        }
        if l.metadata.contains_key(mousedraw_canvas::vector_mask::BASE){
            let scratch=budget.0.checked_sub((before-budget.0).saturating_mul(2)).ok_or(BUDGET)?;
            derived+=vector::check(doc,l,scratch,ctx)?;
        }
        rows.push(raw);
    }
    let ids = identity::resolve(doc,&mut root,&rows,&mut used,&mut budget)?;
    traces::project(doc,&mut root,&ids,&mut budget,ctx)?;
    // Native selection and PSD alpha channels use temporary IDs starting at
    // 65536. They have no original MDS 1 grid or off-canvas strip references.
    let fresh=manifest::list(&root,"channels")?.iter()
        .filter_map(|ch|ch["mask"].as_u64().filter(|n|*n>=65536))
        .collect::<HashSet<_>>().len();
    if (doc.planes.len()!=derived+fresh || nonnull(&root,"margins").is_some()||nonnull(&root,"cropSource").is_some())
        && (root["width"] != doc.width
            || root["height"] != doc.height
            || (root["depth"] == 16) != (doc.depth == Depth::Sixteen))
    {
        return Err(MISSING.into());
    }
    let mut layers = Vec::new();
    let mut groups = Vec::new();
    let mut links = Links::default();
    if let Some(sheet) = sheet {
        let index = builder.add(&Value::Null, Plane::Constant(sheet.color))?;
        let id = name(&mut used, None, "rust-paper");
        layers.push(sheet.row(&id, index));
    }
    for (layer, mut raw) in doc.layers.iter().zip(rows) {
        fields(&mut raw, layer, &ids, &mut links)?;
        if !layer.group {
            // Suppress the pre-flag name heuristic for ordinary locked layers.
            if layers.is_empty() && layer.locked && raw["background"].is_null()
                && matches!(layer.name.as_str(), "纸张" | "背景")
            {
                raw["background"] = json!(false);
            }
            raw["image"] = json!(builder.add(&raw["image"], Plane::Raster(&layer.pixels, CLEAR))?);
        } else if !layer.pixels.is_empty() || nonnull(&raw, "image").is_some() {
            return Err(MISSING.into());
        }
        if let Some(mask) = &layer.mask {
            let default = [0, 0, 0, layer.mask_default];
            raw["mask"] = json!(builder.add(&raw["mask"], Plane::Raster(mask, default))?);
            raw[STATE]["maskDefault"] = json!(layer.mask_default);
        } else {
            remove(&mut raw, "mask");
            remove(&mut raw[STATE], "maskDefault");
        }
        if layer.group {
            groups.push(raw);
        } else {
            manifest::aux(&mut raw, |v| builder.aux(v))?;
            filters::project(doc,layer,&mut raw,&mut budget,ctx,|tiles,base|
                builder.add(&Value::Null,Plane::Raster(tiles,[0,0,0,base])))?;
            layers.push(raw);
        }
    }
    if let Some(channels) = root.get_mut("channels").filter(|v| !v.is_null()) {
        for ch in channels.as_array_mut().ok_or(INVALID)? {
            builder.aux(ch.get_mut("mask").ok_or(INVALID)?)?;
        }
    }
    if let Some(selection) = &doc.selection {
        let index = builder.add(&Value::Null, Plane::Selection(selection))?;
        let id = name(&mut used, None, "rust-selection");
        if root["channels"].is_null() {
            root["channels"] = json!([]);
        }
        root["channels"].as_array_mut().ok_or(INVALID)?.push(json!({
            "id": id, "name":"当前选区", "mask":index, (STATE):{"selection":selection.base()}
        }));
    }
    if builder.used_extra.len()+derived != doc.planes.len() {
        return Err(MISSING.into());
    }
    if doc.active_layer().group {
        root[STATE]["activeGroup"] = json!(ids[&doc.active]);
        root["active"] = layers.last().ok_or(INVALID)?["id"].clone();
    } else {
        root["active"] = json!(ids[&doc.active]);
        if let Some(state) = root.get_mut(STATE) {
            remove(state, "activeGroup");
        }
    }
    root[STATE]["editMask"] = json!(doc.edit_mask);
    root["width"] = json!(doc.width);
    root["height"] = json!(doc.height);
    root["depth"] = json!(if doc.depth == Depth::Sixteen { 16 } else { 8 });
    root["dpi"] = json!(doc.dpi);
    root["layers"] = Value::Array(layers);
    root["groups"] = Value::Array(groups);
    if root["extra"].is_null() {
        root["extra"] = json!({});
    }
    for key in ["assets", "preview", "planes"] {
        remove(&mut root, key);
    }
    let physical = builder.planes.len() * if doc.depth == Depth::Sixteen { 2 } else { 1 };
    // The old desktop decoder charges both byte planes even for a sparse
    // 16-bit drawing. It also checks logical surfaces plus their margins.
    let area = u64::from(doc.width) * u64::from(doc.height);
    if area * physical as u64 > assets::DESKTOP_PIXELS
        && !working_set::deferred(&root,area,physical)?
    {
        return Err("图层及通道超过旧版桌面及 Android 的像素总量上限，请保留 MDS 2 原稿".into());
    }
    assets::move_margins(&mut root, &builder.remap, area * builder.planes.len() as u64, &mut budget)?;
    auxiliary::check(&root,doc.dimensions())?;
    let sizes=part_sizes(doc)?;
    if let Some(options)=doc.metadata.get(mousedraw_filters::icc::SETTINGS) {
        let mut scratch=Budget(budget.0);
        directory::reserve_json(options.as_bytes(),&mut scratch)?;
        scratch.need(512<<10)?;
    }
    let profiles=profiles::project(doc,&mut root,sizes.len())?;
    let parts = assets::project(&mut root,doc,sizes,profiles,limit,ctx)?;
    media::check(&root,&parts,ctx)?;
    profiles::bind(&mut root,doc,&budget)?;
    if grid(doc.width as usize, doc.height as usize) * physical
        + parts.iter().map(|(_,v)|v.len()).sum::<usize>()
        > MAX_REFS
    {
        return Err(RANGE.into());
    }
    Ok(Plan {
        root,
        planes: builder.planes,
        parts,
    })
}
