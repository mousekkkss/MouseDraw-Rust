//! Local files only. Fresh snapshots use a same-directory no-clobber
//! publication. Updates stage an immutable delta, then append it under
//! an exclusive lock and publish one inactive commit slot after sync.
pub(crate) mod journal;
use crate::{
    BUDGET, BUSY, CONFLICT, Cache, Context, DISK, Document, FileInfo, INVALID, LIMIT, Reader,
    Recovery, Result, Saved, Stamp, Stats, Version,
    block::*,
    io,
    read::{cover, PageMode},
    tick,
    write::{self, Capture, Cover, Staged},
};
use same_file::Handle;
use std::{
    fs::{self, File, OpenOptions},
    io::{Read, Seek, SeekFrom, Write},
    path::Path,
};
use tempfile::NamedTempFile;

const RESERVE: u64 = 16 << 20;
const HISTORY_LIMIT: usize = 65536;

fn directory(path: &Path) -> &Path {
    path.parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or(Path::new("."))
}

pub(crate) fn space(dir: &Path, need: u64) -> Result<()> {
    let available = fs2::available_space(dir).map_err(io)?;
    if available < need.saturating_add(RESERVE) {
        return Err(DISK.into());
    }
    Ok(())
}

fn info(file: &File) -> Result<FileInfo> {
    #[cfg(unix)]
    use std::os::unix::fs::MetadataExt;
    let m = file.metadata().map_err(io)?;
    if !m.is_file() {
        return Err("工程目标不是普通文件".into());
    }
    Ok(FileInfo {
        len: m.len(),
        modified: m.modified().map_err(io)?,
        created: m.created().ok(),
        #[cfg(unix)]
        inode: (m.dev(), m.ino()),
    })
}

fn check_path(path: &Path, file: &File) -> Result<()> {
    let open = Handle::from_file(file.try_clone().map_err(io)?).map_err(io)?;
    let here = Handle::from_path(path).map_err(|_| CONFLICT)?;
    if open != here {
        return Err(CONFLICT.into());
    }
    Ok(())
}

fn writable_path(path: &Path, file: &File) -> Result<()> {
    let meta = fs::symlink_metadata(path).map_err(|_| CONFLICT)?;
    if !meta.is_file() {
        return Err("请使用工程原始路径或另存到新文件".into());
    }
    // Directory rename permission can outlive write permission on the
    // original file. Respect an explicit read-only flag during repacking
    // and after the lock even for a privileged process.
    if meta.permissions().readonly() {
        return Err("工程已设为只读，请另存到新文件".into());
    }
    check_path(path, file)
}

fn current(path: &Path, file: &mut File, expected: &Stamp) -> Result<()> {
    writable_path(path, file)?;
    if info(file)? != expected.file
        || Head::current(file)? != (expected.head,expected.incomplete.as_deref().copied())
        || expected.generation != expected.head.version.generation
        || expected.revision != expected.head.version.revision
    {
        return Err(CONFLICT.into());
    }
    // Check the manifest checksum as well as the two commit pointers.
    expected.head.root.read_with_refusal(file, write::LOW_MEMORY)?;
    Ok(())
}

fn locked(path: &Path, base: &Stamp) -> Result<File> {
    let mut file = OpenOptions::new()
        .read(true)
        .write(true)
        .open(path)
        .map_err(io)?;
    // Journal retirement and compaction use this same lock and stamp check.
    mousedraw_workset::try_lock_exclusive(&file).map_err(|_| BUSY)?;
    current(path, &mut file, base)?;
    Ok(file)
}

fn after(path: &Path, head: Head, cache: Cache, stats: Stats) -> Result<Saved> {
    let mut file = File::open(path).map_err(io)?;
    let file_info = info(&file)?;
    if Head::read(&mut file)? != head || file_info.len != head.root.end()? {
        return Err(CONFLICT.into());
    }
    Ok(Saved {
        stamp: Stamp::from_head(head, file_info, Some(cache)),
        stats,
    })
}

/// Inspect the current commit and manifest without reading pixel blocks.
pub fn stamp(path: impl AsRef<Path>) -> Result<Stamp> {
    stamp_with_limit(path,LIMIT)
}

/// Validate the current commit under a worker's directory allowance.
pub fn stamp_with_limit(path:impl AsRef<Path>,budget:usize)->Result<Stamp>{
    let path = path.as_ref();
    let file = File::open(path).map_err(io)?;
    let before = info(&file)?;
    let reader = Reader::new_with_limit(file,budget)?;
    check_path(path, &reader.input)?;
    if info(&reader.input)? != before {
        return Err(CONFLICT.into());
    }
    Ok(Stamp::from_head(reader.head, before, None).with_incomplete(reader.incomplete))
}

/// Read two short commit records and the compressed PNG only.
pub fn preview(path: impl AsRef<Path>) -> Result<Vec<u8>> {
    let mut file = File::open(path).map_err(io)?;
    let head = Head::read(&mut file)?;
    cover(&mut file, head)
}

pub fn load(path: impl AsRef<Path>, ctx: &Context) -> Result<(Document, Stamp)> {
    load_with_limit(path, LIMIT, ctx)
}

pub fn load_with_limit(
    path: impl AsRef<Path>,
    budget: usize,
    ctx: &Context,
) -> Result<(Document, Stamp)> {
    load_checked(path.as_ref(), budget, ctx, PageMode::Strict)
}

/// Open an editable native file using verified, sample-packed pages when
/// the fully expanded image would exceed the workspace. Public byte-stream,
/// repair and transport admission remain conservative.
pub fn load_for_editing(
    path: impl AsRef<Path>,
    budget: usize,
    ctx: &Context,
) -> Result<(Document, Stamp)> {
    load_checked(path.as_ref(), budget, ctx, PageMode::Editable)
}

/// Keep native placement on the original compact-page CPU limit. The
/// local editor's separate allowance for uniform grids is not available
/// to documents opened as external import sources.
pub fn load_for_placement(
    path: impl AsRef<Path>,
    budget: usize,
    ctx: &Context,
) -> Result<(Document, Stamp)> {
    load_checked(path.as_ref(), budget, ctx, PageMode::Placement)
}

fn load_checked(path: &Path, budget: usize, ctx: &Context, mode: PageMode)
    -> Result<(Document, Stamp)>
{
    ctx.checkpoint()?;
    let mut file = File::open(path).map_err(io)?;
    let before = info(&file)?;
    let (head,incomplete) = Head::current(&mut file)?;
    let mut reader = Reader::at(file, head, budget)?;
    let (doc, cache, _) = reader.materialize_checked(budget, false, ctx, mode)?;
    check_path(path, &reader.input)?;
    if info(&reader.input)? != before || Head::current(&mut reader.input)? != (head,incomplete) {
        return Err(CONFLICT.into());
    }
    Ok((doc, Stamp::from_head(head, before, Some(cache)).with_incomplete(incomplete)))
}

pub fn recover(path: impl AsRef<Path>, ctx: &Context) -> Result<Recovery> {
    recover_with_limit(path, LIMIT, ctx)
}

pub fn recover_with_limit(
    path: impl AsRef<Path>,
    budget: usize,
    ctx: &Context,
) -> Result<Recovery> {
    ctx.checkpoint()?;
    let path = path.as_ref();
    let mut file = File::open(path).map_err(io)?;
    let before = info(&file)?;
    let mut last = INVALID.to_owned();
    let snapshot = Head::inspect(&mut file)?;
    let (candidates,incomplete)=&snapshot;
    for (i, &head) in candidates.iter().enumerate() {
        let mut reader = match Reader::at(&mut file, head, budget) {
            Ok(reader) => reader,
            Err(error) if error == BUDGET => return Err(error),
            Err(error) => {
                last = error;
                continue;
            }
        };
        let (doc, _, mut warnings) = reader.materialize(budget, true, ctx)?;
        // A replacement or append during salvage is not evidence of damage.
        // Avoid handing the user a mixed snapshot or an outdated loss report.
        ctx.checkpoint()?;
        check_path(path, &file)?;
        if info(&file)? != before || Head::inspect(&mut file)? != snapshot {
            return Err(CONFLICT.into());
        }
        if let Some(newer)=incomplete{
            warnings.insert(0,format!(
                "文件在第 {} 次提交的数据结束前已截断，修复副本恢复到第 {} 次提交。请保留原件并核对完整副本。",
                newer.version.generation,head.version.generation
            ));
        }else if i > 0 || head.root.end()? != before.len {
            warnings.insert(
                0,
                format!(
                    "文件含未完成的写入或损坏的目录，恢复到第 {} 次提交",
                    head.version.generation
                ),
            );
        }
        return Ok(Recovery { doc, warnings });
    }
    Err(last)
}

/// The current generation is first. Undo state numbers need not increase.
pub fn history(path: impl AsRef<Path>, ctx: &Context) -> Result<Vec<Version>> {
    history_with_limit(path,LIMIT,ctx)
}

/// Largest directory and temporary growth of the version listing.
/// This is a scheduler reservation, not a request to allocate that much.
pub const HISTORY_RESERVATION:usize=MAX_ROOT*5+(64<<10)+2*HISTORY_LIMIT*std::mem::size_of::<Version>();

/// Inspect a caller-owned file or bounded stream, one revision at a time.
/// The caller remains responsible for checking its file identity.
pub fn history_from(input:impl Read+Seek,budget:usize,ctx:&Context)->Result<Vec<Version>>{
    ctx.checkpoint()?;
    let mut reader=Reader::new_with_limit(input,budget)?;
    let mut versions=Vec::<Version>::new();
    const ITEM:usize=std::mem::size_of::<Version>();
    loop {
        ctx.checkpoint()?;
        if versions.len()==versions.capacity(){
            let grow=versions.capacity().max(4);
            let peak=(versions.capacity()*2+grow)*ITEM;
            if crate::directory::manifest_memory(reader.head.root)>budget.saturating_sub(peak){
                return Err(BUDGET.into());
            }
            versions.try_reserve_exact(grow).map_err(|_|BUDGET)?;
        }
        versions.push(reader.head.version);
        if reader.body.previous.is_none(){return Ok(versions);}
        if versions.len()>=HISTORY_LIMIT{
            return Err("版本过多，请先在空闲时整理工程".into());
        }
        let free=budget.saturating_sub(versions.capacity()*ITEM);
        reader=reader.into_previous(free)?.ok_or(INVALID)?;
    }
}

pub fn history_with_limit(path:impl AsRef<Path>,budget:usize,ctx:&Context)->Result<Vec<Version>>{
    ctx.checkpoint()?;
    let path=path.as_ref();
    let mut file=File::open(path).map_err(io)?;
    let before=info(&file)?;
    let head=Head::read(&mut file)?;
    let versions=history_from(&mut file,budget,ctx)?;
    check_path(path,&file)?;
    if versions.first()!=Some(&head.version)||info(&file)?!=before||Head::read(&mut file)?!=head{
        return Err(CONFLICT.into());
    }
    Ok(versions)
}

pub fn load_version(path: impl AsRef<Path>, generation: u64, ctx: &Context) -> Result<Document> {
    load_version_with_limit(path, generation, LIMIT, ctx)
}

pub fn load_version_with_limit(
    path: impl AsRef<Path>,
    generation: u64,
    budget: usize,
    ctx: &Context,
) -> Result<Document> {
    load_generation(path.as_ref(), generation, budget, ctx, false)
}

/// Open a user-selected local revision as an independent, editable copy.
/// Traverse the verified chain just as a strict version reader does. Only
/// the selected body may use the current editor's lossless representation.
pub fn load_version_for_editing(
    path: impl AsRef<Path>,
    generation: u64,
    budget: usize,
    ctx: &Context,
) -> Result<Document> {
    load_generation(path.as_ref(), generation, budget, ctx, true)
}

fn load_generation(
    path: &Path, generation: u64, budget: usize, ctx: &Context, local: bool,
) -> Result<Document> {
    ctx.checkpoint()?;
    let mut input = File::open(path).map_err(io)?;
    let before=info(&input)?;
    let head = Head::read(&mut input)?;
    let mut reader = Reader::at(&mut input, head, budget)?;
    for _ in 0..HISTORY_LIMIT {
        ctx.checkpoint()?;
        if reader.head.version.generation == generation {
            let mode = if local { PageMode::Editable } else { PageMode::Strict };
            let doc = reader.materialize_checked(budget, false, ctx, mode)?.0;
            drop(reader);
            check_path(path,&input)?;
            if info(&input)?!=before||Head::read(&mut input)?!=head{return Err(CONFLICT.into());}
            return Ok(doc);
        }
        if reader.head.version.generation < generation { break; }
        let Some(prior)=reader.into_previous(budget)? else{break;};
        reader=prior;
    }
    Err("该工程没有此历史版本".into())
}

/// None is create-only. An existing file, including a legacy drawing, can
/// never be replaced by a save that did not observe its MDS 2 Stamp.
pub fn save(
    path: impl AsRef<Path>,
    doc: &Document,
    base: Option<&Stamp>,
    revision: u64,
    ctx: &Context,
) -> Result<Saved> {
    submit(path.as_ref(), doc, base, revision, Cover::Generate, ctx)
}

/// Bound transient capture work. Caller-owned COW pages and already
/// resident attachments are shared and are not charged a second time.
pub fn save_with_limit(
    path:impl AsRef<Path>,doc:&Document,base:Option<&Stamp>,revision:u64,
    budget:usize,ctx:&Context,
)->Result<Saved>{
    write::check_save(doc,base,budget,ctx)?;
    save(path,doc,base,revision,ctx)
}

/// Durable recovery checkpoint. This writes no preview and does not copy
/// a prior preview that would inaccurately depict the new revision.
pub fn checkpoint(
    path: impl AsRef<Path>,
    doc: &Document,
    base: Option<&Stamp>,
    revision: u64,
    ctx: &Context,
) -> Result<Saved> {
    submit(path.as_ref(), doc, base, revision, Cover::Skip, ctx)
}

/// App-private recovery only. Large editable descriptors are shared
/// between strokes before the regular project directory would overflow.
pub fn checkpoint_log(
    path:impl AsRef<Path>,doc:&Document,base:Option<&Stamp>,revision:u64,ctx:&Context,
)->Result<Saved>{
    submit(path.as_ref(),doc,base,revision,Cover::Journal,ctx)
}

/// Bound transient journal capture. Check the worker's actual reservation
/// before opening the previous commit or creating any staging file.
pub fn checkpoint_log_with_limit(
    path:impl AsRef<Path>,doc:&Document,base:Option<&Stamp>,revision:u64,budget:usize,ctx:&Context,
)->Result<Saved>{
    write::check_log(doc,base,budget,ctx)?;
    checkpoint_log(path,doc,base,revision,ctx)
}

fn submit(
    path: &Path,
    doc: &Document,
    base: Option<&Stamp>,
    revision: u64,
    cover: Cover,
    ctx: &Context,
) -> Result<Saved> {
    #[cfg(feature = "save-trace")]
    let profile = (matches!(cover, Cover::Generate)
        && std::env::var_os("MD_TEST_CYCLES").is_some()).then(std::time::Instant::now);
    ctx.checkpoint()?;
    let dir = directory(path);
    if let Some(base) = base {
        let mut file = File::open(path).map_err(io)?;
        current(path, &mut file, base)?;
    } else if path.try_exists().map_err(io)? {
        return Err("目标文件已存在，请另存到新名称。旧工程和已有文件均未覆盖".into());
    }
    let generation = base
        .map_or(0, |b| b.generation)
        .checked_add(1)
        .ok_or(INVALID)?;
    space(dir, START)?;
    let mut temp = NamedTempFile::new_in(dir).map_err(io)?;
    let at = base.map_or(START, |s| s.file.len);
    if base.is_none() {
        temp.seek(SeekFrom::Start(START)).map_err(io)?;
    }
    let mut staged = write::stage(
        &mut temp,
        doc,
        Capture {
            at,
            cover,
            version: write::version(generation, revision),
            disk: Some(dir),
            previous: base.map(|s| s.head),
            prior: base.and_then(|s| s.cache.as_deref()),
        },
        ctx,
    )?;
    #[cfg(feature = "save-trace")]
    let prepared = profile.map(|t| t.elapsed().as_micros()).unwrap_or(0);
    temp.flush().map_err(io)?;
    if let Some(base) = base {
        append(path, base, temp.as_file_mut(), &mut staged, ctx)?;
    } else {
        staged.verify(temp.as_file_mut(), 0, ctx)?;
        staged.head.write(&mut temp)?;
        Head {
            slot: 1,
            ..staged.head
        }
        .write(&mut temp)?;
        temp.as_file().sync_all().map_err(io)?;
        staged.stats.written_bytes += START;
        ctx.checkpoint()?;
        // Another process may have created this pathname during encoding.
        drop(temp.persist_noclobber(path).map_err(|e| io(e.error))?);
        sync_parent(dir)?;
    }
    staged.publish();
    #[cfg(feature = "save-trace")]
    if let Some(t) = profile {
        eprintln!("cycle_commit {revision} {prepared} {}", t.elapsed().as_micros() - prepared);
    }
    after(path, staged.head, staged.cache, staged.stats)
}

// The transfer window is independent of the attachment block size. Reserve
// it before invalidating a truncated slot or changing any file contents.
fn transfer_buffer(delta: u64) -> Result<Vec<u8>> {
    let first = delta.min(PART as u64) as usize;
    let smaller = [256 << 10, 64 << 10, 16 << 10].into_iter().filter(|&n| n < first);
    for size in std::iter::once(first).chain(smaller) {
        if let Some(mut bytes) = write::scratch(size) {
            bytes.resize(size, 0);
            return Ok(bytes);
        }
    }
    Err(write::LOW_MEMORY.into())
}

fn append(
    path: &Path,
    base: &Stamp,
    temp: &mut File,
    staged: &mut Staged,
    ctx: &Context,
) -> Result<()> {
    let mut file = locked(path, base)?;
    let delta = staged.stats.written_bytes;
    space(directory(path), delta)?;
    if temp.metadata().map_err(io)?.len() != delta {
        return Err(INVALID.into());
    }
    let slot = u64::from(staged.head.slot) * STRIDE;
    let mut old = [0; SLOT];
    file.seek(SeekFrom::Start(slot)).map_err(io)?;
    file.read_exact(&mut old).map_err(io)?;
    temp.rewind().map_err(io)?;
    file.seek(SeekFrom::Start(base.file.len)).map_err(io)?;
    let mut header_started = false;
    let mut buf = transfer_buffer(delta)?;
    let mut appended = 0u64;
    let result = (|| -> Result<()> {
        ctx.checkpoint()?;
        if Head::truncated(&old, staged.head.slot, base.file.len) {
            header_started = true;
            file.seek(SeekFrom::Start(slot)).map_err(io)?;
            let mut invalid = old;
            invalid[8..16].fill(0);
            file.write_all(&invalid).map_err(io)?;
            file.sync_data().map_err(io)?;
            file.seek(SeekFrom::Start(base.file.len)).map_err(io)?;
            staged.stats.written_bytes += SLOT as u64;
        }
        let mut left = delta;
        let mut n = 0;
        while left > 0 {
            tick(ctx, n)?;
            let length = left.min(buf.len() as u64) as usize;
            temp.read_exact(&mut buf[..length]).map_err(io)?;
            let mut part = &buf[..length];
            while !part.is_empty() {
                let written = file.write(part).map_err(io)?;
                if written == 0 {
                    return Err(DISK.into());
                }
                appended += written as u64;
                #[cfg(all(test, any(target_os = "linux", windows)))]
                crate::tests::termination::barrier(1);
                part = &part[written..];
            }
            left -= length as u64;
            n += 1;
        }
        drop(buf);
        file.sync_data().map_err(io)?;
        #[cfg(all(test, any(target_os = "linux", windows)))]
        crate::tests::termination::barrier(2);
        staged.verify(&mut file, 0, ctx)?;
        writable_path(path, &file)?;
        if file.metadata().map_err(io)?.len() != staged.head.root.end()?
            || Head::read(&mut file)? != base.head
        {
            return Err(CONFLICT.into());
        }
        ctx.checkpoint()?;
        // No cancellation past this point: the active slot stays readable
        // until a complete, checksummed successor has reached the medium.
        header_started = true;
        #[cfg(all(test, any(target_os = "linux", windows)))]
        crate::tests::termination::barrier(3);
        staged.head.write(&mut file)?;
        file.sync_all().map_err(io)?;
        #[cfg(all(test, any(target_os = "linux", windows)))]
        crate::tests::termination::barrier(4);
        if Head::read(&mut file)? != staged.head {
            return Err(INVALID.into());
        }
        Ok(())
    })();
    if let Err(error) = result {
        // Roll back only our own append, never an independently grown file.
        // Even if the medium is gone, the original active slot was untouched.
        if (header_started || appended > 0)
            && file
                .metadata()
                .is_ok_and(|m| m.len() == base.file.len + appended)
        {
            if header_started {
                let _ = file
                    .seek(SeekFrom::Start(slot))
                    .and_then(|_| file.write_all(&old));
            }
            let _ = file.set_len(base.file.len);
            let _ = file.set_modified(base.file.modified);
            let _ = file.sync_all();
        }
        return Err(error);
    }
    staged.stats.written_bytes += SLOT as u64;
    Ok(())
}

fn sync_parent(dir: &Path) -> Result<()> {
    #[cfg(unix)]
    File::open(dir).and_then(|f| f.sync_all()).map_err(io)?;
    #[cfg(not(unix))]
    let _ = dir;
    Ok(())
}

/// Run on an idle workset job. Rebuild only the latest 'keep' versions
/// (always including the current one). Named archival copies have independent
/// paths and are never touched by this function.
pub fn compact(path: impl AsRef<Path>, base: &Stamp, keep: usize, ctx: &Context) -> Result<Saved> {
    compact_with_limit(path,base,keep,LIMIT,ctx)
}

pub fn compact_with_limit(
    path:impl AsRef<Path>,base:&Stamp,keep:usize,budget:usize,ctx:&Context,
)->Result<Saved>{
    ctx.checkpoint()?;
    let path = path.as_ref();
    let dir = directory(path);
    if keep > HISTORY_LIMIT {
        return Err("保留的历史版本过多".into());
    }
    let heads_bytes=keep.clamp(1,HISTORY_LIMIT).min(base.generation.min(HISTORY_LIMIT as u64)as usize)*512;
    let budget=budget.min(LIMIT).checked_sub(heads_bytes).ok_or(write::COMPACT_LIMIT)?;
    if budget<base.directory_reservation().max(4<<20){return Err(write::COMPACT_LIMIT.into());}
    let room=|error:String|if error==BUDGET{write::COMPACT_LIMIT.to_owned()}else{error};
    let mut source = File::open(path).map_err(io)?;
    current(path, &mut source, base)?;
    let mut heads = vec![base.head];
    {
        let mut reader = Reader::at(&mut source, base.head, budget).map_err(room)?;
        while heads.len() < keep {
            ctx.checkpoint()?;
            let Some(prior)=reader.into_previous(budget).map_err(room)? else{break;};
            reader=prior;
            heads.push(reader.head);
        }
    }
    space(dir, START)?;
    let mut temp = NamedTempFile::new_in(dir).map_err(io)?;
    let mut pack = write::Repack::default();
    for head in heads.into_iter().rev() {
        ctx.checkpoint()?;
        let reader = Reader::at(&mut source, head, pack.remaining(budget)?).map_err(room)?;
        pack.check_room(head,&reader.body,budget)?;
        pack.push(reader.input, reader.body, temp.as_file_mut(), dir, ctx)?;
    }
    drop(source);
    if let Some(cache) = base.cache.as_deref() {
        if pack.remaining(budget)?<write::rebind_cost(cache){return Err(write::COMPACT_LIMIT.into());}
        pack.rebind(cache)?;
    }
    let head = pack.head.ok_or(INVALID)?;
    temp.as_file().sync_all().map_err(io)?;
    if Head::read(&mut temp)? != head {
        return Err(INVALID.into());
    }
    // Lock only for publication. A foreground save can win while a large
    // compaction is in progress; in that case discard this staging file.
    ctx.checkpoint()?;
    let guard = locked(path, base)?;
    fs::set_permissions(temp.path(), guard.metadata().map_err(io)?.permissions()).map_err(io)?;
    // On Windows the destination is intentionally still open for the lock.
    // std::fs::rename can use FileRenameInfoEx for an open destination,
    // whereas tempfile's MoveFileExW alone returns ERROR_ACCESS_DENIED.
    // Keep the lock throughout publication. Never remove the old file first.
    #[cfg(windows)]
    {
        let (staged, name) = temp.keep().map_err(|e| io(e.error))?;
        if let Err(error) = fs::rename(&name, path) {
            drop(staged);
            let _ = fs::remove_file(name);
            return Err(io(error));
        }
        drop(staged);
    }
    #[cfg(not(windows))]
    drop(temp.persist(path).map_err(|e| io(e.error))?);
    drop(guard);
    sync_parent(dir)?;
    after(path, head, pack.cache, pack.stats)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tests::save_buffers::limited;
    use mousedraw_canvas::Depth;

    #[test]
    fn transfer_windows_respect_the_exact_delta_and_never_retry_the_same_size() {
        let small = 16 << 10;
        let medium = 64 << 10;
        let large = 256 << 10;
        for (delta, room, expected) in [
            (0, 0, vec![0]),
            (13, 13, vec![13]),
            (small + 1, small, vec![small + 1, small]),
            (medium, medium - 1, vec![medium, small]),
            (large, medium, vec![large, medium]),
            (PART - 1, large, vec![PART - 1, large]),
            (PART, PART, vec![PART]),
            (PART + 1, medium, vec![PART, large, medium]),
        ] {
            let (buffer, attempts) = limited(room, || transfer_buffer(delta as u64));
            assert_eq!(attempts, expected);
            assert_eq!(buffer.unwrap(), vec![0u8; *expected.last().unwrap()]);
        }
        for n in [1, small - 1, small] {
            let (buffer, attempts) = limited(n - 1, || transfer_buffer(n as u64));
            assert_eq!(buffer.unwrap_err(), write::LOW_MEMORY);
            assert_eq!(attempts, [n]);
        }
        let (buffer, attempts) = limited(small, || transfer_buffer(u64::MAX));
        assert_eq!(attempts, [PART, large, medium, small]);
        assert_eq!(buffer.unwrap().len(), small);
    }

    #[test]
    fn truncated_and_damaged_raw_attachments_leave_the_previous_commit_intact() {
        use crate::tests::raw_blocks::{attached, packed_limit};
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("attachment.mds");
        let ctx = Context::standalone();
        let mut empty = Document::new(17, 13, Depth::Sixteen).unwrap();
        empty.active_mut().pixels.row_mut(1, 0, 17)[0] = [571, 23, 17, 0];
        checkpoint(&path, &empty, None, 1, &ctx).unwrap();
        let original = fs::read(&path).unwrap();
        let edited = attached();
        for truncate in [true, false] {
            let base = load(&path, &ctx).unwrap().1;
            let mut temp = tempfile::tempfile_in(dir.path()).unwrap();
            let mut staged = packed_limit(8192, || write::stage(
                &mut temp, &edited, Capture {
                    version: write::version(2, 2), previous: Some(base.head),
                    prior: base.cache.as_deref(), at: base.len(),
                    cover: Cover::Journal, disk: Some(dir.path()),
                }, &ctx,
            )).unwrap();
            let blob = staged.cache.assets["source"].parts.parts[0];
            assert_eq!(blob.codec, 0);
            let offset = blob.end().unwrap() - base.len() - 1;
            if truncate {
                temp.set_len(offset).unwrap();
            } else {
                temp.seek(SeekFrom::Start(offset)).unwrap();
                let mut byte = [0u8];
                temp.read_exact(&mut byte).unwrap();
                temp.seek(SeekFrom::Start(offset)).unwrap();
                temp.write_all(&[byte[0] ^ 1]).unwrap();
            }
            let err = append(&path, &base, &mut temp, &mut staged, &ctx).unwrap_err();
            assert_eq!(err, if truncate { INVALID } else { crate::DAMAGED });
            assert_eq!(fs::read(&path).unwrap(), original);
            assert!(!base.cache.as_ref().unwrap().ledger.lock().unwrap().contains(&blob.digest));
            let (doc, intact) = load(&path, &ctx).unwrap();
            assert_eq!(intact.head, base.head);
            assert!(doc.assets.is_empty());
            assert_eq!(doc.active_layer().pixels.pixel(1, 0), [571, 23, 17, 0]);
        }
        let base = stamp(&path).unwrap();
        let saved = packed_limit(8192, || checkpoint_log(&path, &edited, Some(&base), 3, &ctx)).unwrap();
        let (doc, current) = load(&path, &ctx).unwrap();
        assert_eq!(current, saved.stamp);
        assert_eq!(current.generation, 2);
        assert_eq!(doc.assets, edited.assets);
        let previous = load_version(&path, 1, &ctx).unwrap();
        assert_eq!(previous.active_layer().pixels.pixel(1, 0), [571, 23, 17, 0]);
    }

    #[test]
    fn later_chunk_damage_rolls_back_the_whole_small_window_append() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("readback.mds");
        let ctx = Context::standalone();
        let mut doc = Document::new(384, 384, Depth::Sixteen).unwrap();
        let base = checkpoint(&path, &doc, None, 7, &ctx).unwrap().stamp;
        let original = fs::read(&path).unwrap();
        doc.active_mut().pixels.row_mut(1, 0, 384)[0] = [579, 2, 54, 0];
        let mut delta = tempfile::tempfile_in(dir.path()).unwrap();
        let (result, _) = limited(384 * 384 * 4 + 6 * 384 + 63, || write::stage(
            &mut delta, &doc, Capture {
                version: write::version(2, 8), previous: Some(base.head),
                prior: base.cache.as_deref(), at: base.len(),
                cover: Cover::Generate, disk: None,
            }, &ctx,
        ));
        let mut staged = result.unwrap();
        let cover = staged.head.preview.unwrap();
        // Damage a byte in a later window without changing the file length.
        let offset = cover.at - base.len() + u64::from(cover.stored) - 1;
        assert!(offset > 16 << 10);
        delta.seek(SeekFrom::Start(offset)).unwrap();
        let mut byte = [0u8];
        delta.read_exact(&mut byte).unwrap();
        delta.seek(SeekFrom::Start(offset)).unwrap();
        delta.write_all(&[byte[0] ^ 1]).unwrap();
        let (status, attempts) = limited(16 << 10, || append(&path, &base, &mut delta, &mut staged, &ctx));
        assert_eq!(attempts.last(), Some(&(16 << 10)));
        assert_eq!(status.unwrap_err(), crate::DAMAGED);
        assert_eq!(fs::read(&path).unwrap(), original);
        let (loaded, stamp) = load(&path, &ctx).unwrap();
        assert_eq!(stamp.generation, 1);
        assert_eq!(stamp.head, base.head);
        assert_eq!(loaded.active_layer().pixels.pixel(1, 0), [0; 4]);
        assert_eq!(history(&path, &ctx).unwrap(), [base.head.version]);
    }

    #[test]
    fn simulated_short_space_and_bad_staged_delta_preserve_the_original() {
        let dir = tempfile::tempdir().unwrap();
        assert_eq!(space(dir.path(), u64::MAX).unwrap_err(), DISK);
        let path = dir.path().join("fault.mds");
        let ctx = Context::standalone();
        let mut d = Document::new(2, 2, Depth::Sixteen).unwrap();
        let base = checkpoint(&path, &d, None, 4, &ctx).unwrap().stamp;
        let original = fs::read(&path).unwrap();
        d.active_mut().pixels.row_mut(1, 0, 2)[0] = [3, 4, 5, 6];
        let mut delta = tempfile::tempfile_in(dir.path()).unwrap();
        let mut staged = write::stage(
            &mut delta,
            &d,
            Capture {
                version: write::version(2, 5),
                previous: Some(base.head),
                prior: base.cache.as_deref(),
                at: base.len(),
                cover: Cover::Skip,
                disk: None,
            },
            &ctx,
        )
        .unwrap();
        // Damage the staged content without changing its length. The
        // post-append readback must fail before writing the active pointer.
        delta.rewind().unwrap();
        let mut first = [0u8];
        delta.read_exact(&mut first).unwrap();
        delta.rewind().unwrap();
        delta.write_all(&[first[0] ^ 0x80]).unwrap();
        assert!(append(&path, &base, &mut delta, &mut staged, &ctx).is_err());
        assert_eq!(fs::read(&path).unwrap(), original);
        let (loaded, stamp) = load(&path, &ctx).unwrap();
        assert_eq!(stamp.generation, 1);
        assert_eq!(loaded.active_layer().pixels.pixel(1, 0), [0; 4]);
        assert_eq!(
            checkpoint(&path, &d, Some(&stamp), 6, &ctx)
                .unwrap()
                .stats
                .encoded_tiles,
            1
        );
    }
}
