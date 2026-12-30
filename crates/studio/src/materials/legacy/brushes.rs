//! A brush preview belongs to a source digest, not a filename or the display
//! title. A user-created map can additionally target exact slots in bundles.
use super::{CATALOG, Context, MAX_RECORDS, MIB, Pack, Package, digest, hash, manifest, records};
use mousedraw_materials::PreparedPreview;
use serde::Deserialize;
use std::{collections::{BTreeMap, BTreeSet}, path::Path};

#[derive(Deserialize)]
struct Alias {
    source: String,
    pack: String,
    index: u32,
}
#[derive(Deserialize)]
struct Download {
    #[serde(rename = "type")]
    kind: String,
    mid: u64,
    preview: String,
    sha256: String,
    size: usize,
}
#[derive(Deserialize)]
struct Brush {
    mid: u64,
    sha256: String,
    #[serde(default)]
    size: Option<usize>,
}
#[derive(Deserialize)]
struct Prbr {
    id: serde_json::Value,
    hash: String,
}

type Aliases = BTreeMap<String, Vec<String>>;

fn aliases(package: &mut Package, ctx: &Context, budget: usize) -> Result<Aliases, String> {
    let key = "preview-map.json";
    let mut map = Aliases::new();
    if package.has(key) {
        let mut targets = BTreeMap::new();
        for a in records::<Alias>(package, key, ctx, budget)? {
            let source = hash(&a.source)?;
            let target = format!("{}-{}", hash(&a.pack)?, a.index);
            if let Some(previous) = targets.insert(target.clone(), source.clone()) {
                if previous != source {
                    return Err("同一笔刷序号对应多张不同来源的预览图".into());
                }
                continue;
            }
            map.entry(source).or_default().push(target);
        }
    }
    Ok(map)
}

struct Link {
    source: String,
    path: String,
    expected: Option<(String, usize)>,
}

fn identify(
    package: &mut Package, file: &str, indexed: Option<(String, Option<usize>)>, ctx: &Context,
) -> Result<Option<String>, String> {
    if package.has(file) {
        let (actual, bytes) = package.fingerprint(file, ctx)?;
        if let Some((expected, size)) = indexed
            && (actual != expected || size.is_some_and(|n| n != bytes))
        {
            return Err("笔刷文件与离线索引不符".into());
        }
        return Ok(Some(actual));
    }
    Ok(indexed.map(|(source, _)| source))
}

fn downloads(
    package: &mut Package, ctx: &Context, budget: usize, links: &mut Vec<Link>, skipped: &mut usize,
) -> Result<(), String> {
    if !package.names().any(|s| s.starts_with("downloads/preview/")) {
        return Ok(());
    }
    let key = "downloads/brushes.json";
    let mut indexed = BTreeMap::new();
    if package.has(key) {
        let brushes: Vec<Brush> = manifest(package, key, ctx, budget)?;
        if brushes.len() > MAX_RECORDS {
            return Err(CATALOG.into());
        }
        for b in brushes {
            if indexed.insert(b.mid, (hash(&b.sha256)?, b.size)).is_some() {
                return Err("下载笔刷索引中有重复编号".into());
            }
        }
    }
    let catalog = "downloads/catalog.json";
    if !package.has(catalog) {
        return Err(CATALOG.into());
    }
    for item in records::<Download>(package, catalog, ctx, budget)? {
        let path = item.preview.replace('\\', "/").to_ascii_lowercase();
        let path = path.strip_prefix("./").unwrap_or(&path);
        let stem = format!("downloads/preview/{}.", item.mid);
        if !path.strip_prefix(&stem).is_some_and(|ext| matches!(ext, "png" | "jpg" | "jpeg" | "webp")) {
            return Err(CATALOG.into());
        }
        if !package.has(path) {
            continue;
        }
        if item.kind != "brush" {
            // Other legacy entries preview workspace/ruler actions, not
            // usable brushes. Do not turn them into image or brush cards.
            *skipped += 1;
            continue;
        }
        let file = format!("downloads/brush/{}.mdbrush", item.mid);
        let Some(source) = identify(package, &file, indexed.remove(&item.mid), ctx)? else {
            *skipped += 1;
            continue;
        };
        links.push(Link {
            source, path: path.into(), expected: Some((hash(&item.sha256)?, item.size)),
        });
    }
    Ok(())
}

fn prbr(
    package: &mut Package, ctx: &Context, budget: usize, links: &mut Vec<Link>, skipped: &mut usize,
) -> Result<(), String> {
    let names: Vec<_> = package.names()
        .filter(|s| s.starts_with("prbr/") && s.ends_with(".png"))
        .map(str::to_owned)
        .collect();
    if names.is_empty() {
        return Ok(());
    }
    let mut indexed = BTreeMap::new();
    if package.has("prbr/catalog.json") {
        let rows: Vec<Prbr> = manifest(package, "prbr/catalog.json", ctx, budget)?;
        if rows.len() > MAX_RECORDS {
            return Err(CATALOG.into());
        }
        for row in rows {
            let id = match row.id {
                serde_json::Value::String(s) => s.to_ascii_lowercase(),
                serde_json::Value::Number(n) => n.to_string(),
                _ => return Err(CATALOG.into()),
            };
            if indexed.insert(id, (hash(&row.hash)?, None)).is_some() {
                return Err(CATALOG.into());
            }
        }
    }
    for path in names {
        let id = &path["prbr/".len()..path.len() - 4];
        let file = format!("prbr/{id}.prbr");
        let Some(source) = identify(package, &file, indexed.remove(id), ctx)? else {
            *skipped += 1;
            continue;
        };
        links.push(Link { source, path, expected: None });
    }
    Ok(())
}

pub(super) struct Staged {
    keys: Vec<String>,
    source: String,
    fingerprint: String,
    image: Option<PreparedPreview>,
}

fn bundles(
    package: &mut Package, data: &Path, ctx: &Context, aliases: &Aliases,
) -> Result<Vec<Pack>, String> {
    let names: Vec<_> = package.names().filter(|s| s.starts_with("packs/"))
        .map(str::to_owned).collect();
    if names.len() > 16 {
        return Err("单个素材 ZIP 最多包含 16 个笔刷包".into());
    }
    let expected: BTreeSet<_> = aliases.values().flatten()
        .filter_map(|key| key.split_once('-').map(|(hash, _)| hash))
        .collect();
    let mut packs = Vec::new();
    let mut installed = BTreeSet::new();
    for name in names {
        let pack = package.bundle(&name, data, ctx)?;
        if !expected.contains(pack.hash.as_str()) {
            return Err("笔刷包未登记或与预览映射清单的摘要不一致".into());
        }
        if installed.insert(pack.hash.clone()) {
            packs.push(pack);
        }
    }
    Ok(packs)
}

pub(super) fn prepare(
    package: &mut Package, data: &Path, budget: usize, ctx: &Context, skipped: &mut usize,
) -> Result<(Vec<Staged>, Vec<Pack>), String> {
    let mut aliases = aliases(package, ctx, budget)?;
    let packs = bundles(package, data, ctx, &aliases)?;
    let mut links = Vec::new();
    downloads(package, ctx, budget, &mut links, skipped)?;
    prbr(package, ctx, budget, &mut links, skipped)?;
    let mut seen = BTreeMap::new();
    let mut result = Vec::new();
    let mut free = budget / 4;
    let mut total = 0u64;
    for link in links {
        let bytes = package.read(&link.path, (8 * MIB).min(budget / 2), ctx)?;
        let fingerprint = digest(&bytes);
        if let Some((expected, size)) = link.expected
            && (expected != fingerprint || size != bytes.len())
        {
            return Err("下载笔刷预览图校验失败".into());
        }
        if let Some(old) = seen.insert(link.source.clone(), fingerprint.clone()) {
            if old != fingerprint {
                return Err("同一原始笔刷有多组不同的预览图".into());
            }
            continue;
        }
        let mut keys = aliases.remove(&link.source).unwrap_or_default();
        keys.push(link.source);
        let image = PreparedPreview::new(&bytes, budget / 2, ctx)?;
        total += (image.memory() as u64).saturating_mul(keys.len() as u64);
        if total > 1024 * MIB as u64 {
            return Err("本次笔刷预览超过 1 GiB，请分包导入".into());
        }
        // Keep a small decoded cache. Oversized batches re-open only the
        // excess entries and verify their bytes before installing anything.
        let image = if image.memory() <= free {
            free -= image.memory();
            Some(image)
        } else {
            None
        };
        result.push(Staged { keys, source: link.path, fingerprint, image });
    }
    Ok((result, packs))
}

pub(super) fn install(
    staged: Vec<Staged>, package: &mut Package, data: &Path, budget: usize, ctx: &Context,
) -> Result<usize, String> {
    let count = staged.len();
    for entry in staged {
        let image = if let Some(item) = entry.image {
            item
        } else {
            let bytes = package.read(&entry.source, (8 * MIB).min(budget / 2), ctx)?;
            if digest(&bytes) != entry.fingerprint {
                return Err(CATALOG.into());
            }
            PreparedPreview::new(&bytes, budget / 2, ctx)?
        };
        for key in entry.keys {
            image.store(data, &key, ctx)?;
        }
    }
    Ok(count)
}
