//! Explicit, offline migration of the v1 material catalogues. Original brush
//! payloads identify previews only. Explicit optional bundles are handed
//! back to the application's ordinary brush importer, not decoded here.
mod archive;
mod brushes;
mod pictures;
#[cfg(test)]
mod tests;

use archive::Package;
use mousedraw_materials::{Collection, Context, Library};
use serde::{Deserialize, de::DeserializeOwned};
use sha2::{Digest, Sha256};
use std::path::Path;

const MIB: usize = 1024 * 1024;
const CATALOG: &str = "旧版素材索引缺失、损坏或与内容不符";
const BUDGET: &str = "素材超过本次可用内存，请按分类拆成多个 ZIP 分次导入";
const MAX_RECORDS: usize = 4096;

#[derive(Default)]
pub(super) struct Imported {
    pub(super) collection: Collection,
    pub(super) previews: usize,
    pub(super) skipped: usize,
    pub(super) packs: Vec<Pack>,
}

/// The caller keeps this guard until the regular brush worker finishes.
/// Only a generated filename and a validated suffix reach that worker.
pub(super) struct Pack {
    pub(super) hash: String,
    pub(super) path: tempfile::TempPath,
}

#[derive(Deserialize)]
struct List<T> {
    version: u32,
    records: Vec<T>,
}

fn manifest<T: DeserializeOwned>(
    package: &mut Package, key: &str, ctx: &Context, budget: usize,
) -> Result<T, String> {
    // The index may be repeated verbatim across split ZIPs. Do not accumulate
    // all four JSON documents or include arbitrary fields in a returned card.
    let bytes = package.read(key, (4 * MIB).min(budget / 8), ctx)?;
    let bytes = bytes.strip_prefix(b"\xef\xbb\xbf").unwrap_or(&bytes);
    serde_json::from_slice(bytes).map_err(|_| CATALOG.into())
}

fn records<T: DeserializeOwned>(
    package: &mut Package, key: &str, ctx: &Context, budget: usize,
) -> Result<Vec<T>, String> {
    let list: List<T> = manifest(package, key, ctx, budget)?;
    if list.version != 1 || list.records.len() > MAX_RECORDS {
        return Err(CATALOG.into());
    }
    Ok(list.records)
}

fn digest(bytes: &[u8]) -> String {
    format!("{:x}", Sha256::digest(bytes))
}

fn hash(text: &str) -> Result<String, String> {
    if text.len() != 64 || !text.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err(CATALOG.into());
    }
    Ok(text.to_ascii_lowercase())
}

pub(super) fn import(
    lib: &Library,
    data: &Path,
    path: &Path,
    budget: usize,
    ctx: &Context,
) -> Result<Imported, String> {
    ctx.checkpoint()?;
    if data.as_os_str().is_empty() {
        return Err("需要本机素材目录".into());
    }
    let mut package = Package::open(path, budget, ctx)?;
    let budget = budget.checked_sub(package.cost).ok_or(BUDGET)?;
    if budget < 8 * MIB {
        return Err(BUDGET.into());
    }

    // No asset becomes visible until every supplied original and thumbnail
    // has been checked. During publication each item is atomic, recoverable
    // by rerunning the same package after a cancellation or I/O error.
    let mut result = Imported::default();
    let images = pictures::prepare(&mut package, data, budget, ctx, &mut result.skipped)?;
    let (brushes, packs) = brushes::prepare(&mut package, data, budget, ctx, &mut result.skipped)?;
    if images.is_empty() && brushes.is_empty() && packs.is_empty() {
        return Err("ZIP 内没有可导入的旧版素材或笔刷预览，请保留素材子目录和索引".into());
    }
    ctx.checkpoint()?;
    result.previews = brushes::install(brushes, &mut package, data, budget, ctx)?;
    drop(package);
    result.collection = pictures::install(lib, images, budget, ctx)?;
    result.packs = packs;
    Ok(result)
}
