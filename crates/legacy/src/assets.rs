//! An attachment is addressed exclusively by its index. Paths in linked
//! objects are inert metadata and are never opened on the host.

use crate::{directory::Directory, *};
use mousedraw_canvas::Depth;
use mousedraw_fill::{Work, archive};
use std::{collections::HashMap, io::Cursor};
#[path="project_assets.rs"]
mod project;
pub(crate) use project::project;
pub(crate) use project::references as check_remaining;

pub const PARTS: &str = "mds1.parts";
pub fn key(index: usize) -> String {
    format!("mds1.asset.{index}")
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Blob,
    Refine,
    Object,
    Pattern(archive::Size),
    Crop(usize, usize),
    Margin(usize, usize),
}

#[derive(Clone, Copy)]
struct Rect(i64, i64, i64, i64);
impl Rect {
    fn overlaps(self, other: Self) -> bool {
        self.0 < other.0 + other.2
            && other.0 < self.0 + self.2
            && self.1 < other.1 + other.3
            && other.1 < self.1 + self.3
    }
}

pub fn uses(dir: &Directory) -> Result<Vec<Kind>> {
    let root = &dir.root;
    let mut kinds = vec![None; dir.assets.len()];
    let mut mark = |index: &Value, kind: Kind, limit: usize| -> Result<()> {
        let id = count(index)?;
        let previous = kinds.get_mut(id).ok_or(INVALID)?;
        if dir.assets[id].size > limit {
            return Err(RANGE.into());
        }
        if let Some(other) = previous {
            if *other != kind && !matches!((*other,kind),
                (Kind::Pattern(a),Kind::Pattern(b)) if a.bytes()==b.bytes()){
                return Err("同一附件被用作不同类型的数据".into());
            }
        } else {
            *previous = Some(kind);
        }
        Ok(())
    };
    if let Some(crop) = nonnull(root, "cropSource") {
        let (w, h) = (count(&crop["width"])?, count(&crop["height"])?);
        dims(w, h)?;
        mark(&crop["data"], Kind::Crop(w, h), ASSET_LIMIT)?;
    }
    for layer in root["layers"].as_array().ok_or(INVALID)? {
        if let Some(smart) = nonnull(layer, "smart") {
            if let Some(raw) = nonnull(smart, "develop") {
                if nonnull(smart, "linked").is_some() || nonnull(smart, "attachment").is_some() {
                    return Err(INVALID.into());
                }
                mark(&raw["attachment"], Kind::Blob, ASSET_LIMIT)?;
            } else if let Some(attachment) = nonnull(smart, "attachment") {
                let kind = match smart["format"].as_str() {
                    Some("mds") => Kind::Object,
                    Some("psd" | "psb" | "png" | "jpg" | "webp") => Kind::Blob,
                    _ => return Err(INVALID.into()),
                };
                mark(attachment, kind, ASSET_LIMIT)?;
            }
        }
        if let Some(tile)=layer.pointer("/gradient/fill/tile")
            && let Some(index)=nonnull(tile,"attachment"){
            if tile["version"]!=1||nonnull(tile,"data").is_some(){return Err(INVALID.into());}
            let size=archive::Size{
                width:u32::try_from(count(&tile["width"])?).map_err(|_|INVALID)?,
                height:u32::try_from(count(&tile["height"])?).map_err(|_|INVALID)?,
                depth:if tile["depth"].is_null(){8}else if tile["depth"]==16{16}else{return Err(INVALID.into());},
            };
            size.check()?;
            mark(index, Kind::Pattern(size), size.limit())?;
        }
    }
    for path in [
        "/extra/colorManagement/assigned",
        "/extra/colorManagement/proof/target",
    ] {
        if let Some(profile) = root.pointer(path)
            && profile["id"] == "icc"
            && let Some(v) = nonnull(profile, "attachment")
        {
            mark(v, Kind::Blob, 8 << 20)?;
        }
    }
    if let Some(board) = nonnull(root, "referenceBoard") {
        let photos = board["photos"].as_array().ok_or(INVALID)?;
        if photos.len() > 64 {
            return Err(RANGE.into());
        }
        let mut total = 0u64;
        for photo in photos {
            for field in ["data", "thumb"] {
                let value = &photo[field];
                mark(value, Kind::Blob, 64 << 20)?;
                total += dir.assets[count(value)?].size as u64;
            }
        }
        if total > 256 << 20 {
            return Err(RANGE.into());
        }
    }
    if let Some(project) = nonnull(&root["extra"], "nai") {
        for field in ["source", "matte"] {
            if let Some(value) = nonnull(project, field) {
                mark(value, Kind::Refine, mousedraw_refine::MAX_IMAGE)?;
            }
        }
        let boxes=project["boxes"].as_array().ok_or(INVALID)?;
        if boxes.len()>mousedraw_refine::MAX_BOXES{return Err(RANGE.into());}
        let mut count=0;
        for frame in boxes {
            for field in [
                "/link",
                "/link/paint",
                "/mask",
                "/displayMask",
                "/lockArea",
                "/lockImage",
            ] {
                if let Some(link) = frame.pointer(field).filter(|v| !v.is_null()) {
                    mark(&link["data"], Kind::Refine, mousedraw_refine::MAX_IMAGE)?;
                }
            }
            let candidates=frame["candidates"].as_array().ok_or(INVALID)?;
            count+=candidates.len();
            if candidates.len()>mousedraw_refine::MAX_CANDIDATES||count>mousedraw_refine::MAX_TOTAL{return Err(RANGE.into());}
            for candidate in candidates {
                mark(&candidate["data"], Kind::Refine, mousedraw_refine::MAX_IMAGE)?;
            }
        }
    }
    if let Some(margins) = nonnull(root, "margins") {
        let canvas = Rect(0, 0, dir.width as i64, dir.height as i64);
        let factor = if dir.depth == Depth::Sixteen { 2 } else { 1 };
        for (name, list) in margins.as_object().ok_or(INVALID)? {
            let plane = name.parse::<usize>().map_err(|_| INVALID)?;
            let pieces = list.as_array().ok_or(INVALID)?;
            if plane.to_string() != *name
                || plane >= dir.logical()
                || !(1..=4).contains(&pieces.len())
            {
                return Err(INVALID.into());
            }
            let mut prior = Vec::new();
            for piece in pieces {
                let x = piece["x"].as_i64().ok_or(INVALID)?;
                let y = piece["y"].as_i64().ok_or(INVALID)?;
                let (w, h) = (count(&piece["w"])?, count(&piece["h"])?);
                dims(w, h)?;
                let rect = Rect(x, y, w as i64, h as i64);
                if x.unsigned_abs() > 10_000_000
                    || y.unsigned_abs() > 10_000_000
                    || rect.overlaps(canvas)
                    || prior.iter().any(|&other| rect.overlaps(other))
                {
                    return Err("画布外像素的位置无效或区域重叠".into());
                }
                prior.push(rect);
                let index = &piece["attachment"];
                mark(index, Kind::Margin(w, h), ASSET_LIMIT)?;
                if dir.assets[count(index)?].parts.len() != grid(w, h) * factor {
                    return Err("画布外像素的分块数与尺寸不匹配".into());
                }
            }
        }
    }
    kinds
        .into_iter()
        .map(|kind| kind.ok_or_else(|| "存在未引用的附件".into()))
        .collect()
}

/// Limit aggregate decompression work independently of the peak row buffer.
pub(crate) fn check_work(kinds:&[Kind],budget:usize)->Result<()>{
    let mut remaining=(budget as u64).saturating_mul(16).min(4u64<<30);
    for kind in kinds{
        if let Kind::Pattern(shape)=kind{remaining=remaining.checked_sub(shape.bytes()as u64).ok_or(BUDGET)?;}
    }
    Ok(())
}

/// Verify the first embedded directory and the exact child payload hashes.
/// Do not recursively expand layers or follow any child links.
pub fn nested(
    kind: Kind,
    bytes: &[u8],
    budget: usize,
    ctx: &mousedraw_workset::Context,
) -> Result<()> {
    if let Kind::Pattern(size)=kind{
        if budget<256*1024+size.width as usize*(size.depth as usize/2){return Err(BUDGET.into());}
        if size.verify(bytes,&mut Work::new(ctx,budget)).is_err(){
            ctx.checkpoint()?;return Err(PAYLOAD.into());
        }
        return Ok(());
    }
    if !matches!(kind, Kind::Object | Kind::Crop(..)) {
        return Ok(());
    }
    let child = directory::open(
        &mut Cursor::new(bytes),
        bytes.len() as u64,
        false,
        &mut Budget(budget),
    )?;
    if child.mdraw {
        return Err(INVALID.into());
    }
    if let Kind::Crop(w, h) = kind
        && (child.width != w || child.height != h || nonnull(&child.root, "cropSource").is_some())
    {
        return Err("裁剪原稿与记录的画布尺寸不匹配".into());
    }
    for block in &child.blocks {
        ctx.checkpoint()?;
        let start = block.offset as usize;
        if hash(bytes.get(start..start + block.size).ok_or(INVALID)?) != block.digest {
            return Err(PAYLOAD.into());
        }
    }
    Ok(())
}

pub const DESKTOP_PIXELS: u64 = 320_000_000;

/// An edited layer order changes logical plane numbers. Move the off-canvas
/// strip directory with its original plane, never with its old stack index.
pub fn move_margins(
    root: &mut Value,
    remap: &HashMap<usize, Vec<usize>>,
    mut pixels: u64,
    budget: &mut Budget,
) -> Result<()> {
    let Some(margins) = root.get_mut("margins").filter(|v| !v.is_null()) else {
        return Ok(());
    };
    let map = margins.as_object_mut().ok_or(INVALID)?;
    for (name, items) in std::mem::take(map) {
        let old = name.parse::<usize>().map_err(|_| INVALID)?;
        let (first, copies) = remap.get(&old).and_then(|v| v.split_first()).ok_or(MISSING)?;
        for piece in items.as_array().ok_or(INVALID)? {
            let (w,h) = (count(&piece["w"])?, count(&piece["h"])?);
            dims(w,h)?;
            pixels += (w*h) as u64 * (copies.len()+1) as u64;
            if pixels > DESKTOP_PIXELS {
                return Err("画布外条带和图层总量超过旧版桌面限制，请改存 MDS 2".into());
            }
        }
        // Every duplicate owns a logical plane. Its original strip data
        // can remain shared, but each needs a directory reference. Count
        // JSON allocations even for unknown fields inside a strip record.
        if !copies.is_empty() {
            let data = serde_json::to_vec(&items).map_err(|_| INVALID)?;
            if data.len().saturating_mul(copies.len()) > HEAD_LIMIT {
                return Err(RANGE.into());
            }
            for new in copies {
                let copy = directory::parse_json(&data,budget)?;
                if map.insert(new.to_string(),copy).is_some() {
                    return Err(MISSING.into());
                }
            }
        }
        if map.insert(first.to_string(), items).is_some() {
            return Err(MISSING.into());
        }
    }
    Ok(())
}
