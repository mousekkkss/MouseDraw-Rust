//! Reversible local file operations. Source versions are checked again
//! under a read lock, and publication never replaces a destination.
use crate::{CHANGED, Card, INVALID, Kind, MAX, Result, TOO_MANY, catalog::*, io};
use mousedraw_workset::Context;
use serde::{Deserialize, Serialize};
use std::{
    collections::{HashMap, HashSet},
    fs::{self, File},
    io::{Read, Write},
    path::{Path, PathBuf},
    sync::Arc,
    time::{SystemTime, UNIX_EPOCH},
};

const TRASH: &str = ".mousedraw-trash";
#[derive(Debug, Clone)]
pub enum Job {
    Folder { parent: String, name: String },
    Rename(String),
    Move(String),
    Copy,
    Trash,
    Restore,
}
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Change {
    pub from: Option<String>,
    pub to: Option<String>,
}
#[derive(Default, Debug)]
pub struct Outcome {
    pub done: Vec<Change>,
    /// Remaining items were not attempted. Preserve prior successes.
    pub error: Option<String>,
}

#[derive(Serialize, Deserialize)]
struct Receipt {
    path: String,
    time: u64,
}

fn receipt(dir: &Path) -> Result<Receipt> {
    directory(dir)?;
    let path = dir.join("restore.json");
    let m = fs::symlink_metadata(&path).map_err(io)?;
    if !m.is_file() || linked(&m) || m.len() > 16 << 10 {
        return Err(INVALID.into());
    }
    let mut data = Vec::new();
    File::open(&path)
        .map_err(io)?
        .take(16385)
        .read_to_end(&mut data)
        .map_err(io)?;
    let record: Receipt = serde_json::from_slice(&data).map_err(|_| INVALID)?;
    validate(&record.path)?;
    Ok(record)
}
fn valid_id(id: &str) -> bool {
    !id.is_empty() && id.len() <= 96 && id.bytes().all(|b| b.is_ascii_hexdigit() || b == b'-')
}
pub(crate) fn trash_list(root: &Path, ctx: &Context) -> Result<Vec<Arc<Card>>> {
    let bin = root.join(TRASH);
    if !bin.try_exists().map_err(io)? || directory(&bin).is_err() {
        return Ok(vec![]);
    }
    let mut list = vec![];
    for (i, row) in fs::read_dir(&bin).map_err(io)?.enumerate() {
        if i % 32 == 0 {
            ctx.checkpoint()?;
        }
        if i >= MAX {
            return Err(TOO_MANY.into());
        }
        let Ok(row) = row else {
            continue;
        };
        let Ok(id) = row.file_name().into_string() else {
            continue;
        };
        if !valid_id(&id) {
            continue;
        }
        let Ok(r) = receipt(&row.path()) else {
            continue;
        };
        let Ok(meta) = fs::symlink_metadata(row.path().join("content")) else {
            continue;
        };
        if linked(&meta) || !(meta.is_file() || meta.is_dir()) {
            continue;
        }
        if let Some(mut card) = Card::entry(r.path, &meta) {
            card.key = format!(":trash/{id}");
            card.time = r.time;
            list.push(Arc::new(card));
        }
    }
    list.sort_by_key(|c| std::cmp::Reverse(c.time));
    Ok(list)
}

fn fresh(root: &Path, rel: &str) -> Result<PathBuf> {
    let path = resolve(root, rel)?;
    match fs::symlink_metadata(&path) {
        Ok(_) => Err("已有同名项目，请先重命名".into()),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(path),
        Err(e) => Err(io(e)),
    }
}
fn available(
    path: &str,
    ctx: &Context,
    next: &mut HashMap<String, usize>,
    mut taken: impl FnMut(&str) -> Result<bool>,
) -> Result<String> {
    let file = leaf(path);
    let folder = parent(path);
    let (base, suffix) = file.rfind('.').map_or((file, ""), |p| file.split_at(p));
    let first = next.get(path).copied().unwrap_or(1);
    for n in first..=MAX {
        if n > first && (n - first) % 64 == 0 {
            ctx.checkpoint()?;
        }
        let name = if n == 1 {
            file.to_string()
        } else {
            format!("{base} ({n}){suffix}")
        };
        let candidate = join(folder, &name)?;
        if !taken(&candidate)? {
            next.insert(path.to_owned(), n + 1);
            return Ok(candidate);
        }
    }
    Err("同名文件过多，请选择另一个文件夹".into())
}

#[cfg(any(target_os = "linux", target_os = "android"))]
fn publish(from: &Path, to: &Path) -> Result<()> {
    use std::{ffi::CString, os::unix::ffi::OsStrExt};
    let a = CString::new(from.as_os_str().as_bytes()).map_err(|_| INVALID)?;
    let b = CString::new(to.as_os_str().as_bytes()).map_err(|_| INVALID)?;
    // SAFETY: the two zero-terminated path buffers remain alive for the call.
    let rc = unsafe {
        libc::syscall(
            libc::SYS_renameat2,
            libc::AT_FDCWD,
            a.as_ptr(),
            libc::AT_FDCWD,
            b.as_ptr(),
            1u32,
        )
    };
    if rc == 0 {
        Ok(())
    } else {
        Err(io(std::io::Error::last_os_error()))
    }
}
#[cfg(windows)]
fn publish(from: &Path, to: &Path) -> Result<()> {
    use std::os::windows::ffi::OsStrExt;
    use windows_sys::Win32::Storage::FileSystem::MoveFileExW;
    let a: Vec<_> = from.as_os_str().encode_wide().chain([0]).collect();
    let b: Vec<_> = to.as_os_str().encode_wide().chain([0]).collect();
    // SAFETY: both buffers are terminated. No REPLACE_EXISTING flag.
    let ok = unsafe { MoveFileExW(a.as_ptr(), b.as_ptr(), 0) };
    if ok != 0 {
        Ok(())
    } else {
        Err(io(std::io::Error::last_os_error()))
    }
}
#[cfg(not(any(target_os = "linux", target_os = "android", windows)))]
fn publish(_from: &Path, _to: &Path) -> Result<()> {
    Err("当前系统不支持安全移动".into())
}

/// A move covers the complete subtree. Never move hidden files, arbitrary
/// user data, open projects or links implicitly as part of such an action.
fn hold(card: &Card, src: &Path, ctx: &Context) -> Result<Vec<File>> {
    let mut locks = vec![];
    let mut todo = vec![src.to_owned()];
    let mut left = 8192usize;
    while let Some(path) = todo.pop() {
        ctx.checkpoint()?;
        let m = fs::symlink_metadata(&path).map_err(io)?;
        if linked(&m) {
            return Err(INVALID.into());
        }
        if path == src {
            card.matches(&m)?;
        }
        if m.is_dir() {
            for row in fs::read_dir(&path).map_err(io)? {
                left = left.checked_sub(1).ok_or("请分批移动大型文件夹")?;
                let row = row.map_err(io)?;
                let name = row.file_name().into_string().map_err(|_| INVALID)?;
                component(&name)?;
                let metadata = row.metadata().map_err(io)?;
                if classify(&name, metadata.is_dir()).is_none() {
                    return Err("目录有工程库以外的文件，请单独选择工程".into());
                }
                todo.push(row.path());
            }
        } else if m.is_file() {
            #[cfg(unix)]
            {
                use std::os::unix::fs::MetadataExt;
                if m.nlink() != 1 {
                    return Err(INVALID.into());
                }
            }
            let mut o = fs::OpenOptions::new();
            o.read(true);
            #[cfg(windows)]
            {
                use std::os::windows::fs::OpenOptionsExt;
                o.share_mode(1 | 4).custom_flags(0x00200000);
            }
            #[cfg(unix)]
            {
                use std::os::unix::fs::OpenOptionsExt;
                o.custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK);
            }
            let f = o.open(&path).map_err(io)?;
            mousedraw_workset::try_lock_shared(&f).map_err(|_| CHANGED)?;
            let latest = f.metadata().map_err(io)?;
            if linked(&latest) || Stamp::read(&latest) != Stamp::read(&m) {
                return Err(CHANGED.into());
            }
            if path == src || extension(&path.to_string_lossy()) == "mds" {
                locks.push(f);
            }
        } else {
            return Err(INVALID.into());
        }
    }
    Ok(locks)
}

fn copy_stream(file: &mut File, sink: &mut impl Write, card: &Card, ctx: &Context) -> Result<()> {
    let mut copied = 0u64;
    let mut buf = vec![0u8; 256 << 10];
    loop {
        ctx.checkpoint()?;
        let n = file.read(&mut buf).map_err(io)?;
        if n == 0 {
            break;
        }
        copied += n as u64;
        if copied > card.bytes {
            return Err(CHANGED.into());
        }
        sink.write_all(&buf[..n]).map_err(io)?;
    }
    if copied != card.bytes {
        return Err(CHANGED.into());
    }
    card.matches(&file.metadata().map_err(io)?)
}

fn descriptor(root: &Path, source: &str, ctx: &Context) -> Result<PathBuf> {
    let trash = root.join(TRASH);
    if !trash.try_exists().map_err(io)? {
        fs::create_dir(&trash).map_err(io)?;
    }
    directory(&trash)?;
    let mut random = [0; 16];
    getrandom::fill(&mut random).map_err(|_| "无法生成回收凭据")?;
    let time = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as u64;
    let dir = trash.join(format!("{time}-{:032x}", u128::from_le_bytes(random)));
    fs::create_dir(&dir).map_err(io)?;
    let mut file = File::create_new(dir.join("restore.json")).map_err(io)?;
    let row = Receipt {
        path: source.into(),
        time,
    };
    file.write_all(&serde_json::to_vec(&row).map_err(|_| INVALID)?)
        .map_err(io)?;
    file.sync_all().map_err(io)?;
    #[cfg(unix)]
    File::open(&dir).and_then(|d| d.sync_all()).map_err(io)?;
    ctx.checkpoint()?;
    Ok(dir)
}

fn one(
    root: &Path,
    c: &Card,
    op: &Job,
    ctx: &Context,
    names: &mut HashMap<String, usize>,
) -> Result<Option<Change>> {
    ctx.checkpoint()?;
    let restore = matches!(op, Job::Restore);
    if c.virtual_row() || restore != (c.path != c.key) {
        return Err(INVALID.into());
    }
    let src = if restore {
        let id = c.key.strip_prefix(":trash/").ok_or(INVALID)?;
        if !valid_id(id) {
            return Err(INVALID.into());
        }
        let bin = root.join(TRASH);
        directory(&bin)?;
        let dir = bin.join(id);
        let receipt = receipt(&dir)?;
        if receipt.path != c.path || receipt.time != c.time {
            return Err(CHANGED.into());
        }
        dir.join("content")
    } else {
        resolve(root, &c.path)?
    };
    let mut changed = Change {
        from: if restore { None } else { Some(c.path.clone()) },
        to: None,
    };
    if matches!(op, Job::Copy) {
        let mut file = c.read(root)?;
        let next = available(&c.path, ctx, names, |p| {
            resolve(root, p)?.try_exists().map_err(io)
        })?;
        let dest = fresh(root, &next)?;
        let mut tmp = tempfile::NamedTempFile::new_in(dest.parent().ok_or(INVALID)?).map_err(io)?;
        copy_stream(&mut file, &mut tmp, c, ctx)?;
        tmp.as_file().sync_all().map_err(io)?;
        ctx.checkpoint()?;
        tmp.persist_noclobber(dest).map_err(|e| io(e.error))?;
        return Ok(Some(Change {
            from: None,
            to: Some(next),
        }));
    }
    let _guard = hold(c, &src, ctx)?;
    let dest = match op {
        Job::Restore => {
            changed.to = Some(c.path.clone());
            fresh(root, &c.path)?
        }
        Job::Trash => descriptor(root, &c.path, ctx)?.join("content"),
        Job::Move(folder) => {
            if parent(&c.path) == folder {
                return Ok(None);
            }
            let moved = join(folder, leaf(&c.path))?;
            let stem = format!("{}/", c.path.to_lowercase());
            if moved.to_lowercase().starts_with(&stem) {
                return Err("不能移入自身或子目录".into());
            }
            let dest = available(&moved, ctx, names, |p| {
                resolve(root, p)?.try_exists().map_err(io)
            })?;
            let path = fresh(root, &dest)?;
            changed.to = Some(dest);
            path
        }
        Job::Rename(name) => {
            let dest = join(parent(&c.path), name)?;
            if c.path == dest {
                return Ok(None);
            }
            if c.kind != Kind::Folder && extension(&dest) != extension(&c.path) {
                return Err("请保留原扩展名".into());
            }
            let path = fresh(root, &dest)?;
            changed.to = Some(dest);
            path
        }
        _ => return Err(INVALID.into()),
    };
    ctx.checkpoint()?;
    c.matches(&fs::symlink_metadata(&src).map_err(io)?)?;
    publish(&src, &dest)?;
    if restore {
        if let Some(dir) = src.parent() {
            // The content has already been atomically restored. Remove
            // only our small receipt, never recursively delete a directory.
            let _ = fs::remove_file(dir.join("restore.json"));
            let _ = fs::remove_dir(dir);
        }
    }
    Ok(Some(changed))
}

pub fn apply(
    root: &Path,
    items: &[Arc<Card>],
    op: Job,
    open: &[PathBuf],
    ctx: &Context,
) -> Result<Outcome> {
    apply_with_progress(root, items, op, open, ctx, |_| {})
}

pub fn apply_with_progress(
    root: &Path,
    items: &[Arc<Card>],
    op: Job,
    open: &[PathBuf],
    ctx: &Context,
    mut progress: impl FnMut(usize),
) -> Result<Outcome> {
    check_root(root)?;
    ctx.checkpoint()?;
    let mut outcome = Outcome::default();
    if let Job::Folder { parent, name } = op {
        let path = join(&parent, &name)?;
        fs::create_dir(fresh(root, &path)?).map_err(io)?;
        outcome.done.push(Change {
            from: None,
            to: Some(path),
        });
        progress(1);
        return Ok(outcome);
    }
    if items.is_empty() || items.len() > MAX || matches!(op, Job::Rename(_)) && items.len() != 1 {
        return Err(INVALID.into());
    }
    if !open.is_empty() && !matches!(op, Job::Copy | Job::Restore) {
        let active: Vec<_> = open
            .iter()
            .map(|p| p.to_string_lossy().replace('\\', "/").to_lowercase())
            .collect();
        for (i, item) in items.iter().enumerate() {
            if i % 64 == 0 {
                ctx.checkpoint()?;
            }
            let path = resolve(root, &item.path)?;
            let source = path.to_string_lossy().replace('\\', "/").to_lowercase();
            if open.iter().zip(&active).any(|(p, key)| {
                p.starts_with(&path)
                    || key
                        .strip_prefix(&source)
                        .is_some_and(|tail| tail.is_empty() || tail.starts_with('/'))
            }) {
                return Err(format!("请先关闭正在编辑的工程「{}」", item.title));
            }
        }
    }
    let mut names = HashMap::new();
    for (i, c) in items.iter().enumerate() {
        match one(root, c, &op, ctx, &mut names) {
            Ok(Some(change)) => outcome.done.push(change),
            Ok(None) => {}
            Err(e) => {
                outcome.error = Some(e);
                break;
            }
        }
        progress(i + 1);
    }
    Ok(outcome)
}

/// Stored ZIP streams source blocks directly into a temporary file. The
/// target is not visible until the archive has been finished and synced.
pub fn export(
    root: &Path,
    items: &[Arc<Card>],
    path: &Path,
    archive: bool,
    ctx: &Context,
) -> Result<()> {
    export_with_progress(root, items, path, archive, ctx, |_| {})
}

pub fn export_with_progress(
    root: &Path,
    items: &[Arc<Card>],
    path: &Path,
    archive: bool,
    ctx: &Context,
    mut progress: impl FnMut(usize),
) -> Result<()> {
    use zip::{CompressionMethod, ZipWriter, write::SimpleFileOptions};
    if !path.is_absolute()
        || items.is_empty()
        || (!archive && items.len() != 1)
        || items.len() > MAX
    {
        return Err(INVALID.into());
    }
    check_root(root)?;
    if path.try_exists().map_err(io)? {
        return Err("请选择未占用的文件名".into());
    }
    let mut tmp = tempfile::NamedTempFile::new_in(path.parent().ok_or(INVALID)?).map_err(io)?;
    if archive {
        let mut zip = ZipWriter::new(&mut tmp);
        let mut used = HashSet::new();
        let mut names = HashMap::new();
        for (i, c) in items.iter().enumerate() {
            let mut file = c.read(root)?;
            let name = available(leaf(&c.path), ctx, &mut names, |s| {
                Ok(used.contains(&s.to_lowercase()))
            })?;
            used.insert(name.to_lowercase());
            let options = SimpleFileOptions::default()
                .compression_method(CompressionMethod::Stored)
                .large_file(c.bytes >= u32::MAX as u64);
            zip.start_file(name, options).map_err(|e| e.to_string())?;
            copy_stream(&mut file, &mut zip, c, ctx)?;
            progress(i + 1);
        }
        zip.finish().map_err(|e| e.to_string())?;
    } else {
        let mut file = items[0].read(root)?;
        copy_stream(&mut file, &mut tmp, &items[0], ctx)?;
        progress(1);
    }
    tmp.as_file().sync_all().map_err(io)?;
    ctx.checkpoint()?;
    tmp.persist_noclobber(path).map_err(|e| io(e.error))?;
    Ok(())
}
