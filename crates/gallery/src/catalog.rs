use crate::{CHANGED, INVALID, MAX, Result, TOO_MANY, files, io};
use mousedraw_workset::Context;
use std::{
    collections::BTreeMap,
    fs::{self, File, Metadata},
    path::{Path, PathBuf},
    sync::Arc,
    time::UNIX_EPOCH,
};

pub fn parent(path: &str) -> &str {
    path.rsplit_once('/').map_or("", |p| p.0)
}
pub fn leaf(path: &str) -> &str {
    path.rsplit('/').next().unwrap_or(path)
}
pub fn extension(path: &str) -> String {
    leaf(path)
        .rsplit_once('.')
        .map_or(String::new(), |(_, e)| e.to_ascii_lowercase())
}
pub fn image_file(path: &str) -> bool {
    matches!(
        extension(path).as_str(),
        "png" | "jpg" | "jpeg" | "webp" | "gif" | "bmp" | "tif" | "tiff"
    )
}
pub fn project_file(path: &str) -> bool {
    matches!(
        extension(path).as_str(),
        "mds" | "mdraw" | "mdbook" | "psd" | "psb" | "clip" | "ora" | "svg"
    ) || mousedraw_interchange::camera::extension(&extension(path))
}
pub(crate) fn classify(path: &str, folder: bool) -> Option<Kind> {
    if folder {
        Some(Kind::Folder)
    } else if project_file(path) {
        Some(Kind::Project)
    } else if image_file(path) {
        Some(Kind::Picture)
    } else if matches!(extension(path).as_str(), "mdmaterial" | "mdmaterials") {
        Some(Kind::Other)
    } else {
        None
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Kind {
    Project,
    Picture,
    Other,
    Folder,
    Stack,
    Study(u8),
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct Stamp {
    len: u64,
    modified: u128,
    created: u128,
    id: (u64, u64),
}
impl Stamp {
    pub(crate) fn read(m: &Metadata) -> Self {
        let nanos = |s: std::io::Result<std::time::SystemTime>| {
            s.ok()
                .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
                .unwrap_or_default()
                .as_nanos()
        };
        #[cfg(unix)]
        let id = {
            use std::os::unix::fs::MetadataExt;
            (m.dev(), m.ino())
        };
        #[cfg(not(unix))]
        let id = (0, 0);
        Self {
            len: m.len(),
            modified: nanos(m.modified()),
            created: nanos(m.created()),
            id,
        }
    }
}

#[derive(Clone, Debug)]
pub struct Card {
    /// IDs of virtual stacks and recycle entries cannot be filesystem paths.
    pub key: String,
    pub path: String,
    pub title: String,
    pub kind: Kind,
    pub bytes: u64,
    pub time: u64,
    pub stamp: Stamp,
    pub members: Vec<Arc<Card>>,
}
impl Card {
    pub(crate) fn entry(path: String, m: &Metadata) -> Option<Self> {
        let kind = classify(&path, m.is_dir())?;
        let title = if kind == Kind::Project
            && matches!(extension(&path).as_str(), "mds" | "mdraw" | "mdbook")
        {
            leaf(&path).rsplit_once('.').map_or(leaf(&path), |p| p.0)
        } else {
            leaf(&path)
        }
        .to_owned();
        let stamp = Stamp::read(m);
        Some(Self {
            key: path.clone(),
            path,
            title,
            kind,
            bytes: if m.is_dir() { 0 } else { m.len() },
            time: (stamp.modified / 1_000_000) as u64,
            stamp,
            members: vec![],
        })
    }
    pub fn study(i: usize) -> Arc<Self> {
        let (title, _) = crate::STUDIES[i.min(crate::STUDIES.len() - 1)];
        let key = format!(":study/{i}");
        Arc::new(Self {
            path: key.clone(),
            key,
            title: title.into(),
            kind: Kind::Study(i as u8),
            bytes: 0,
            time: 0,
            stamp: Stamp::default(),
            members: vec![],
        })
    }
    pub fn source(&self) -> &Self {
        self.members.first().map_or(self, AsRef::as_ref)
    }
    pub fn virtual_row(&self) -> bool {
        matches!(self.kind, Kind::Study(_) | Kind::Stack)
    }
    pub fn previewable(&self) -> bool {
        matches!(self.kind, Kind::Study(_) | Kind::Picture)
            || self.kind == Kind::Project
                && matches!(extension(&self.path).as_str(), "mds" | "mdraw" | "clip")
    }
    pub fn label(&self) -> String {
        match self.kind {
            Kind::Study(_) => "内置练习图".into(),
            Kind::Folder => "文件夹".into(),
            Kind::Stack => "工程堆叠".into(),
            _ => match extension(&self.path).as_str() {
                "mds" => "MDS 工程".into(),
                "mdraw" => "旧版工程".into(),
                "mdbook" => "多页漫画".into(),
                "mdmaterial" => "绘画素材".into(),
                "mdmaterials" => "素材分类".into(),
                ext => ext.to_ascii_uppercase(),
            },
        }
    }
    pub(crate) fn matches(&self, m: &Metadata) -> Result<()> {
        if linked(m) || m.is_dir() != (self.kind == Kind::Folder) || Stamp::read(m) != self.stamp {
            return Err(CHANGED.into());
        }
        Ok(())
    }
    pub(crate) fn read(&self, root: &Path) -> Result<File> {
        if self.virtual_row() || self.kind == Kind::Folder || self.path != self.key {
            return Err(INVALID.into());
        }
        let path = resolve(root, &self.path)?;
        let mut opts = fs::OpenOptions::new();
        opts.read(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            opts.custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK);
        }
        #[cfg(windows)]
        {
            use std::os::windows::fs::OpenOptionsExt;
            opts.custom_flags(0x00200000).share_mode(1);
        }
        let file = opts.open(path).map_err(io)?;
        mousedraw_workset::try_lock_shared(&file).map_err(|_| CHANGED)?;
        let m = file.metadata().map_err(io)?;
        if !m.is_file() {
            return Err(INVALID.into());
        }
        self.matches(&m)?;
        Ok(file)
    }
}

#[derive(Default)]
pub struct Bank {
    pub root: PathBuf,
    pub entries: BTreeMap<String, Arc<Card>>,
    pub bin: Vec<Arc<Card>>,
    pub skipped: usize,
}
pub(crate) fn linked(m: &Metadata) -> bool {
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        if m.file_attributes() & 0x400 != 0 {
            return true;
        }
    }
    m.file_type().is_symlink()
}
pub(crate) fn component(name: &str) -> Result<()> {
    if name.is_empty()
        || name.starts_with('.')
        || name.ends_with('.')
        || name.trim() != name
        || name.encode_utf16().count() > 240
        || name.chars().any(|c| {
            c.is_control() || matches!(c, '/' | '\\' | ':' | '?' | '*' | '<' | '>' | '|' | '"')
        })
    {
        return Err(INVALID.into());
    }
    let base = name
        .split('.')
        .next()
        .unwrap_or("")
        .trim_end()
        .to_ascii_uppercase();
    if matches!(
        base.as_str(),
        "CON" | "NUL" | "PRN" | "AUX" | "CONIN$" | "CONOUT$"
    ) || ["COM", "LPT"].iter().any(|v| {
        base.strip_prefix(*v).is_some_and(|t| {
            t.chars().count() == 1
                && t.chars()
                    .any(|c| c.is_ascii_digit() || matches!(c, '¹' | '²' | '³'))
        })
    }) {
        return Err(INVALID.into());
    }
    Ok(())
}
pub(crate) fn validate(path: &str) -> Result<()> {
    if path.len() > 4096 || path.split('/').count() > 48 {
        return Err(INVALID.into());
    }
    for part in path.split('/') {
        component(part)?;
    }
    Ok(())
}
pub(crate) fn join(folder: &str, name: &str) -> Result<String> {
    component(name)?;
    let rel = if folder.is_empty() {
        name.to_string()
    } else {
        format!("{folder}/{name}")
    };
    validate(&rel)?;
    Ok(rel)
}
pub(crate) fn directory(path: &Path) -> Result<()> {
    let m = fs::symlink_metadata(path).map_err(io)?;
    if !m.is_dir() || linked(&m) {
        return Err(INVALID.into());
    }
    Ok(())
}
pub(crate) fn check_root(root: &Path) -> Result<()> {
    if !root.is_absolute()
        || root.parent().is_none()
        || root
            .components()
            .any(|c| matches!(c, std::path::Component::ParentDir))
    {
        return Err("请选择本机工程目录".into());
    }
    for dir in root.ancestors() {
        directory(dir)?;
    }
    Ok(())
}
pub(crate) fn resolve(root: &Path, rel: &str) -> Result<PathBuf> {
    check_root(root)?;
    if rel.is_empty() {
        return Ok(root.to_owned());
    }
    validate(rel)?;
    let mut path = root.to_owned();
    let mut it = rel.split('/').peekable();
    while let Some(part) = it.next() {
        path.push(part);
        if it.peek().is_some() {
            directory(&path)?;
        } else if let Ok(m) = fs::symlink_metadata(&path)
            && linked(&m)
        {
            return Err(INVALID.into());
        }
    }
    Ok(path)
}

/// No file body is opened while listing. The visible thumbnail queue
/// supplies dimensions and layer counts without blocking first paint.
pub fn scan(root: &Path, create: bool, ctx: &Context) -> Result<Bank> {
    if !root.is_absolute() || root.parent().is_none() {
        return Err(INVALID.into());
    }
    if create && !root.try_exists().map_err(io)? {
        let parent = root.parent().ok_or(INVALID)?;
        check_root(parent)?;
        fs::create_dir(root).map_err(io)?;
    }
    check_root(root)?;
    let mut bank = Bank {
        root: root.to_owned(),
        ..Default::default()
    };
    let mut pending = vec![(root.to_owned(), String::new())];
    let mut count = 0;
    while let Some((path, prefix)) = pending.pop() {
        ctx.checkpoint()?;
        directory(&path)?;
        let items = match fs::read_dir(path) {
            Ok(items) => items,
            Err(_) if !prefix.is_empty() => {
                bank.skipped += 1;
                continue;
            }
            Err(e) => return Err(io(e)),
        };
        for entry in items {
            count += 1;
            if count > MAX {
                return Err(TOO_MANY.into());
            }
            if count % 128 == 0 {
                ctx.checkpoint()?;
            }
            let Ok(entry) = entry else {
                bank.skipped += 1;
                continue;
            };
            let Ok(name) = entry.file_name().into_string() else {
                bank.skipped += 1;
                continue;
            };
            if name.starts_with('.') {
                continue;
            }
            let Ok(rel) = join(&prefix, &name) else {
                bank.skipped += 1;
                continue;
            };
            let Ok(meta) = entry.metadata() else {
                bank.skipped += 1;
                continue;
            };
            if linked(&meta) || !(meta.is_file() || meta.is_dir()) {
                bank.skipped += 1;
                continue;
            }
            if let Some(card) = Card::entry(rel.clone(), &meta) {
                if meta.is_dir() {
                    pending.push((entry.path(), rel.clone()));
                }
                bank.entries.insert(rel, Arc::new(card));
            }
        }
    }
    bank.bin = files::trash_list(root, ctx)?;
    Ok(bank)
}
