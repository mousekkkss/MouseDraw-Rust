use super::{BUDGET, CATALOG, Collection, Context, Library, MIB, Package, digest, hash, records};
use mousedraw_materials::{Kind, Material, Meta, clean};
use serde::Deserialize;
use std::{
    collections::BTreeSet,
    fs::File,
    io::{Read, Write},
    path::Path,
};
use tempfile::{NamedTempFile, TempPath};

const DISK: &str = "无法暂存旧版素材，请检查本机可用空间";

#[derive(Deserialize)]
struct Picture {
    #[serde(rename = "previewHash")]
    preview_hash: Option<String>,
    #[serde(flatten)]
    meta: Meta,
}

pub(super) struct Staged {
    file: TempPath,
    bytes: usize,
}

fn normalize(meta: &mut Meta) -> Result<(), String> {
    let id = &meta.id;
    if !(7..=88).contains(&id.len())
        || !id.as_bytes()[0].is_ascii_alphanumeric()
        || !id.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_'))
        || matches!(id.as_str(), "constructor" | "prototype")
        || id.starts_with("recipe-") || id.starts_with("brush-")
        || meta.kind == Kind::Brush
    {
        return Err(CATALOG.into());
    }
    meta.name = clean(&meta.name);
    meta.original = clean(&meta.original);
    meta.category = clean(&meta.category);
    meta.set = clean(&meta.set);
    meta.sha256 = hash(&meta.sha256)?;
    meta.native_kind = None;
    let mut seen = BTreeSet::new();
    meta.tags = meta.tags.iter()
        .map(|t| clean(t).chars().take(36).collect::<String>())
        .filter(|t| !t.is_empty() && seen.insert(t.to_lowercase()))
        .take(48)
        .collect();
    if !matches!(meta.format.as_str(), "rgba" | "gray" | "mono" | "mask") {
        meta.format = "rgba".into();
    }
    Ok(())
}

fn image(
    package: &mut Package,
    mut row: Picture,
    original: &str,
    thumb: &str,
    budget: usize,
    ctx: &Context,
) -> Result<Vec<u8>, String> {
    normalize(&mut row.meta)?;
    let mut meta = row.meta;
    if meta.bytes > budget.saturating_sub(2 * MIB) / 2 {
        return Err(BUDGET.into());
    }
    let bytes = package.read(original, meta.bytes.min(64 * MIB), ctx)?;
    if !bytes.starts_with(b"\x89PNG\r\n\x1a\n") || bytes.len() != meta.bytes {
        return Err("旧版素材原图校验失败".into());
    }
    if package.has(thumb) {
        let free = budget.saturating_sub(meta.bytes + MIB);
        let preview = package.read(thumb, free.min(8 * MIB), ctx)?;
        if let Some(expected) = row.preview_hash
            && hash(&expected)? != digest(&preview)
        {
            return Err("旧版素材预览图校验失败".into());
        }
        let item = Material::from_legacy(meta, bytes, &preview, budget, ctx)?;
        drop(preview);
        return item.encode();
    }
    // Missing thumbnails can still be generated within the ordinary
    // full-image budget. Never substitute a scaled original on failure.
    let mut item = Material::from_bytes(&meta.name, meta.kind, bytes, budget - MIB)?;
    if item.meta.width != meta.width || item.meta.height != meta.height
        || item.meta.sha256 != meta.sha256
    {
        return Err("旧版素材原图尺寸或摘要与索引不符".into());
    }
    ctx.checkpoint()?;
    meta.preview_width = item.meta.preview_width;
    meta.preview_height = item.meta.preview_height;
    meta.preview_dark = item.meta.preview_dark;
    item.meta = meta;
    item.encode()
}

pub(super) fn prepare(
    package: &mut Package,
    data: &Path,
    budget: usize,
    ctx: &Context,
    skipped: &mut usize,
) -> Result<Vec<Staged>, String> {
    let mut result = Vec::new();
    let mut ids = BTreeSet::new();
    let mut total = 0u64;
    for section in ["materials", "decals"] {
        let catalog = format!("{section}/catalog.json");
        let mut pending: BTreeSet<_> = package.names()
            .filter(|s| s.starts_with(&format!("{section}/image/")) && s.ends_with(".png"))
            .map(str::to_owned)
            .collect();
        if pending.is_empty() {
            continue;
        }
        if !package.has(&catalog) {
            return Err(CATALOG.into());
        }
        let rows: Vec<Picture> = records(package, &catalog, ctx, budget)?;
        for row in rows {
            let id = row.meta.id.to_ascii_lowercase();
            let original = format!("{section}/image/{id}.png");
            let thumb = format!("{section}/preview/{id}.png");
            if !package.has(&original) {
                *skipped += usize::from(package.has(&thumb));
                continue;
            }
            if !pending.remove(&original) || !ids.insert(id) {
                return Err("旧版素材编号重复".into());
            }
            let encoded = image(package, row, &original, &thumb, budget - budget / 4, ctx)?;
            total += encoded.len() as u64;
            if total > 1024 * MIB as u64 {
                return Err("本次素材总量超过 1 GiB，请分包导入".into());
            }
            // Private temporary files are named by the OS. Archive paths and
            // IDs never become staging paths. TempPath also cleans up on error.
            let mut file = NamedTempFile::new_in(data).map_err(|_| DISK)?;
            file.write_all(&encoded).map_err(|_| DISK)?;
            result.push(Staged { file: file.into_temp_path(), bytes: encoded.len() });
        }
        if !pending.is_empty() {
            return Err("素材原图未被同目录的索引收录".into());
        }
    }
    Ok(result)
}

pub(super) fn install(
    lib: &Library, entries: Vec<Staged>, budget: usize, ctx: &Context,
) -> Result<Collection, String> {
    let mut result = Collection::default();
    for Staged { file, bytes } in entries {
        ctx.checkpoint()?;
        if bytes > budget / 2 {
            return Err(BUDGET.into());
        }
        let mut input = File::open(&file).map_err(|_| DISK)?;
        if input.metadata().map_err(|_| DISK)?.len() != bytes as u64 {
            return Err(DISK.into());
        }
        let mut raw = vec![0; bytes];
        input.read_exact(&mut raw).map_err(|_| DISK)?;
        drop(input);
        let item = Material::decode(raw)?;
        result.cards.push(lib.store(item)?);
    }
    Ok(result)
}
