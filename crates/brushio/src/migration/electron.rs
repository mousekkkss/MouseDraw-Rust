//! Offline Electron backup support. Only the original application origin,
//! exact brush databases, store names and key types may select a value.
//! https://chromium.googlesource.com/chromium/src/+/main/content/browser/indexed_db/docs/leveldb_coding_scheme.md
//! https://chromium.googlesource.com/chromium/src/+/main/third_party/blink/renderer/modules/indexeddb/idb_value_wrapping.cc
use super::{
    level::{self, Bytes, Records},
    *,
};
use std::borrow::Cow;

const BAD: &str = "旧版笔刷数据库标识或记录格式错误";
const MISSING: &str = "没有找到匹配的旧版笔尖外置数据，已跳过相关记录";
const ORIGIN: &str = "mousedraw_local_0@1";
const CURRENT: &str = "mousedraw_local_0.indexeddb.leveldb/CURRENT";
const LOCAL: &str = "Local Storage/leveldb/CURRENT";
const WRAPPER: &str = "application/vnd.blink-idb-value-wrapper";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Store {
    Brushes,
    Slots,
}

type Stores = BTreeMap<(u64, u64), Store>;

fn integer(bytes: &[u8]) -> Parse<u64> {
    if !(1..=8).contains(&bytes.len()) {
        return Err(BAD.into());
    }
    let mut out = [0; 8];
    out[..bytes.len()].copy_from_slice(bytes);
    Ok(u64::from_le_bytes(out))
}

fn read_string(bytes: &mut Bytes<'_>) -> Parse<String> {
    let n = bytes.size()?;
    if n > 768 {
        return Err(BAD.into());
    }
    v8::utf16(bytes.take(n * 2)?, true)
}

fn dom_text(raw: &[u8]) -> Parse<String> {
    let (&format, data) = raw.split_first().ok_or(BAD)?;
    match format {
        0 => v8::utf16(data, false),
        1 => Ok(data.iter().map(|&n| char::from(n)).collect()),
        _ => Err(BAD.into()),
    }
}

fn local_key(key: &[u8]) -> Option<String> {
    let suffix = key.strip_prefix(b"_mousedraw://local\0")?;
    if suffix.len() > 80 {
        return None;
    }
    let key = dom_text(suffix).ok()?;
    desktop::known_preference(&key).then_some(key)
}

fn prefix(bytes: &mut Bytes<'_>) -> Parse<(u64, u64, u8)> {
    let header = bytes.byte()? as usize;
    let database = integer(bytes.take(1 + (header >> 5))?)?;
    let store = integer(bytes.take(1 + ((header >> 2) & 7))?)?;
    if header & 3 != 0 {
        return Err(BAD.into());
    }
    Ok((database, store, bytes.byte()?))
}

enum Metadata {
    Database(Store),
    Name(u64, u64),
}

fn metadata(key: &[u8]) -> Option<Metadata> {
    let mut bytes = Bytes(key);
    match prefix(&mut bytes).ok()? {
        (0, 0, 0) if bytes.byte().ok()? == 201 && read_string(&mut bytes).ok()? == ORIGIN => {
            let store = match read_string(&mut bytes).ok()?.as_str() {
                "MouseDraw" => Store::Brushes,
                "MouseDraw-ToolTips" => Store::Slots,
                _ => return None,
            };
            bytes.0.is_empty().then_some(Metadata::Database(store))
        }
        (db, 0, 0) if db > 0 && bytes.byte().ok()? == 50 => {
            let store = bytes.var().ok()?;
            (store > 0 && bytes.0 == [0]).then_some(Metadata::Name(db, store))
        }
        _ => None,
    }
}

fn stores(records: &Records) -> Parse<Stores> {
    let mut databases = BTreeMap::new();
    for (key, value) in records {
        if let Some(Metadata::Database(kind)) = metadata(key) {
            let database = integer(value)?;
            if database == 0 || databases.insert(database, kind).is_some() {
                return Err(BAD.into());
            }
        }
    }
    let mut stores = Stores::new();
    for (key, value) in records {
        let Some(Metadata::Name(db, store)) = metadata(key) else {
            continue;
        };
        let Some(&kind) = databases.get(&db) else {
            continue;
        };
        if value.len() > 32 {
            continue;
        }
        let expected = if kind == Store::Brushes {
            "brushes"
        } else {
            "slots"
        };
        if v8::utf16(value, true)? == expected {
            if stores.values().any(|v| *v == kind) {
                return Err(BAD.into());
            }
            stores.insert((db, store), kind);
        }
    }
    Ok(stores)
}

struct Record {
    db: u64,
    store: Store,
    id: String,
    index: u8,
    index_offset: usize,
}

fn record(key: &[u8], targets: &Stores) -> Option<Record> {
    let mut bytes = Bytes(key);
    let (db, object, index) = prefix(&mut bytes).ok()?;
    let store = *targets.get(&(db, object))?;
    let index_offset = key.len() - bytes.0.len() - 1;
    if !matches!(index, 1..=3) || bytes.byte().ok()? != 1 {
        return None;
    }
    let id = read_string(&mut bytes).ok()?;
    if !bytes.0.is_empty()
        || !valid_id(&id)
        || (store == Store::Slots && !matches!(id.as_str(), "brush" | "eraser" | "smudge"))
    {
        return None;
    }
    Some(Record {
        db,
        store,
        id,
        index,
        index_offset,
    })
}

fn wrapper(
    source: &mut Source<'_>,
    current: &str,
    db: u64,
    meta: &[u8],
    header: &[u8],
) -> Parse<Vec<u8>> {
    let mut head = Bytes(header);
    let len = head.size()?;
    // Brush records contain inline image strings. Reject lists of attachments,
    // files and file handles. Only a single Blink value-wrapper blob is valid.
    if len > 32 * MIB || head.var()? != 0 || !head.0.is_empty() {
        return Err(MISSING.into());
    }
    let mut bytes = Bytes(meta);
    if bytes.byte()? != 0 {
        return Err(MISSING.into());
    }
    let number = bytes.var()?;
    if number == 0
        || read_string(&mut bytes)? != WRAPPER
        || bytes.size()? != len
        || !bytes.0.is_empty()
    {
        return Err(MISSING.into());
    }
    let base = current.strip_suffix(".leveldb/CURRENT").ok_or(BAD)?;
    let id = (number >> 8) & 255;
    let path = format!("{base}.blob/{db:x}/{id:02x}/{number:x}");
    let data = source.read(&path, len).map_err(|e| match e {
        Problem::Limit(_) => e,
        _ => Problem::Invalid(MISSING),
    })?;
    if data.len() != len {
        return Err(MISSING.into());
    }
    Ok(data)
}

impl Builder {
    fn read_local(
        &mut self,
        source: &mut Source<'_>,
        current: &str,
        budget: &mut Budget,
    ) -> Parse<()> {
        let data = level::read(source, current, budget, |k| local_key(k).is_some())?;
        for (key, value) in data {
            let Some(name) = local_key(&key) else {
                continue;
            };
            if value.len() > 8 * MIB {
                return Err(BAD.into());
            }
            let result =
                dom_text(&value).and_then(|text| self.local(&name, Value::String(text), budget));
            self.recover(result)?;
        }
        Ok(())
    }

    fn read_indexed(
        &mut self,
        source: &mut Source<'_>,
        current: &str,
        budget: &mut Budget,
    ) -> Parse<()> {
        // Names and IDs are assigned by the old database, so inferring an
        // object-store number from creation order could expose unrelated data.
        let meta = level::read(source, current, budget, |k| metadata(k).is_some())?;
        let targets = stores(&meta)?;
        if targets.is_empty() {
            return Ok(());
        }
        let data = level::read(source, current, budget, |k| record(k, &targets).is_some())?;
        for (key, value) in &data {
            let Some(item) = record(key, &targets).filter(|r| r.index == 1) else {
                continue;
            };
            let result = (|| {
                let mut body = Bytes(value);
                let version = body.var()?;
                let mut sibling = key.clone();
                sibling[item.index_offset] = 2;
                let entry = data.get(&sibling).ok_or(BAD)?;
                if version == 0 || integer(entry)? != version {
                    return Err(BAD.into());
                }
                let mut payload = Cow::Borrowed(body.0);
                if let Some(header) = body.0.strip_prefix(&[0xff, 17, 1]) {
                    sibling[item.index_offset] = 3;
                    let meta = data.get(&sibling).ok_or(MISSING)?;
                    payload = Cow::Owned(wrapper(source, current, item.db, meta, header)?);
                }
                if let Some(encoded) = payload.strip_prefix(&[0xff, 17, 2]) {
                    payload = Cow::Owned(level::snappy(encoded, budget)?);
                }
                let raw = v8::value(&payload, budget)?;
                match item.store {
                    Store::Brushes => {
                        if settings::text(&raw, "id") != item.id {
                            return Err(BAD.into());
                        }
                        self.record(&item.id, &raw, budget)?;
                    }
                    Store::Slots => self.tips(&item.id, raw),
                }
                Ok(())
            })();
            self.recover(result)?;
        }
        Ok(())
    }

    pub(super) fn electron(&mut self, source: &mut Source<'_>, budget: &mut Budget) -> Parse<()> {
        let paths = source.names(Kind::Database);
        let candidates = |suffix: &str| {
            paths
                .iter()
                .filter(|path| {
                    path.strip_suffix(suffix)
                        .is_some_and(|prefix| prefix.is_empty() || prefix.ends_with('/'))
                })
                .collect::<Vec<_>>()
        };
        let db = candidates(CURRENT);
        let local = candidates(LOCAL);
        if db.len() > 1 || local.len() > 1 {
            return Err("请每次仅选择一个旧版桌面备份，避免不同档案的笔刷相互覆盖".into());
        }
        if let Some(current) = db.first() {
            let result = self.read_indexed(source, current, budget);
            self.recover(result)?;
        }
        if let Some(current) = local.first() {
            if let Some(indexed) = db.first() {
                let parent = indexed.strip_suffix(CURRENT).ok_or(BAD)?;
                let parent = parent.strip_suffix("IndexedDB/").unwrap_or(parent);
                if current.strip_suffix(LOCAL) != Some(parent) {
                    return Err("两个旧版数据库不属于同一备份，已忽略对应工具偏好".into());
                }
            }
            let result = self.read_local(source, current, budget);
            self.recover(result)?;
        }
        Ok(())
    }
}
