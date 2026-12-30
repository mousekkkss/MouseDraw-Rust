//! Local directory capabilities. The root and every opened directory stay
//! pinned for the duration of an operation. Never pass a remote path to an
//! OS function. Only validated single components reach this module.
use crate::{CONFLICT, DENIED, Hash, Result, hash, io, names};
use std::{
    fs::{self, File, Metadata, OpenOptions},
    io::Write,
    path::{Component, Path, PathBuf},
    sync::Arc,
    time::UNIX_EPOCH,
};

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Access {
    Read,
    Write,
    Create,
    Move,
}

pub struct Object {
    pub file: File,
    pub path: PathBuf,
    pub folder: bool,
}

#[derive(Clone)]
pub struct Dir {
    path: PathBuf,
    guards: Vec<Arc<File>>,
}

impl Dir {
    pub fn authorize(path: &Path) -> Result<Self> {
        if !path.is_absolute()
            || path.parent().is_none()
            || path
                .components()
                .any(|c| matches!(c, Component::ParentDir | Component::CurDir))
        {
            return Err("请在本机选择独立的共享目录".into());
        }
        #[cfg(windows)]
        if !matches!(path.components().next(),Some(Component::Prefix(p))
            if matches!(p.kind(),std::path::Prefix::Disk(_)|std::path::Prefix::VerbatimDisk(_)))
        {
            return Err(DENIED.into());
        }
        for component in path.ancestors() {
            let meta = fs::symlink_metadata(component).map_err(io)?;
            if !meta.is_dir() || linked(&meta) {
                return Err(DENIED.into());
            }
        }
        let path = fs::canonicalize(path).map_err(io)?;
        let object = Object::open(&path, Access::Read)?;
        if !object.folder {
            return Err(DENIED.into());
        }
        Ok(Self {
            path,
            guards: vec![Arc::new(object.file)],
        })
    }
    fn anchor(&self) -> PathBuf {
        #[cfg(any(target_os = "linux", target_os = "android"))]
        {
            use std::os::fd::AsRawFd;
            let fd = self.guards.last().unwrap().as_raw_fd();
            PathBuf::from(format!("/proc/self/fd/{fd}"))
        }
        #[cfg(not(any(target_os = "linux", target_os = "android")))]
        {
            self.path.clone()
        }
    }
    pub fn free_space(&self, needed: u64) -> Result<()> {
        if fs2::available_space(self.anchor()).map_err(io)? < needed.saturating_add(32 << 20) {
            return Err("共享盘剩余空间不足".into());
        }
        Ok(())
    }
    fn child_path(&self, name: &str) -> Result<PathBuf> {
        if name.is_empty() || name == "." || name == ".." || name.contains(['/', '\\', ':', '\0']) {
            return Err(DENIED.into());
        }
        Ok(self.anchor().join(name))
    }
    pub fn exists(&self, name: &str) -> Result<bool> {
        match fs::symlink_metadata(self.child_path(name)?) {
            Ok(_) => Ok(true),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(false),
            Err(e) => Err(io(e)),
        }
    }
    pub fn object(&self, name: &str, access: Access) -> Result<Object> {
        Object::open(&self.child_path(name)?, access)
    }
    pub fn descend(&self, name: &str) -> Result<Self> {
        let obj = self.object(name, Access::Read)?;
        self.directory(&obj, name)
    }
    pub fn directory(&self, obj: &Object, name: &str) -> Result<Self> {
        if !obj.folder {
            return Err(DENIED.into());
        }
        let mut guards = self.guards.clone();
        guards.push(Arc::new(obj.file.try_clone().map_err(io)?));
        Ok(Self {
            path: self.path.join(name),
            guards,
        })
    }
    pub fn locate(&self, relative: &str) -> Result<Self> {
        names::folder(relative)?;
        let mut dir = self.clone();
        if !relative.is_empty() {
            for name in relative.split('/') {
                dir = dir.descend(name)?;
            }
        }
        Ok(dir)
    }
    pub fn make(&self, name: &str) -> Result<Self> {
        fs::create_dir(self.child_path(name)?).map_err(io)?;
        self.sync()?;
        self.descend(name)
    }
    pub fn private(&self, name: &str) -> Result<Self> {
        if self.exists(name)? {
            self.descend(name)
        } else {
            self.make(name)
        }
    }
    pub fn list(&self) -> Result<fs::ReadDir> {
        fs::read_dir(self.anchor()).map_err(io)
    }
    pub fn sync(&self) -> Result<()> {
        #[cfg(unix)]
        self.guards.last().unwrap().sync_all().map_err(io)?;
        Ok(())
    }
    /// Used only for server-generated receipts and incomplete upload parts.
    pub fn remove_state(&self, name: &str) -> Result<()> {
        if !name.ends_with(".meta") && !name.ends_with(".part") {
            return Err(DENIED.into());
        }
        if self.object(name, Access::Read)?.folder {
            return Err(DENIED.into());
        }
        fs::remove_file(self.child_path(name)?).map_err(io)?;
        self.sync()
    }
    pub fn put_state(&self, name: &str, bytes: &[u8]) -> Result<()> {
        let mut obj = self.object(name, Access::Create)?;
        obj.file.write_all(bytes).map_err(io)?;
        obj.file.sync_all().map_err(io)?;
        self.sync()
    }
    pub fn get_state(&self, name: &str) -> Result<Vec<u8>> {
        use std::io::Read;
        let obj = self.object(name, Access::Read)?;
        if obj.folder || obj.len()? > 8192 {
            return Err(DENIED.into());
        }
        let mut bytes = Vec::new();
        obj.file.take(8193).read_to_end(&mut bytes).map_err(io)?;
        if bytes.len() > 8192 {
            return Err(DENIED.into());
        }
        Ok(bytes)
    }
    pub fn move_here(&self, src: &Object, name: &str) -> Result<()> {
        if self.exists(name)? {
            return Err(CONFLICT.into());
        }
        src.verify()?;
        no_replace(src, &self.child_path(name)?)?;
        self.sync()
    }
}

fn linked(m: &Metadata) -> bool {
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        if m.file_attributes() & 0x400 != 0 {
            return true;
        }
    }
    m.file_type().is_symlink()
}

fn metadata_key(file: &File, m: &Metadata) -> Result<(u64, u64)> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        let _ = file;
        if m.is_file() && m.nlink() != 1 {
            return Err(DENIED.into());
        }
        Ok((m.dev(), m.ino()))
    }
    #[cfg(windows)]
    {
        use std::os::windows::io::AsRawHandle;
        use windows_sys::Win32::Storage::FileSystem::{
            BY_HANDLE_FILE_INFORMATION, GetFileInformationByHandle,
        };
        let mut info = std::mem::MaybeUninit::<BY_HANDLE_FILE_INFORMATION>::uninit();
        // SAFETY: the live file owns the handle; Windows writes this fixed
        // structure on success. No uninitialized data is read on failure.
        let data = unsafe {
            if GetFileInformationByHandle(file.as_raw_handle(), info.as_mut_ptr()) == 0 {
                return Err(crate::IO.into());
            }
            info.assume_init()
        };
        if m.is_file() && data.nNumberOfLinks != 1 {
            return Err(DENIED.into());
        }
        Ok((
            data.dwVolumeSerialNumber as u64,
            (data.nFileIndexHigh as u64) << 32 | data.nFileIndexLow as u64,
        ))
    }
    #[cfg(not(any(unix, windows)))]
    {
        let _ = (file, m);
        Err(DENIED.into())
    }
}

impl Object {
    fn open(path: &Path, access: Access) -> Result<Self> {
        let directory = if access == Access::Create {
            false
        } else {
            let meta = fs::symlink_metadata(path).map_err(io)?;
            if linked(&meta) || !(meta.is_file() || meta.is_dir()) {
                return Err(DENIED.into());
            }
            meta.is_dir()
        };
        if directory && matches!(access, Access::Write | Access::Create) {
            return Err(DENIED.into());
        }
        let mut opts = OpenOptions::new();
        opts.read(true)
            .write(matches!(access, Access::Write | Access::Create))
            .create_new(access == Access::Create);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            opts.mode(0o600)
                .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK);
        }
        #[cfg(windows)]
        {
            use std::os::windows::fs::OpenOptionsExt;
            // Do not follow reparse points. Pin directories against rename
            // and files against both rename and in-place writes.
            opts.custom_flags(0x00200000 | 0x02000000)
                .share_mode(if directory { 3 } else { 1 });
            if access == Access::Move {
                opts.access_mode(0x80000000 | 0x00010000);
            }
        }
        let file = opts.open(path).map_err(io)?;
        // The document writer takes the exclusive counterpart. Keep this
        // nonblocking and retain the lock until the last read or move.
        if !directory && matches!(access, Access::Read | Access::Move) {
            mousedraw_workset::try_lock_shared(&file)
                .map_err(|_| "文件正在保存或被占用，请稍后再试")?;
        }
        let obj = Self {
            path: path.to_owned(),
            file,
            folder: directory,
        };
        obj.verify()?;
        Ok(obj)
    }
    pub fn verify(&self) -> Result<()> {
        let m = self.file.metadata().map_err(io)?;
        if linked(&m) || m.is_dir() != self.folder || (!self.folder && !m.is_file()) {
            return Err(DENIED.into());
        }
        let _ = metadata_key(&self.file, &m)?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::MetadataExt;
            let here = fs::symlink_metadata(&self.path).map_err(io)?;
            if linked(&here) || here.dev() != m.dev() || here.ino() != m.ino() {
                return Err(CONFLICT.into());
            }
        }
        Ok(())
    }
    pub fn len(&self) -> Result<u64> {
        Ok(self.file.metadata().map_err(io)?.len())
    }
    pub fn signature(&self) -> Result<Hash> {
        self.verify()?;
        let m = self.file.metadata().map_err(io)?;
        let (volume, object) = metadata_key(&self.file, &m)?;
        let mut bytes = Vec::with_capacity(64);
        bytes.extend(volume.to_le_bytes());
        bytes.extend(object.to_le_bytes());
        bytes.extend(m.len().to_le_bytes());
        bytes.extend(
            m.modified()
                .map_err(io)?
                .duration_since(UNIX_EPOCH)
                .unwrap_or_default()
                .as_nanos()
                .to_le_bytes(),
        );
        bytes.push(self.folder as u8);
        Ok(hash(&bytes))
    }
    pub fn version(&self, path: &str) -> Result<Hash> {
        let mut bytes = self.signature()?.to_vec();
        bytes.extend_from_slice(path.as_bytes());
        #[cfg(windows)]
        {
            use std::os::windows::io::AsRawHandle;
            use windows_sys::Win32::Storage::FileSystem::{
                FILE_BASIC_INFO, FileBasicInfo, GetFileInformationByHandleEx,
            };
            let mut info = std::mem::MaybeUninit::<FILE_BASIC_INFO>::uninit();
            // SAFETY: the handle is live and the buffer has the exact size
            // and alignment of the information class requested.
            let info = unsafe {
                if GetFileInformationByHandleEx(
                    self.file.as_raw_handle(),
                    FileBasicInfo,
                    info.as_mut_ptr().cast(),
                    std::mem::size_of::<FILE_BASIC_INFO>() as u32,
                ) == 0
                {
                    return Err(crate::IO.into());
                }
                info.assume_init()
            };
            bytes.extend(info.ChangeTime.to_le_bytes());
        }
        #[cfg(unix)]
        {
            use std::os::unix::fs::MetadataExt;
            let meta = self.file.metadata().map_err(io)?;
            bytes.extend(meta.ctime().to_le_bytes());
            bytes.extend(meta.ctime_nsec().to_le_bytes());
        }
        Ok(hash(&bytes))
    }
    pub fn updated(&self) -> Result<u64> {
        let t = self.file.metadata().map_err(io)?.modified().map_err(io)?;
        Ok(t.duration_since(UNIX_EPOCH).unwrap_or_default().as_millis() as u64)
    }
}

#[cfg(any(target_os = "linux", target_os = "android"))]
fn no_replace(src: &Object, dest: &Path) -> Result<()> {
    use std::{ffi::CString, os::unix::ffi::OsStrExt};
    let from = CString::new(src.path.as_os_str().as_bytes()).map_err(|_| DENIED)?;
    let to = CString::new(dest.as_os_str().as_bytes()).map_err(|_| DENIED)?;
    // SAFETY: both paths are NUL-terminated strings backed by live directory
    // descriptors. RENAME_NOREPLACE rejects a destination created mid-race.
    let rc = unsafe {
        libc::syscall(
            libc::SYS_renameat2,
            libc::AT_FDCWD,
            from.as_ptr(),
            libc::AT_FDCWD,
            to.as_ptr(),
            1u32,
        )
    };
    if rc != 0 {
        return Err(io(std::io::Error::last_os_error()));
    }
    Ok(())
}

#[cfg(windows)]
fn no_replace(src: &Object, dest: &Path) -> Result<()> {
    use std::os::windows::{ffi::OsStrExt, io::AsRawHandle};
    use windows_sys::Win32::Storage::FileSystem::{
        FILE_RENAME_INFO, FileRenameInfo, SetFileInformationByHandle,
    };
    let wide: Vec<u16> = dest.as_os_str().encode_wide().collect();
    let byte_len = wide.len().checked_mul(2).ok_or(DENIED)?;
    let len = std::mem::size_of::<FILE_RENAME_INFO>()
        .checked_add(byte_len)
        .ok_or(DENIED)?;
    if len > u32::MAX as usize {
        return Err(DENIED.into());
    }
    let mut storage = vec![0usize; len.div_ceil(std::mem::size_of::<usize>())];
    let info = storage.as_mut_ptr().cast::<FILE_RENAME_INFO>();
    // SAFETY: storage is pointer-aligned, zeroed and includes the variable
    // UTF-16 tail. Zero flags forbid replacement. The source is identified
    // by the validated handle, so a different file cannot be substituted.
    unsafe {
        (*info).FileNameLength = byte_len as u32;
        std::ptr::copy_nonoverlapping(
            wide.as_ptr(),
            std::ptr::addr_of_mut!((*info).FileName).cast::<u16>(),
            wide.len(),
        );
        if SetFileInformationByHandle(
            src.file.as_raw_handle(),
            FileRenameInfo,
            info.cast(),
            len as u32,
        ) == 0
        {
            return Err(io(std::io::Error::last_os_error()));
        }
    }
    Ok(())
}

#[cfg(not(any(target_os = "linux", target_os = "android", windows)))]
fn no_replace(_src: &Object, _dest: &Path) -> Result<()> {
    Err(crate::IO.into())
}
