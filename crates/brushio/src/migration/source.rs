//! The caller supplies either one directory or one ZIP buffer. A file name in
//! the backup may only select an existing entry in this bounded catalogue.
use super::*;
use crate::archive::{self, Pack};
use std::{fs, io::Read, path::PathBuf};

const IO: &str = "无法只读访问所选备份，请关闭旧版并检查目录权限";
const TOO_LARGE: &str = "所选备份超过读取上限，请单独选择笔刷目录或拆分备份";
const LEGACY_DB: &str = "mousedraw_local_0.indexeddb.leveldb";
const LEGACY_BLOBS: &str = "mousedraw_local_0.indexeddb.blob";

pub(super) fn leaf(path: &str) -> &str {
    path.rsplit('/').next().unwrap_or_default()
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Kind {
    Brush,
    Record,
    Local,
    Tips,
    Native,
    Database,
}

pub(super) fn kind(path: &str) -> Option<Kind> {
    let name = leaf(path).to_ascii_lowercase();
    match name.as_str() {
        "brushes.json" | "mousedraw.brushes.json" | "mousedraw-brushes.json" => Some(Kind::Record),
        "localstorage.json" => Some(Kind::Local),
        "mousedraw-tooltips.slots.json" => Some(Kind::Tips),
        "studio.pen.xml" => Some(Kind::Native),
        _ => {
            let ext = name.rsplit_once('.').map_or("", |(_, ext)| ext);
            if matches!(
                ext,
                "mdbrush" | "prbr" | "przp" | "sut" | "sutg" | "abr" | "tool"
            ) {
                Some(Kind::Brush)
            } else if path
                .split('/')
                .any(|s| s.eq_ignore_ascii_case(LEGACY_DB) || s.eq_ignore_ascii_case(LEGACY_BLOBS))
                || path.to_ascii_lowercase().contains("local storage/leveldb/")
            {
                Some(Kind::Database)
            } else {
                None
            }
        }
    }
}

fn allowed_dir(name: &str, parent: &str) -> bool {
    let lower = name.to_ascii_lowercase();
    match lower.as_str() {
        "files" | "shared_prefs" | "笔刷" | "brushes" | "native-brushes" | "prbr" | "indexeddb"
        | "local storage" | LEGACY_DB | LEGACY_BLOBS => true,
        "leveldb" => leaf(parent).eq_ignore_ascii_case("local storage"),
        _ => {
            parent
                .split('/')
                .any(|d| d.eq_ignore_ascii_case(LEGACY_BLOBS))
                && !name.is_empty()
                && name.len() <= 16
                && name.bytes().all(|b| b.is_ascii_hexdigit())
        }
    }
}

fn linked(meta: &fs::Metadata) -> bool {
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        const REPARSE_POINT: u32 = 0x400;
        if meta.file_attributes() & REPARSE_POINT != 0 {
            return true;
        }
    }
    meta.file_type().is_symlink()
}

fn read_file(path: &Path, root: &Path, limit: usize) -> Parse<Vec<u8>> {
    let real = path.canonicalize().map_err(|_| IO)?;
    if !real.starts_with(root) {
        return Err(IO.into());
    }
    let mut options = fs::OpenOptions::new();
    options.read(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK);
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        const OPEN_REPARSE_POINT: u32 = 0x0020_0000;
        options.custom_flags(OPEN_REPARSE_POINT);
    }
    let file = options.open(path).map_err(|_| IO)?;
    let metadata = file.metadata().map_err(|_| IO)?;
    if linked(&metadata) || !metadata.is_file() {
        return Err(IO.into());
    }
    if metadata.len() > limit as u64 {
        return Err(Problem::Limit(TOO_LARGE));
    }
    let mut data = Vec::new();
    file.take(limit as u64 + 1)
        .read_to_end(&mut data)
        .map_err(|_| IO)?;
    if data.len() > limit {
        return Err(Problem::Limit(TOO_LARGE));
    }
    if data.len() as u64 != metadata.len() {
        return Err("备份在读取期间发生变化".into());
    }
    Ok(data)
}

enum Storage<'a> {
    Folder { root: PathBuf, paths: Vec<PathBuf> },
    Archive(Box<Pack<'a>>),
}

pub(super) struct Source<'a> {
    storage: Storage<'a>,
    entries: BTreeMap<String, usize>,
    remaining: usize,
}

impl<'a> Source<'a> {
    pub(super) fn zip(data: &'a [u8], budget: &mut Budget) -> Parse<Self> {
        let pack = Pack::open(data, budget)?;
        let entries = pack
            .names
            .iter()
            .enumerate()
            .filter(|(_, name)| {
                !name.ends_with('/') && !name.starts_with("__MACOSX/") && kind(name).is_some()
            })
            .map(|(i, name)| (name.clone(), i))
            .collect();
        Ok(Self {
            storage: Storage::Archive(Box::new(pack)),
            entries,
            remaining: MAX_FILE_BYTES * 2,
        })
    }

    pub(super) fn directory(path: &Path, budget: &mut Budget) -> Parse<Self> {
        if !path.is_absolute() || path.parent().is_none() {
            return Err("请选择具体的本机笔刷或备份目录".into());
        }
        #[cfg(windows)]
        {
            use std::path::{Component, Prefix};
            if !matches!(path.components().next(), Some(Component::Prefix(prefix)) if
                matches!(prefix.kind(), Prefix::Disk(_) | Prefix::VerbatimDisk(_)))
            {
                return Err("请选择本机磁盘目录".into());
            }
        }
        let meta = path.symlink_metadata().map_err(|_| IO)?;
        if !meta.is_dir() || linked(&meta) {
            return Err("请直接选择目录，不能选择链接".into());
        }
        let root = path.canonicalize().map_err(|_| IO)?;
        let base = root
            .file_name()
            .and_then(|s| s.to_str())
            .unwrap_or("")
            .to_ascii_lowercase();
        let prefix = match base.as_str() {
            LEGACY_DB | LEGACY_BLOBS | "local storage" | "笔刷" | "native-brushes" | "prbr" => {
                base
            }
            _ => String::new(),
        };
        let mut pending = vec![(root.clone(), prefix, 0_u8)];
        let mut entries = BTreeMap::new();
        let mut paths = Vec::new();
        let mut names_left = 12_288;
        while let Some((dir, prefix, depth)) = pending.pop() {
            if !dir.canonicalize().map_err(|_| IO)?.starts_with(&root) {
                return Err(IO.into());
            }
            for entry in fs::read_dir(dir).map_err(|_| IO)? {
                debit(&mut names_left, 1, "备份条目太多，请缩小所选目录范围")?;
                let entry = entry.map_err(|_| IO)?;
                let Ok(name) = entry.file_name().into_string() else {
                    continue;
                };
                if name.starts_with('.') {
                    continue;
                }
                let relative = if prefix.is_empty() {
                    name.clone()
                } else {
                    format!("{prefix}/{name}")
                };
                if !archive::safe(&relative) {
                    continue;
                }
                let file_type = entry.file_type().map_err(|_| IO)?;
                if file_type.is_dir() {
                    if depth < 5
                        && allowed_dir(&name, &prefix)
                        && !linked(&entry.path().symlink_metadata().map_err(|_| IO)?)
                    {
                        pending.push((entry.path(), relative, depth + 1));
                    }
                } else if file_type.is_file()
                    && kind(&relative).is_some()
                    && !linked(&entry.path().symlink_metadata().map_err(|_| IO)?)
                {
                    debit(&mut budget.files, 1, "备份中的笔刷或存储文件过多")?;
                    entries.insert(relative, paths.len());
                    paths.push(entry.path());
                }
            }
        }
        Ok(Self {
            storage: Storage::Folder { root, paths },
            entries,
            remaining: MAX_FILE_BYTES * 2,
        })
    }

    pub(super) fn names(&self, accept: Kind) -> Vec<String> {
        self.entries
            .keys()
            .filter(|s| kind(s) == Some(accept))
            .cloned()
            .collect()
    }

    pub(super) fn read(&mut self, name: &str, limit: usize) -> Parse<Vec<u8>> {
        let index = *self.entries.get(name).ok_or(IO)?;
        let limit = limit.min(self.remaining);
        let data = match &mut self.storage {
            Storage::Folder { root, paths } => read_file(paths.get(index).ok_or(IO)?, root, limit)?,
            Storage::Archive(pack) => pack.read(index)?,
        };
        if data.len() > limit {
            return Err(Problem::Limit(TOO_LARGE));
        }
        debit(&mut self.remaining, data.len(), TOO_LARGE)?;
        Ok(data)
    }
}
